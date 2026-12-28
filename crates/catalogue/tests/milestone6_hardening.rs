use photoagent_catalogue::{Catalogue, MediaQuery};
use rusqlite::Connection;

#[test]
fn migrates_v1_catalogue_to_v9_without_data_loss_and_passes_integrity_check() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("legacy_v1.sqlite");

    // Seed a genuine v1 schema database with user data (root, folder, media, album, tag, person).
    {
        let conn = Connection::open(&db_path).unwrap();
        conn.execute_batch(
            "PRAGMA foreign_keys=ON;
             CREATE TABLE schema_migrations(version INTEGER PRIMARY KEY);
             CREATE TABLE roots(id TEXT PRIMARY KEY,path TEXT NOT NULL UNIQUE,created_at INTEGER NOT NULL);
             CREATE TABLE folders(id INTEGER PRIMARY KEY,root_id TEXT NOT NULL REFERENCES roots(id),path TEXT NOT NULL,UNIQUE(root_id,path));
             CREATE TABLE media_files(id TEXT PRIMARY KEY,root_id TEXT NOT NULL REFERENCES roots(id),path TEXT NOT NULL UNIQUE,filename TEXT NOT NULL,extension TEXT,size_bytes INTEGER NOT NULL,created_at INTEGER,modified_at INTEGER,mime_type TEXT NOT NULL,indexing_status TEXT NOT NULL DEFAULT 'indexed');
             CREATE TABLE media_metadata(media_id TEXT PRIMARY KEY REFERENCES media_files(id),width INTEGER,height INTEGER,orientation INTEGER,camera_make TEXT,camera_model TEXT,capture_at INTEGER,gps_lat REAL,gps_lon REAL,sha256 TEXT,perceptual_hash TEXT);
             CREATE TABLE thumbnails(media_id TEXT PRIMARY KEY REFERENCES media_files(id),cache_key TEXT NOT NULL,path TEXT NOT NULL,width INTEGER NOT NULL,height INTEGER NOT NULL,created_at INTEGER NOT NULL);
             CREATE TABLE albums(id TEXT PRIMARY KEY,name TEXT NOT NULL,kind TEXT NOT NULL DEFAULT 'manual',query TEXT);
             CREATE TABLE album_items(album_id TEXT REFERENCES albums(id),media_id TEXT REFERENCES media_files(id),position INTEGER,PRIMARY KEY(album_id,media_id));
             CREATE TABLE tags(id TEXT PRIMARY KEY,name TEXT NOT NULL UNIQUE);
             CREATE TABLE media_tags(media_id TEXT REFERENCES media_files(id),tag_id TEXT REFERENCES tags(id),PRIMARY KEY(media_id,tag_id));
             CREATE TABLE people(id TEXT PRIMARY KEY,name TEXT);
             CREATE TABLE face_detections(id TEXT PRIMARY KEY,media_id TEXT REFERENCES media_files(id),person_id TEXT REFERENCES people(id),bounds TEXT);
             CREATE TABLE duplicate_groups(id TEXT PRIMARY KEY,kind TEXT NOT NULL);
             CREATE TABLE classifications(id TEXT PRIMARY KEY,media_id TEXT REFERENCES media_files(id),category TEXT NOT NULL,confidence REAL NOT NULL);
             CREATE TABLE backup_jobs(id TEXT PRIMARY KEY,profile_name TEXT,status TEXT);
             CREATE TABLE backup_items(id TEXT PRIMARY KEY,job_id TEXT REFERENCES backup_jobs(id),media_id TEXT REFERENCES media_files(id),status TEXT);
             CREATE TABLE settings(key TEXT PRIMARY KEY,value TEXT NOT NULL);
             CREATE TABLE scan_sessions(id TEXT PRIMARY KEY,root_id TEXT REFERENCES roots(id),started_at INTEGER,finished_at INTEGER,status TEXT);
             INSERT INTO schema_migrations VALUES(1);
             INSERT INTO roots VALUES('r1','D:\\Photos',1700000000);
             INSERT INTO folders(id,root_id,path) VALUES(1,'r1','D:\\Photos\\Trip');
             INSERT INTO media_files VALUES('m1','r1','D:\\Photos\\Trip\\a.jpg','a.jpg','jpg',4096,1700000000,1700000010,'image/jpeg','indexed');
             INSERT INTO media_metadata(media_id,capture_at) VALUES('m1',1699999000);
             INSERT INTO albums VALUES('a1','Summer','manual',NULL);
             INSERT INTO album_items VALUES('a1','m1',0);
             INSERT INTO tags VALUES('t1','Travel');
             INSERT INTO media_tags VALUES('m1','t1');
             INSERT INTO people VALUES('p1','Alice');
             INSERT INTO face_detections VALUES('f1','m1','p1','10,10,50,50');",
        )
        .unwrap();
    }

    // Upgrade v1 -> v9 via Catalogue::open
    let cat = Catalogue::open(&db_path).unwrap();
    let roots = cat.roots().unwrap();
    assert_eq!(roots.len(), 1);
    assert_eq!(roots[0].file_count, 1);

    // Folder counts must be backfilled by v9 migration
    let folders = cat.folders().unwrap();
    assert_eq!(folders.len(), 1);
    assert_eq!(folders[0].file_count, 1);
    assert_eq!(folders[0].total_bytes, 4096);

    // Album, tag, sort_at, and person data must be preserved
    let album_media = cat
        .media_query(&MediaQuery {
            album_id: Some("a1".into()),
            tag: Some("Travel".into()),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(album_media.len(), 1);
    assert_eq!(album_media[0].sort_at, 1699999000);

    let detail = cat.media_detail("m1").unwrap().unwrap();
    assert_eq!(detail.tags, vec!["Travel"]);
    assert_eq!(detail.album_ids, vec!["a1"]);

    let people = cat.list_people().unwrap();
    assert_eq!(people.len(), 1);
    assert_eq!(people[0].name.as_deref(), Some("Alice"));
    drop(cat);

    // Re-open must be idempotent and pass SQLite integrity + WAL + FK invariants
    let _cat2 = Catalogue::open(&db_path).unwrap();
    drop(_cat2);
    let check_conn = Connection::open(&db_path).unwrap();
    let integrity: String = check_conn
        .query_row("PRAGMA integrity_check;", [], |r| r.get(0))
        .unwrap();
    assert_eq!(integrity, "ok");
    let journal: String = check_conn
        .query_row("PRAGMA journal_mode;", [], |r| r.get(0))
        .unwrap();
    assert_eq!(journal.to_ascii_lowercase(), "wal");

    // Verify online backup via VACUUM INTO produces a valid, intact copy
    let backup_path = dir.path().join("catalogue_backup.sqlite");
    check_conn
        .execute(
            &format!(
                "VACUUM INTO '{}'",
                backup_path.to_string_lossy().replace('\'', "''")
            ),
            [],
        )
        .unwrap();
    let backup_cat = Catalogue::open_read_only(&backup_path).unwrap();
    assert_eq!(backup_cat.roots().unwrap().len(), 1);
    assert_eq!(
        backup_cat.media_detail("m1").unwrap().unwrap().filename,
        "a.jpg"
    );
}
