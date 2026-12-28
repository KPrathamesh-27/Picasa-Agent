use photoagent_catalogue::Catalogue;
use photoagent_filesystem::DiscoveryOptions;
use photoagent_scanner::scan_read_only_with_options;
use std::fs;

#[test]
fn milestone1_end_to_end_multi_folder_index_and_thumbnails() {
    let workspace = tempfile::tempdir().unwrap();
    let root = workspace.path().join("photos");
    let trip = root.join("2025/Trip");
    let family = root.join("2025/Family");
    let ignored = root.join(".git");
    let cache = workspace.path().join("app_data/thumbnails");
    let db_path = workspace.path().join("app_data/catalogue.sqlite");

    fs::create_dir_all(&trip).unwrap();
    fs::create_dir_all(&family).unwrap();
    fs::create_dir_all(&ignored).unwrap();
    fs::create_dir_all(&cache).unwrap();

    let trip_img = trip.join("beach.png");
    let family_img = family.join("dinner.jpg");
    let ignored_img = ignored.join("skip.png");
    image::RgbImage::new(64, 48).save(&trip_img).unwrap();
    image::RgbImage::new(80, 60).save(&family_img).unwrap();
    image::RgbImage::new(16, 16).save(&ignored_img).unwrap();

    let trip_before = fs::read(&trip_img).unwrap();
    let family_before = fs::read(&family_img).unwrap();

    let opts = DiscoveryOptions::default().with_excluded_path(&cache);
    let scan = scan_read_only_with_options(&root, &opts, || true, |_| {}).unwrap();
    assert!(!scan.cancelled);
    assert!(scan.failures.is_empty());
    assert_eq!(scan.media.len(), 2);

    let mut catalogue = Catalogue::open(&db_path).unwrap();
    let canonical_root = photoagent_filesystem::canonical_root(&root).unwrap();
    catalogue.add_scan(&canonical_root, &scan.media).unwrap();

    for item in &scan.media {
        let thumb =
            photoagent_thumbnails::generate(&item.path, &cache, &item.id.to_string(), 0).unwrap();
        catalogue
            .record_thumbnail(
                &item.id.to_string(),
                &thumb.cache_key,
                &thumb.path,
                i64::from(thumb.width),
                i64::from(thumb.height),
            )
            .unwrap();
    }

    let roots = catalogue.roots().unwrap();
    assert_eq!(roots.len(), 1);
    assert_eq!(roots[0].file_count, 2);

    let folders = catalogue.folders().unwrap();
    assert!(folders
        .iter()
        .any(|f| f.name == "Trip" && f.file_count == 1));
    assert!(folders
        .iter()
        .any(|f| f.name == "Family" && f.file_count == 1));

    let trip_folder = folders.iter().find(|f| f.name == "Trip").unwrap();
    let trip_media = catalogue.media_in_folder(Some(&trip_folder.path)).unwrap();
    assert_eq!(trip_media.len(), 1);
    assert_eq!(trip_media[0].filename, "beach.png");
    assert!(trip_media[0].thumbnail_path.is_some());

    // Source files must remain byte-for-byte identical.
    assert_eq!(fs::read(&trip_img).unwrap(), trip_before);
    assert_eq!(fs::read(&family_img).unwrap(), family_before);
}

#[test]
fn folder_filter_ignores_like_wildcards_and_organise_rescan_preserves_albums() {
    let workspace = tempfile::tempdir().unwrap();
    let root = workspace.path().join("photos");
    let under = root.join("New_folder");
    let space = root.join("New folder");
    fs::create_dir_all(&under).unwrap();
    fs::create_dir_all(&space).unwrap();

    let img_a = under.join("a.png");
    let img_b = space.join("b.png");
    image::RgbImage::new(16, 16).save(&img_a).unwrap();
    image::RgbImage::new(16, 16).save(&img_b).unwrap();

    let canonical_root = photoagent_filesystem::canonical_root(&root).unwrap();
    let scan = scan_read_only_with_options(
        &canonical_root,
        &DiscoveryOptions::default(),
        || true,
        |_| {},
    )
    .unwrap();
    let db_path = workspace.path().join("catalogue.sqlite");
    let mut catalogue = Catalogue::open(&db_path).unwrap();
    catalogue.add_scan(&canonical_root, &scan.media).unwrap();

    let under_canon = photoagent_filesystem::canonical_root(&under).unwrap();
    let filtered = catalogue
        .media_in_folder(Some(&under_canon.to_string_lossy()))
        .unwrap();
    assert_eq!(filtered.len(), 1);
    assert_eq!(filtered[0].filename, "a.png");

    // Add b.png to an album, move it via organiser, then rescan: album membership must persist.
    let b_item = scan.media.iter().find(|m| m.filename == "b.png").unwrap();
    let album = catalogue.create_album("Favs").unwrap();
    catalogue
        .add_to_album(&album.id, &[b_item.id.to_string()])
        .unwrap();

    let root_id = catalogue.roots().unwrap()[0].id.clone();
    let dest_dir = canonical_root.join("Organised/2025");
    fs::create_dir_all(&dest_dir).unwrap();
    let dest_path = dest_dir.join("b.png");
    catalogue
        .save_organise_plan(&[photoagent_organiser::ProposedMove {
            media_id: b_item.id.to_string(),
            root_id,
            source_path: b_item.path.to_string_lossy().into_owned(),
            proposed_dest: dest_path.to_string_lossy().into_owned(),
            reason: "test".into(),
        }])
        .unwrap();
    catalogue.approve_all_organise_items().unwrap();
    let approved = catalogue.list_approved_organise_items().unwrap();
    let (moved, errors) = photoagent_organiser::execute_file_moves(&[(
        approved[0].0.clone(),
        approved[0].2.clone(),
        approved[0].3.clone(),
    )]);
    assert!(errors.is_empty());
    catalogue
        .record_executed_organise_moves(&moved, "batch-1")
        .unwrap();

    // New folder must appear in folders() immediately, and rescan must keep album link.
    let folders = catalogue.folders().unwrap();
    assert!(folders
        .iter()
        .any(|f| f.name == "2025" && f.file_count == 1));

    let rescan = scan_read_only_with_options(
        &canonical_root,
        &DiscoveryOptions::default(),
        || true,
        |_| {},
    )
    .unwrap();
    catalogue.add_scan(&canonical_root, &rescan.media).unwrap();
    let album_items = catalogue
        .media_query(&photoagent_catalogue::MediaQuery {
            album_id: Some(album.id),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(album_items.len(), 1);
    assert_eq!(album_items[0].filename, "b.png");
}
