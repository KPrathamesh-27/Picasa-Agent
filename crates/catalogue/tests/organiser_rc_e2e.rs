use photoagent_catalogue::{Catalogue, MediaQuery};
use photoagent_filesystem::sha256_file;
use photoagent_organiser::{
    analyse_library, apply_tree_mutation, build_immutable_plan, execute_plan_with_journal,
    generate_folder_tree, recover_journal, rollback_journal, MoveState, OrganisationStrategy,
    OrganiseConfig, TreeMutationOp,
};
use photoagent_scanner::ScannedMedia;
use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::sync::atomic::AtomicBool;
use uuid::Uuid;

#[test]
fn rc_full_disposable_library_workflow_e2e() {
    // Disposable library: Analyse -> Generate -> Edit -> Protect -> Exclude -> Preview -> Execute (crash) -> Restart -> Recover -> Undo
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("DisposableLibrary");
    let db_path = tmp.path().join("catalogue.sqlite");
    let jdir = tmp.path().join("journals");
    fs::create_dir_all(root.join("DCIM/Camera")).unwrap();

    let files = [
        (
            "beach_🌅.jpg",
            "image/jpeg",
            b"beach-jpeg-bytes".as_slice(),
            "Travel",
            0.90,
        ),
        (
            "mountain.dng",
            "image/x-adobe-dng",
            b"mountain-raw-bytes".as_slice(),
            "Nature",
            0.86,
        ),
        (
            "keep_protected.jpg",
            "image/jpeg",
            b"protected-bytes".as_slice(),
            "Family",
            0.92,
        ),
        (
            "exclude_me.png",
            "image/png",
            b"excluded-png-bytes".as_slice(),
            "Screenshots",
            0.80,
        ),
        (
            "unsorted_item.jpg",
            "image/jpeg",
            b"unsorted-bytes".as_slice(),
            "Other",
            0.20,
        ),
    ];

    let mut scanned = Vec::new();
    let mut orig_paths = HashMap::new();
    let mut orig_hashes = HashMap::new();

    for (name, mime, bytes, _, _) in &files {
        let p = root.join("DCIM/Camera").join(name);
        fs::write(&p, bytes).unwrap();
        let id = Uuid::new_v4();
        let sid = id.to_string();
        orig_paths.insert(sid.clone(), p.clone());
        orig_hashes.insert(sid.clone(), sha256_file(&p).unwrap());
        scanned.push(ScannedMedia {
            id,
            root_path: root.clone(),
            path: p,
            filename: (*name).to_owned(),
            size_bytes: bytes.len() as i64,
            mime_type: (*mime).to_owned(),
            width: Some(1920),
            height: Some(1080),
            created_at: None,
            modified_at: None,
        });
    }

    let id_beach = scanned[0].id.to_string();
    let id_mtn = scanned[1].id.to_string();
    let id_prot = scanned[2].id.to_string();
    let id_excl = scanned[3].id.to_string();
    let id_unsort = scanned[4].id.to_string();

    let album_id;
    {
        let mut cat = Catalogue::open(&db_path).unwrap();
        cat.add_scan(&root, &scanned).unwrap();
        let album = cat.create_album("RC Favorites").unwrap();
        album_id = album.id.clone();
        cat.add_to_album(
            &album_id,
            &[id_beach.clone(), id_mtn.clone(), id_prot.clone()],
        )
        .unwrap();
        cat.set_favourite(&id_beach, true).unwrap();
        cat.set_rating(&id_beach, 5).unwrap();
        drop(cat);
        {
            let raw_conn = rusqlite::Connection::open(&db_path).unwrap();
            for (i, (_, _, _, cat_name, conf)) in files.iter().enumerate() {
                let mid = scanned[i].id.to_string();
                raw_conn
                    .execute(
                        "INSERT INTO classifications(id,media_id,category,confidence) VALUES(?,?,?,?)",
                        rusqlite::params![Uuid::new_v4().to_string(), mid, cat_name, conf],
                    )
                    .unwrap();
            }
            raw_conn
                .execute_batch(&format!(
                    "INSERT INTO tags(id,name) VALUES('t1','Summer');
                     INSERT INTO media_tags(media_id,tag_id) VALUES('{id_beach}','t1');"
                ))
                .unwrap();
        }
        let mut cat = Catalogue::open(&db_path).unwrap();

        // Stage A: Analyse
        let inputs = cat.list_organise_inputs(None).unwrap();
        let report = analyse_library(&inputs);
        assert_eq!(report.total_files, 5);

        // Stage B: Generate
        let cfg = OrganiseConfig {
            strategy: OrganisationStrategy::CategoryFirst,
            ..Default::default()
        };
        let mut tree = generate_folder_tree("rc-plan", &inputs[0].root_id, &inputs, &cfg, None);

        // Stage C: Edit + Protect + Exclude
        apply_tree_mutation(
            &mut tree,
            TreeMutationOp::CreateFolder {
                parent_id: None,
                name: "Curated Family".into(),
            },
        )
        .unwrap();
        let curated_id = tree
            .nodes
            .iter()
            .find(|n| n.name == "Curated Family")
            .unwrap()
            .id
            .clone();
        apply_tree_mutation(
            &mut tree,
            TreeMutationOp::MoveFiles {
                media_ids: vec![id_prot.clone()],
                target_folder_id: curated_id.clone(),
            },
        )
        .unwrap();
        apply_tree_mutation(
            &mut tree,
            TreeMutationOp::SetProtected {
                folder_id: curated_id,
                protected: true,
            },
        )
        .unwrap();
        apply_tree_mutation(
            &mut tree,
            TreeMutationOp::ExcludeFiles {
                media_ids: vec![id_excl.clone()],
            },
        )
        .unwrap();

        // Stage D: Preview
        let plan = build_immutable_plan(&tree, &inputs, &root, &cfg);
        assert_eq!(plan.moves.len(), 4); // excluded file is not in plan
        assert!(!plan.moves.iter().any(|m| m.media_id == id_excl));

        // Stage E: Execute with simulated mid-batch crash
        let cancel = AtomicBool::new(false);
        let crash_target = plan.moves[2].media_id.clone();
        let crashed = execute_plan_with_journal(
            &plan,
            &jdir,
            &cancel,
            |mid, old_p, new_p, bid| {
                cat.record_single_organise_move(mid, old_p, new_p, bid)
                    .map_err(|e| e.to_string())
            },
            Some(|mid: &str, st: MoveState| {
                if mid == crash_target && st == MoveState::FilesystemCommitted {
                    return Err("INJECTED_CRASH:FilesystemCommitted".into());
                }
                Ok(())
            }),
        );
        assert!(crashed.is_err());
    } // Catalogue dropped -> simulates process restart!

    // Restart: Reopen Catalogue and run Recover
    let jpath = fs::read_dir(&jdir)
        .unwrap()
        .filter_map(Result::ok)
        .map(|e| e.path())
        .next()
        .unwrap();
    {
        let mut cat = Catalogue::open(&db_path).unwrap();
        let rec = recover_journal(&jpath, |mid, old_p, new_p, bid| {
            cat.record_single_organise_move(mid, old_p, new_p, bid)
                .map_err(|e| e.to_string())
        })
        .unwrap();
        assert!(rec.errors.is_empty());

        // Excluded file untouched at original path
        assert!(orig_paths[&id_excl].exists());
        assert_eq!(
            cat.media_detail(&id_excl).unwrap().unwrap().path,
            orig_paths[&id_excl].to_string_lossy()
        );

        // Verify all moved + unmoved files match SHA-256 and retain albums/tags/flags/ratings
        for id in [&id_beach, &id_mtn, &id_prot, &id_excl, &id_unsort] {
            let d = cat.media_detail(id).unwrap().unwrap();
            assert_eq!(sha256_file(Path::new(&d.path)).unwrap(), orig_hashes[id]);
        }
        let d_beach = cat.media_detail(&id_beach).unwrap().unwrap();
        assert!(d_beach.is_favourite);
        assert_eq!(d_beach.rating, 5);
        assert_eq!(d_beach.tags, vec!["Summer"]);
        assert_eq!(
            cat.media_query(&MediaQuery {
                album_id: Some(album_id.clone()),
                ..Default::default()
            })
            .unwrap()
            .len(),
            3
        );

        // Undo (rollback from journal)
        let rb = rollback_journal(&jpath, |mid, from_p, to_p| {
            cat.record_single_organise_rollback(mid, from_p, to_p)
                .map_err(|e| e.to_string())
        })
        .unwrap();
        assert!(rb.errors.is_empty());

        for (id, orig_p) in &orig_paths {
            let d = cat.media_detail(id).unwrap().unwrap();
            assert_eq!(d.path, orig_p.to_string_lossy());
            assert_eq!(sha256_file(orig_p).unwrap(), orig_hashes[id]);
        }
    }
}
