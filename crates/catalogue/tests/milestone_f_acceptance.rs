use notify::{RecursiveMode, Watcher};
use photoagent_catalogue::Catalogue;
use photoagent_filesystem::{discover_with_options, sha256_file, DiscoveryOptions};
use photoagent_scanner::scan_streaming_with_options;
use std::{
    collections::HashSet,
    fs::{self, FileTimes},
    path::Path,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    time::{Duration, SystemTime},
};

fn sync_root(cat: &mut Catalogue, root: &Path) {
    let mut seen = HashSet::new();
    scan_streaming_with_options(
        root,
        &DiscoveryOptions::default(),
        200,
        || true,
        |_| {},
        |batch| {
            for m in &batch {
                seen.insert(m.path.to_string_lossy().into_owned());
            }
            cat.add_scan_batch(root, &batch).unwrap();
        },
    )
    .unwrap();
    cat.reconcile_root_after_scan(root, &seen).unwrap();
}

#[test]
fn external_move_rename_identity_safety_and_duplicate_content() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("photos");
    fs::create_dir_all(&root).unwrap();

    // Fixed timestamp so files have identical size & mtime
    let fixed_time = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
    let write_fixed = |p: &Path, bytes: &[u8]| {
        fs::write(p, bytes).unwrap();
        let f = fs::OpenOptions::new().write(true).open(p).unwrap();
        f.set_times(FileTimes::new().set_modified(fixed_time))
            .unwrap();
    };

    // 1. Two DIFFERENT unhashed files with identical size (16B) and identical mtime
    let u1 = root.join("u1.jpg");
    let u2 = root.join("u2.jpg");
    write_fixed(&u1, b"AAAAAAAAAAAAAAAA");
    write_fixed(&u2, b"BBBBBBBBBBBBBBBB");

    // 2. Two DUPLICATE-CONTENT hashed files (identical SHA-256)
    let d1 = root.join("dup1.jpg");
    let d2 = root.join("dup2.jpg");
    write_fixed(&d1, b"IDENTICAL_BYTES!");
    write_fixed(&d2, b"IDENTICAL_BYTES!");

    // 3. One hashed file whose content will be modified while preserving size & mtime
    let h1 = root.join("hashed.jpg");
    write_fixed(&h1, b"ORIGINAL_CONTENT");

    let mut cat = Catalogue::open(&dir.path().join("cat.sqlite")).unwrap();
    sync_root(&mut cat, &root);

    let all = cat.media().unwrap();
    assert_eq!(all.len(), 5);
    let id_of = |name: &str| all.iter().find(|m| m.filename == name).unwrap().id.clone();
    let u1_id = id_of("u1.jpg");
    let d1_id = id_of("dup1.jpg");
    let d2_id = id_of("dup2.jpg");
    let h1_id = id_of("hashed.jpg");

    // Store SHA-256 for d1, d2, h1 (leaving u1, u2 unhashed)
    for (id, p) in [(&d1_id, &d1), (&d2_id, &d2), (&h1_id, &h1)] {
        let sha = sha256_file(p).unwrap();
        cat.set_media_sha256(id, &sha).unwrap();
    }

    let album1 = cat.create_album("Album1").unwrap();
    let album2 = cat.create_album("Album2").unwrap();
    cat.add_to_album(&album1.id, &[u1_id.clone(), d1_id.clone(), h1_id.clone()])
        .unwrap();
    cat.add_to_album(&album2.id, &[d2_id.clone()]).unwrap();
    cat.upsert_media_edit(&u1_id, 1, "fp_u1", "{\"brightness\":0.2}")
        .unwrap();
    cat.upsert_media_edit(&h1_id, 1, "fp_h1", "{\"brightness\":0.5}")
        .unwrap();

    // Case A: Delete u1.jpg and add u3.jpg with IDENTICAL size & mtime (unhashed, different name)
    fs::remove_file(&u1).unwrap();
    let u3 = root.join("u3.jpg");
    write_fixed(&u3, b"CCCCCCCCCCCCCCCC");

    // Case B: Delete dup1.jpg while dup2.jpg (identical SHA-256) remains in Album2
    fs::remove_file(&d1).unwrap();

    // Case C: Move hashed.jpg -> sub/renamed_mod.jpg AND modify content preserving size & mtime
    let sub = root.join("sub");
    fs::create_dir_all(&sub).unwrap();
    let h1_moved = sub.join("renamed_mod.jpg");
    fs::remove_file(&h1).unwrap();
    write_fixed(&h1_moved, b"TAMPERED_CONTENT");

    sync_root(&mut cat, &root);

    // Verify Case A: u1_id was NOT transferred to u3.jpg; u3.jpg is a fresh unassociated record
    assert!(cat.media_detail(&u1_id).unwrap().is_none());
    let after = cat.media().unwrap();
    let u3_rec = after.iter().find(|m| m.filename == "u3.jpg").unwrap();
    assert_ne!(u3_rec.id, u1_id);
    assert!(cat
        .media_detail(&u3_rec.id)
        .unwrap()
        .unwrap()
        .album_ids
        .is_empty());
    assert!(cat.get_media_edit(&u3_rec.id).unwrap().is_none());

    // Verify Case B: dup2.jpg was NOT stolen or deleted; Album2 still owns dup2.jpg
    let d2_detail = cat.media_detail(&d2_id).unwrap().unwrap();
    assert_eq!(d2_detail.filename, "dup2.jpg");
    assert_eq!(d2_detail.album_ids, vec![album2.id]);
    assert!(cat.media_detail(&d1_id).unwrap().is_none());

    // Verify Case C: modified-content file was NOT reattached to h1_id
    let h1_new = after
        .iter()
        .find(|m| m.filename == "renamed_mod.jpg")
        .unwrap();
    assert_ne!(h1_new.id, h1_id);
    assert!(cat
        .media_detail(&h1_new.id)
        .unwrap()
        .unwrap()
        .album_ids
        .is_empty());
    assert!(cat.get_media_edit(&h1_new.id).unwrap().is_none());

    assert_eq!(cat.integrity_check().unwrap(), "ok");
}

#[test]
fn real_windows_watcher_burst_and_reconciliation_parity() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("watched_root");
    fs::create_dir_all(root.join("nested/a/b")).unwrap();

    let events = Arc::new(AtomicUsize::new(0));
    let ev_clone = Arc::clone(&events);
    let mut watcher = notify::recommended_watcher(move |res: Result<notify::Event, _>| {
        if res.is_ok() {
            ev_clone.fetch_add(1, Ordering::Relaxed);
        }
    })
    .unwrap();
    watcher.watch(&root, RecursiveMode::Recursive).unwrap();

    // Rapid burst: create 500 files across nested folders, rename 100, delete 100
    for i in 0..500 {
        let sub = match i % 3 {
            0 => root.clone(),
            1 => root.join("nested/a"),
            _ => root.join("nested/a/b"),
        };
        fs::write(sub.join(format!("img_{i:04}.jpg")), format!("data-{i}")).unwrap();
    }
    for i in 0..100 {
        let src = root.join(format!("img_{:04}.jpg", i * 3));
        if src.exists() {
            let _ = fs::rename(&src, root.join(format!("renamed_{i:04}.jpg")));
        }
    }
    for i in 100..200 {
        let p = root.join("nested/a").join(format!("img_{i:04}.jpg"));
        if p.exists() {
            let _ = fs::remove_file(p);
        }
    }

    // Allow ReadDirectoryChangesW to deliver events
    std::thread::sleep(Duration::from_millis(500));
    assert!(
        events.load(Ordering::Relaxed) > 0,
        "expected real NTFS watcher events"
    );

    let mut cat = Catalogue::open(&dir.path().join("cat.sqlite")).unwrap();
    sync_root(&mut cat, &root);

    // Independent filesystem inventory count vs SQLite inventory count
    let mut fs_count = 0usize;
    let (_, cancelled) = discover_with_options(
        &root,
        &DiscoveryOptions::default(),
        || true,
        |_| fs_count += 1,
    )
    .unwrap();
    assert!(!cancelled);
    assert_eq!(cat.media().unwrap().len(), fs_count);
    assert_eq!(cat.roots().unwrap()[0].file_count as usize, fs_count);
    assert_eq!(cat.integrity_check().unwrap(), "ok");
}

#[test]
fn root_relocation_preserves_single_root_id_across_rescans_and_restarts() {
    let dir = tempfile::tempdir().unwrap();
    let root1 = dir.path().join("lib_old");
    let root2 = dir.path().join("lib_new");
    fs::create_dir_all(root1.join("2025")).unwrap();
    fs::write(root1.join("2025/a.jpg"), b"photo-a-bytes").unwrap();

    let db_path = dir.path().join("cat.sqlite");
    let mut cat = Catalogue::open(&db_path).unwrap();
    sync_root(&mut cat, &root1);

    let orig_root_id = cat.roots().unwrap()[0].id.clone();
    let orig_media_id = cat.media().unwrap()[0].id.clone();
    let album = cat.create_album("KeepMe").unwrap();
    cat.add_to_album(&album.id, &[orig_media_id.clone()])
        .unwrap();
    cat.upsert_media_edit(&orig_media_id, 1, "fp", "{\"contrast\":0.3}")
        .unwrap();
    cat.set_root_watch_enabled(&orig_root_id, false).unwrap();

    // Relocate folder on disk and in catalogue
    fs::rename(&root1, &root2).unwrap();
    let relocated = cat.relocate_root(&orig_root_id, &root2).unwrap();
    assert_eq!(relocated, 1);

    // Re-scan relocated root and verify NO duplicate root or duplicate media row is created
    sync_root(&mut cat, &root2);
    drop(cat);

    // Simulate application restart
    let cat2 = Catalogue::open(&db_path).unwrap();
    let roots = cat2.roots().unwrap();
    assert_eq!(roots.len(), 1);
    assert_eq!(roots[0].id, orig_root_id);
    assert_eq!(roots[0].path, root2.to_string_lossy());
    assert!(!roots[0].watch_enabled);

    let media = cat2.media().unwrap();
    assert_eq!(media.len(), 1);
    assert_eq!(media[0].id, orig_media_id);
    assert_eq!(
        cat2.media_detail(&orig_media_id)
            .unwrap()
            .unwrap()
            .album_ids,
        vec![album.id]
    );
    assert!(cat2.get_media_edit(&orig_media_id).unwrap().is_some());
    assert_eq!(cat2.integrity_check().unwrap(), "ok");
}
