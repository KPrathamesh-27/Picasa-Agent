use photoagent_backup_engine::{BackupItemOutcome, BackupSourceItem, ExistingManifestEntry};
use photoagent_duplicate_detection::DuplicateGroupResult;
use photoagent_intelligence::{ClassificationInput, ClassificationResult};
use photoagent_organiser::{OrganiseInput, ProposedMove};
use photoagent_scanner::ScannedMedia;
use rusqlite::{params, types::Value, Connection, OpenFlags, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::{
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};
use thiserror::Error;
use uuid::Uuid;

#[derive(Debug, Error)]
pub enum Error {
    #[error(transparent)]
    Sql(#[from] rusqlite::Error),
}

#[derive(Debug, Serialize)]
pub struct RootView {
    pub id: String,
    pub path: String,
    pub file_count: i64,
    pub total_bytes: i64,
    pub watch_enabled: bool,
}

#[derive(Debug, Serialize)]
pub struct FolderView {
    pub id: i64,
    pub root_id: String,
    pub path: String,
    pub name: String,
    pub file_count: i64,
    pub total_bytes: i64,
}

#[derive(Debug, Serialize)]
pub struct MediaView {
    pub id: String,
    pub path: String,
    pub filename: String,
    pub mime_type: String,
    pub size_bytes: i64,
    pub width: Option<i64>,
    pub height: Option<i64>,
    pub modified_at: String,
    pub sort_at: i64,
    pub capture_at: Option<i64>,
    pub thumbnail_path: Option<String>,
    pub is_favourite: bool,
    pub rating: i64,
    pub is_hidden: bool,
    pub duration_ms: Option<i64>,
}

#[derive(Debug, Serialize)]
pub struct MediaDetail {
    pub id: String,
    pub path: String,
    pub filename: String,
    pub mime_type: String,
    pub size_bytes: i64,
    pub created_at: Option<i64>,
    pub modified_at: i64,
    pub width: Option<i64>,
    pub height: Option<i64>,
    pub orientation: Option<i64>,
    pub camera_make: Option<String>,
    pub camera_model: Option<String>,
    pub capture_at: Option<i64>,
    pub gps_lat: Option<f64>,
    pub gps_lon: Option<f64>,
    pub lens_model: Option<String>,
    pub focal_length_mm: Option<f64>,
    pub aperture_f: Option<f64>,
    pub shutter_speed: Option<String>,
    pub iso: Option<i64>,
    pub duration_ms: Option<i64>,
    pub video_codec: Option<String>,
    pub audio_codec: Option<String>,
    pub fps: Option<f64>,
    pub thumbnail_path: Option<String>,
    pub is_favourite: bool,
    pub rating: i64,
    pub album_ids: Vec<String>,
    pub tags: Vec<String>,
    pub people: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct GeotaggedPoint {
    pub id: String,
    pub filename: String,
    pub gps_lat: f64,
    pub gps_lon: f64,
    pub thumbnail_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SmartAlbumView {
    pub id: String,
    pub name: String,
    pub query_json: String,
    pub created_at: i64,
}

#[derive(Debug, Serialize)]
pub struct SemanticSearchHit {
    pub media: MediaView,
    pub score: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MediaEditRecord {
    pub media_id: String,
    pub schema_version: u32,
    pub source_fingerprint: String,
    pub edit_json: String,
    pub current_revision_id: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EditRevisionRecord {
    pub revision_id: String,
    pub media_id: String,
    pub parent_revision_id: Option<String>,
    pub schema_version: u32,
    pub source_fingerprint: String,
    pub edit_json: String,
    pub label: String,
    pub created_at: i64,
}

#[derive(Debug, Serialize)]
pub struct AlbumView {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub item_count: i64,
}

#[derive(Debug, Serialize)]
pub struct BackupProfileView {
    pub id: String,
    pub name: String,
    pub album_ids: Vec<String>,
    pub dest_path: String,
    pub layout: String,
    pub verify_mode: String,
}

#[derive(Debug, Serialize)]
pub struct BackupRunView {
    pub id: String,
    pub profile_name: Option<String>,
    pub dest_path: String,
    pub layout: String,
    pub verify_mode: String,
    pub status: String,
    pub copied: i64,
    pub skipped: i64,
    pub failed: i64,
    pub bytes_copied: i64,
    pub started_at: i64,
    pub finished_at: Option<i64>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct MediaQuery {
    pub folder_path: Option<String>,
    pub album_id: Option<String>,
    pub favourites_only: Option<bool>,
    pub geotagged_only: Option<bool>,
    pub hidden_only: Option<bool>,
    pub include_hidden: Option<bool>,
    pub media_kind: Option<String>,
    pub category: Option<String>,
    pub person_id: Option<String>,
    pub min_rating: Option<i64>,
    pub recent_days: Option<i64>,
    pub tag: Option<String>,
    pub search: Option<String>,
    pub sort_by: Option<String>,
    pub cursor_sort_at: Option<i64>,
    pub cursor_str: Option<String>,
    pub cursor_str2: Option<String>,
    pub cursor_id: Option<String>,
    pub limit: Option<i64>,
    pub offset: Option<i64>,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum SelectionDescriptor {
    Explicit {
        ids: Vec<String>,
    },
    AllMatching {
        query: MediaQuery,
        #[serde(default)]
        excluded_ids: Vec<String>,
    },
}

#[derive(Debug, Serialize)]
pub struct DuplicateGroupView {
    pub id: String,
    pub kind: String,
    pub items: Vec<MediaView>,
}

#[derive(Debug, Serialize)]
pub struct CategoryCount {
    pub category: String,
    pub count: i64,
}

#[derive(Debug, Serialize)]
pub struct PersonView {
    pub id: String,
    pub name: Option<String>,
    pub face_count: i64,
    pub avatar_path: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct MergeSuggestionView {
    pub person_a: String,
    pub person_a_name: Option<String>,
    pub person_a_avatar: Option<String>,
    pub person_a_count: i64,
    pub person_b: String,
    pub person_b_name: Option<String>,
    pub person_b_avatar: Option<String>,
    pub person_b_count: i64,
    pub similarity: f64,
    pub status: String,
}

#[derive(Debug, Serialize)]
pub struct OrganisePlanItemView {
    pub id: String,
    pub media_id: String,
    pub source_path: String,
    pub proposed_dest: String,
    pub reason: String,
    pub status: String,
    pub batch_id: Option<String>,
    pub thumbnail_path: Option<String>,
    pub tags: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct OrganiseBatchView {
    pub batch_id: String,
    pub item_count: i64,
    pub executed_at: i64,
}

#[derive(Debug, Clone)]
pub struct FaceDetectionRecord {
    pub face_id: String,
    pub media_id: String,
    pub bounds_with_crop: String,
    pub model_version: String,
    pub embedding: Vec<f32>,
    pub quality_score: f32,
    pub is_core: bool,
    pub yaw_angle: Option<f32>,
}

#[derive(Debug, Clone)]
pub struct FaceClusterRecord {
    pub faces: Vec<FaceDetectionRecord>,
    pub prototypes: Vec<Vec<f32>>,
}

#[derive(Debug, Clone)]
pub struct MergeSuggestionRecord {
    pub cluster_a: usize,
    pub cluster_b: usize,
    pub similarity: f32,
}

#[derive(Debug, Clone)]
pub struct ExistingPersonCluster {
    pub person_id: String,
    pub media_ids: std::collections::HashSet<String>,
    pub prototypes: Vec<Vec<f32>>,
}

fn f32_slice_to_le_bytes(v: &[f32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(v.len() * 4);
    for &x in v {
        out.extend_from_slice(&x.to_le_bytes());
    }
    out
}

fn le_bytes_to_f32_vec(bytes: &[u8]) -> Vec<f32> {
    bytes
        .chunks_exact(4)
        .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
        .collect()
}

#[derive(Debug)]
pub struct ThumbnailWorkItem {
    pub id: String,
    pub path: std::path::PathBuf,
    pub modified_at: i64,
    pub mime_type: String,
}

#[derive(Debug)]
pub struct ThumbnailRecord {
    pub media_id: String,
    pub cache_key: String,
    pub path: std::path::PathBuf,
    pub width: i64,
    pub height: i64,
    pub source_width: Option<i64>,
    pub source_height: Option<i64>,
    pub perceptual_hash: Option<String>,
}

pub struct Catalogue {
    conn: Connection,
}

fn ts(t: Option<SystemTime>) -> Option<i64> {
    t.and_then(|x| x.duration_since(UNIX_EPOCH).ok())
        .map(|x| x.as_secs() as i64)
}

fn build_media_filter_sql(q: &MediaQuery) -> (String, Vec<String>, Vec<Value>) {
    let mut clauses: Vec<String> = Vec::new();
    let mut bind_vals: Vec<Value> = Vec::new();
    let mut join_album = "";

    if let Some(ref folder) = q.folder_path {
        let prefix = folder.trim_end_matches(['\\', '/']).to_owned();
        let idx = bind_vals.len() + 1;
        clauses.push(format!(
            "substr(m.path, 1, length(?{idx})) = ?{idx} AND substr(m.path, length(?{idx}) + 1, 1) IN ('\\', '/')"
        ));
        bind_vals.push(Value::Text(prefix));
    }
    if let Some(ref album_id) = q.album_id {
        join_album = "INNER JOIN album_items ai ON ai.media_id = m.id";
        let idx = bind_vals.len() + 1;
        clauses.push(format!("ai.album_id = ?{idx}"));
        bind_vals.push(Value::Text(album_id.clone()));
    }
    if q.favourites_only.unwrap_or(false) {
        clauses.push("COALESCE(mf.is_favourite, 0) = 1".to_owned());
    }
    if q.geotagged_only.unwrap_or(false) {
        clauses.push("mm.gps_lat IS NOT NULL AND mm.gps_lon IS NOT NULL".to_owned());
    }
    if q.hidden_only.unwrap_or(false) {
        clauses.push("mf.is_hidden = 1".to_owned());
    } else if !q.include_hidden.unwrap_or(false) {
        clauses.push(
            "NOT EXISTS (SELECT 1 FROM media_flags mf_h WHERE mf_h.media_id = m.id AND mf_h.is_hidden = 1)"
                .to_owned(),
        );
    }
    if let Some(ref kind) = q.media_kind {
        if kind == "image" {
            clauses.push("m.mime_type LIKE 'image/%'".to_owned());
        } else if kind == "video" {
            clauses.push("m.mime_type LIKE 'video/%'".to_owned());
        }
    }
    let mut join_cat = "";
    if let Some(ref cat) = q.category {
        join_cat = "INNER JOIN classifications cls ON cls.media_id = m.id";
        let idx = bind_vals.len() + 1;
        clauses.push(format!("cls.category = ?{idx}"));
        bind_vals.push(Value::Text(cat.clone()));
    }
    let mut join_person = "";
    if let Some(ref pid) = q.person_id {
        join_person =
            "INNER JOIN (SELECT DISTINCT media_id, person_id FROM face_detections) fd ON fd.media_id = m.id";
        let idx = bind_vals.len() + 1;
        clauses.push(format!("fd.person_id = ?{idx}"));
        bind_vals.push(Value::Text(pid.clone()));
    }
    let mut join_tag = "";
    if let Some(ref tag_name) = q.tag {
        let trimmed = tag_name.trim();
        if !trimmed.is_empty() {
            join_tag =
                "INNER JOIN media_tags mt_f ON mt_f.media_id = m.id INNER JOIN tags tg_f ON tg_f.id = mt_f.tag_id";
            let idx = bind_vals.len() + 1;
            clauses.push(format!("tg_f.name = ?{idx}"));
            bind_vals.push(Value::Text(trimmed.to_owned()));
        }
    }
    if let Some(min_rating) = q.min_rating {
        if min_rating > 0 {
            let idx = bind_vals.len() + 1;
            clauses.push(format!("COALESCE(mf.rating, 0) >= ?{idx}"));
            bind_vals.push(Value::Integer(min_rating));
        }
    }
    if let Some(days) = q.recent_days {
        if days > 0 {
            let cutoff = ts(Some(SystemTime::now())).unwrap_or(0) - days * 86_400;
            let idx = bind_vals.len() + 1;
            clauses.push(format!(
                "COALESCE(mm.capture_at, m.modified_at, 0) >= ?{idx}"
            ));
            bind_vals.push(Value::Integer(cutoff));
        }
    }
    let mut join_ocr = "";
    if let Some(ref search) = q.search {
        let trimmed = search.trim();
        if !trimmed.is_empty() {
            join_ocr = "LEFT JOIN ocr_text ot ON ot.media_id=m.id";
            let idx = bind_vals.len() + 1;
            clauses.push(format!(
                "(m.filename LIKE '%' || ?{idx} || '%' OR m.path LIKE '%' || ?{idx} || '%' OR COALESCE(mm.camera_make,'') LIKE '%' || ?{idx} || '%' OR COALESCE(mm.camera_model,'') LIKE '%' || ?{idx} || '%' OR COALESCE(ot.text,'') LIKE '%' || ?{idx} || '%' OR EXISTS (SELECT 1 FROM media_tags mt_s JOIN tags tg_s ON tg_s.id=mt_s.tag_id WHERE mt_s.media_id=m.id AND tg_s.name LIKE '%' || ?{idx} || '%'))"
            ));
            bind_vals.push(Value::Text(trimmed.to_owned()));
        }
    }

    let joins_sql = format!(
        "{join_album} {join_cat} {join_person} {join_tag}
         LEFT JOIN media_metadata mm ON mm.media_id=m.id
         LEFT JOIN thumbnails t ON t.media_id=m.id
         LEFT JOIN media_flags mf ON mf.media_id=m.id
         {join_ocr}"
    );
    (joins_sql, clauses, bind_vals)
}

impl Catalogue {
    pub fn open(path: &Path) -> Result<Self, Error> {
        let conn = Connection::open(path)?;
        conn.execute_batch(
            "PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL; PRAGMA foreign_keys=ON; PRAGMA busy_timeout=5000;",
        )?;
        let c = Self { conn };
        c.migrate()?;
        Ok(c)
    }

    pub fn open_read_only(path: &Path) -> Result<Self, Error> {
        let conn = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        conn.execute_batch("PRAGMA busy_timeout=5000;")?;
        Ok(Self { conn })
    }

    fn migrate(&self) -> Result<(), Error> {
        self.conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS schema_migrations(version INTEGER PRIMARY KEY);
             CREATE TABLE IF NOT EXISTS roots(id TEXT PRIMARY KEY,path TEXT NOT NULL UNIQUE,created_at INTEGER NOT NULL);
             CREATE TABLE IF NOT EXISTS folders(id INTEGER PRIMARY KEY,root_id TEXT NOT NULL REFERENCES roots(id),path TEXT NOT NULL,UNIQUE(root_id,path));
             CREATE TABLE IF NOT EXISTS media_files(id TEXT PRIMARY KEY,root_id TEXT NOT NULL REFERENCES roots(id),path TEXT NOT NULL UNIQUE,filename TEXT NOT NULL,extension TEXT,size_bytes INTEGER NOT NULL,created_at INTEGER,modified_at INTEGER,mime_type TEXT NOT NULL,indexing_status TEXT NOT NULL DEFAULT 'indexed');
             CREATE INDEX IF NOT EXISTS ix_media_root_path ON media_files(root_id,path);
             CREATE INDEX IF NOT EXISTS ix_media_modified ON media_files(modified_at DESC);
             CREATE TABLE IF NOT EXISTS media_metadata(media_id TEXT PRIMARY KEY REFERENCES media_files(id),width INTEGER,height INTEGER,orientation INTEGER,camera_make TEXT,camera_model TEXT,capture_at INTEGER,gps_lat REAL,gps_lon REAL,sha256 TEXT,perceptual_hash TEXT);
             CREATE TABLE IF NOT EXISTS thumbnails(media_id TEXT PRIMARY KEY REFERENCES media_files(id),cache_key TEXT NOT NULL,path TEXT NOT NULL,width INTEGER NOT NULL,height INTEGER NOT NULL,created_at INTEGER NOT NULL);
             CREATE TABLE IF NOT EXISTS albums(id TEXT PRIMARY KEY,name TEXT NOT NULL,kind TEXT NOT NULL DEFAULT 'manual',query TEXT);
             CREATE TABLE IF NOT EXISTS album_items(album_id TEXT REFERENCES albums(id),media_id TEXT REFERENCES media_files(id),position INTEGER,PRIMARY KEY(album_id,media_id));
             CREATE TABLE IF NOT EXISTS tags(id TEXT PRIMARY KEY,name TEXT NOT NULL UNIQUE);
             CREATE TABLE IF NOT EXISTS media_tags(media_id TEXT REFERENCES media_files(id),tag_id TEXT REFERENCES tags(id),PRIMARY KEY(media_id,tag_id));
             CREATE TABLE IF NOT EXISTS people(id TEXT PRIMARY KEY,name TEXT);
             CREATE TABLE IF NOT EXISTS face_detections(id TEXT PRIMARY KEY,media_id TEXT REFERENCES media_files(id),person_id TEXT REFERENCES people(id),bounds TEXT);
             CREATE TABLE IF NOT EXISTS duplicate_groups(id TEXT PRIMARY KEY,kind TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS classifications(id TEXT PRIMARY KEY,media_id TEXT REFERENCES media_files(id),category TEXT NOT NULL,confidence REAL NOT NULL);
             CREATE TABLE IF NOT EXISTS backup_jobs(id TEXT PRIMARY KEY,profile_name TEXT,status TEXT);
             CREATE TABLE IF NOT EXISTS backup_items(id TEXT PRIMARY KEY,job_id TEXT REFERENCES backup_jobs(id),media_id TEXT REFERENCES media_files(id),status TEXT);
             CREATE TABLE IF NOT EXISTS settings(key TEXT PRIMARY KEY,value TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS scan_sessions(id TEXT PRIMARY KEY,root_id TEXT REFERENCES roots(id),started_at INTEGER,finished_at INTEGER,status TEXT);
             INSERT OR IGNORE INTO schema_migrations VALUES(1);
             CREATE TABLE IF NOT EXISTS media_flags(media_id TEXT PRIMARY KEY REFERENCES media_files(id),is_favourite INTEGER NOT NULL DEFAULT 0,rating INTEGER NOT NULL DEFAULT 0);
             CREATE INDEX IF NOT EXISTS ix_media_filename ON media_files(filename);
             INSERT OR IGNORE INTO schema_migrations VALUES(2);
             CREATE TABLE IF NOT EXISTS backup_profiles(id TEXT PRIMARY KEY,name TEXT NOT NULL UNIQUE,album_ids_json TEXT NOT NULL,dest_path TEXT NOT NULL,layout TEXT NOT NULL,verify_mode TEXT NOT NULL,created_at INTEGER NOT NULL);
             CREATE TABLE IF NOT EXISTS backup_runs(id TEXT PRIMARY KEY,profile_name TEXT,dest_path TEXT NOT NULL,layout TEXT NOT NULL,verify_mode TEXT NOT NULL,status TEXT NOT NULL,copied INTEGER NOT NULL DEFAULT 0,skipped INTEGER NOT NULL DEFAULT 0,failed INTEGER NOT NULL DEFAULT 0,bytes_copied INTEGER NOT NULL DEFAULT 0,started_at INTEGER NOT NULL,finished_at INTEGER);
             CREATE TABLE IF NOT EXISTS backup_manifest(dest_root TEXT NOT NULL,media_id TEXT NOT NULL REFERENCES media_files(id),dest_path TEXT NOT NULL,source_size INTEGER NOT NULL,source_mtime INTEGER NOT NULL,sha256 TEXT,status TEXT NOT NULL,error TEXT,updated_at INTEGER NOT NULL,PRIMARY KEY(dest_root,media_id));
             INSERT OR IGNORE INTO schema_migrations VALUES(3);
             CREATE TABLE IF NOT EXISTS duplicate_group_items(group_id TEXT NOT NULL REFERENCES duplicate_groups(id),media_id TEXT NOT NULL REFERENCES media_files(id),PRIMARY KEY(group_id,media_id));
             CREATE TABLE IF NOT EXISTS ocr_text(media_id TEXT PRIMARY KEY REFERENCES media_files(id),text TEXT NOT NULL,updated_at INTEGER NOT NULL);
             INSERT OR IGNORE INTO schema_migrations VALUES(4);",
        )?;
        let version: i64 = self
            .conn
            .query_row(
                "SELECT COALESCE(MAX(version), 0) FROM schema_migrations",
                [],
                |r| r.get(0),
            )
            .unwrap_or(0);
        if version < 5 {
            let has_sort_at: bool = self
                .conn
                .prepare("PRAGMA table_info(media_files)")?
                .query_map([], |r| r.get::<_, String>(1))?
                .filter_map(Result::ok)
                .any(|col| col == "sort_at");
            if !has_sort_at {
                self.conn.execute_batch(
                    "ALTER TABLE media_files ADD COLUMN sort_at INTEGER NOT NULL DEFAULT 0;",
                )?;
            }
            self.conn.execute_batch(
                "UPDATE media_files SET sort_at = COALESCE((SELECT capture_at FROM media_metadata WHERE media_id=media_files.id), modified_at, 0) WHERE sort_at = 0;
                 CREATE INDEX IF NOT EXISTS ix_media_sort_at_id ON media_files(sort_at DESC, id DESC);
                 CREATE INDEX IF NOT EXISTS ix_classifications_cat ON classifications(category);
                 CREATE INDEX IF NOT EXISTS ix_classifications_media ON classifications(media_id);
                 CREATE INDEX IF NOT EXISTS ix_media_flags_fav_rating ON media_flags(is_favourite, rating);
                 CREATE INDEX IF NOT EXISTS ix_media_meta_phash ON media_metadata(perceptual_hash);
                 CREATE INDEX IF NOT EXISTS ix_media_meta_sha256 ON media_metadata(sha256);
                 INSERT OR IGNORE INTO schema_migrations VALUES(5);",
            )?;
        }
        if version < 6 {
            self.conn.execute_batch(
                "CREATE TABLE IF NOT EXISTS face_embeddings (
                    face_id TEXT PRIMARY KEY REFERENCES face_detections(id),
                    model_version TEXT NOT NULL,
                    embedding BLOB NOT NULL,
                    quality_score REAL NOT NULL,
                    is_core INTEGER NOT NULL,
                    yaw_angle REAL
                 );
                 CREATE TABLE IF NOT EXISTS person_prototypes (
                    person_id TEXT NOT NULL REFERENCES people(id),
                    prototype_idx INTEGER NOT NULL,
                    embedding BLOB NOT NULL,
                    PRIMARY KEY (person_id, prototype_idx)
                 );
                 CREATE TABLE IF NOT EXISTS merge_suggestions (
                    person_a TEXT NOT NULL REFERENCES people(id),
                    person_b TEXT NOT NULL REFERENCES people(id),
                    similarity REAL NOT NULL,
                    status TEXT NOT NULL DEFAULT 'pending',
                    PRIMARY KEY (person_a, person_b)
                 );
                 INSERT OR IGNORE INTO schema_migrations VALUES(6);",
            )?;
        }
        if version < 7 {
            self.conn.execute_batch(
                "CREATE TABLE IF NOT EXISTS media_face_scans (
                    media_id TEXT PRIMARY KEY REFERENCES media_files(id),
                    model_name TEXT NOT NULL,
                    scanned_at INTEGER NOT NULL
                 );
                 INSERT OR IGNORE INTO media_face_scans(media_id, model_name, scanned_at)
                 SELECT DISTINCT fd.media_id,
                        CASE
                            WHEN fe.model_version LIKE 'arcface%' THEN 'scrfd_buffalo_l'
                            WHEN fe.model_version LIKE 'ultralight%' THEN 'ultra_light_rfb_320'
                            WHEN fe.model_version LIKE 'pyramidbox%' THEN 'pyramidbox_onnx'
                            ELSE 'windows_native'
                        END,
                        strftime('%s', 'now')
                 FROM face_detections fd
                 LEFT JOIN face_embeddings fe ON fe.face_id = fd.id;
                 INSERT OR IGNORE INTO schema_migrations VALUES(7);",
            )?;
        }
        if version < 8 {
            self.conn.execute_batch(
                "CREATE TABLE IF NOT EXISTS organise_plans (
                    id TEXT PRIMARY KEY,
                    root_id TEXT REFERENCES roots(id),
                    media_id TEXT REFERENCES media_files(id),
                    source_path TEXT NOT NULL,
                    proposed_dest TEXT NOT NULL,
                    reason TEXT NOT NULL,
                    status TEXT NOT NULL DEFAULT 'pending',
                    batch_id TEXT,
                    updated_at INTEGER NOT NULL
                 );
                 CREATE INDEX IF NOT EXISTS ix_organise_status ON organise_plans(status);
                 INSERT OR IGNORE INTO schema_migrations VALUES(8);",
            )?;
        }
        if version < 9 {
            let mut has_fc = false;
            let mut has_tb = false;
            {
                let mut stmt = self.conn.prepare("PRAGMA table_info(folders)")?;
                let cols = stmt
                    .query_map([], |r| r.get::<_, String>(1))?
                    .filter_map(Result::ok);
                for col in cols {
                    if col == "file_count" {
                        has_fc = true;
                    } else if col == "total_bytes" {
                        has_tb = true;
                    }
                }
            }
            if !has_fc {
                self.conn.execute_batch(
                    "ALTER TABLE folders ADD COLUMN file_count INTEGER NOT NULL DEFAULT 0;",
                )?;
            }
            if !has_tb {
                self.conn.execute_batch(
                    "ALTER TABLE folders ADD COLUMN total_bytes INTEGER NOT NULL DEFAULT 0;",
                )?;
            }
            let mut counts: std::collections::HashMap<String, (i64, i64)> =
                std::collections::HashMap::new();
            {
                let mut m_stmt = self
                    .conn
                    .prepare("SELECT path,size_bytes FROM media_files")?;
                let mut rows = m_stmt.query([])?;
                while let Some(row) = rows.next()? {
                    let file_path: String = row.get(0)?;
                    let size: i64 = row.get(1)?;
                    if let Some(parent) = Path::new(&file_path).parent() {
                        let key = parent.to_string_lossy().into_owned();
                        let entry = counts.entry(key).or_insert((0, 0));
                        entry.0 += 1;
                        entry.1 += size;
                    }
                }
            }
            let tx = self.conn.unchecked_transaction()?;
            tx.execute("UPDATE folders SET file_count=0, total_bytes=0", [])?;
            {
                let mut upd =
                    tx.prepare("UPDATE folders SET file_count=?, total_bytes=? WHERE path=?")?;
                for (path, (cnt, bytes)) in counts {
                    upd.execute(params![cnt, bytes, path])?;
                }
            }
            tx.execute("INSERT OR IGNORE INTO schema_migrations VALUES(9)", [])?;
            tx.commit()?;
        }
        if version < 10 {
            let has_hidden: bool = self
                .conn
                .prepare("PRAGMA table_info(media_flags)")?
                .query_map([], |r| r.get::<_, String>(1))?
                .filter_map(Result::ok)
                .any(|col| col == "is_hidden");
            if !has_hidden {
                self.conn.execute_batch(
                    "ALTER TABLE media_flags ADD COLUMN is_hidden INTEGER NOT NULL DEFAULT 0;",
                )?;
            }
            self.conn.execute_batch(
                "CREATE INDEX IF NOT EXISTS ix_media_flags_hidden_fav_rating ON media_flags(is_hidden, is_favourite, rating);
                 CREATE INDEX IF NOT EXISTS ix_media_meta_gps ON media_metadata(gps_lat, gps_lon) WHERE gps_lat IS NOT NULL AND gps_lon IS NOT NULL;
                 INSERT OR IGNORE INTO schema_migrations VALUES(10);",
            )?;
        }
        if version < 11 {
            let existing_cols: std::collections::HashSet<String> = self
                .conn
                .prepare("PRAGMA table_info(media_metadata)")?
                .query_map([], |r| r.get::<_, String>(1))?
                .filter_map(Result::ok)
                .collect();
            for (col, ddl) in [
                (
                    "lens_model",
                    "ALTER TABLE media_metadata ADD COLUMN lens_model TEXT;",
                ),
                (
                    "focal_length_mm",
                    "ALTER TABLE media_metadata ADD COLUMN focal_length_mm REAL;",
                ),
                (
                    "aperture_f",
                    "ALTER TABLE media_metadata ADD COLUMN aperture_f REAL;",
                ),
                (
                    "shutter_speed",
                    "ALTER TABLE media_metadata ADD COLUMN shutter_speed TEXT;",
                ),
                ("iso", "ALTER TABLE media_metadata ADD COLUMN iso INTEGER;"),
            ] {
                if !existing_cols.contains(col) {
                    self.conn.execute_batch(ddl)?;
                }
            }
            self.conn
                .execute_batch("INSERT OR IGNORE INTO schema_migrations VALUES(11);")?;
        }
        if version < 12 {
            self.conn.execute_batch(
                "CREATE TABLE IF NOT EXISTS media_edits (
                    media_id TEXT PRIMARY KEY REFERENCES media_files(id),
                    schema_version INTEGER NOT NULL,
                    source_fingerprint TEXT NOT NULL,
                    edit_json TEXT NOT NULL,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                 );
                 INSERT OR IGNORE INTO schema_migrations VALUES(12);",
            )?;
        }
        if version < 13 {
            let has_cur_rev: bool = self
                .conn
                .prepare("PRAGMA table_info(media_edits)")?
                .query_map([], |r| r.get::<_, String>(1))?
                .filter_map(Result::ok)
                .any(|col| col == "current_revision_id");
            if !has_cur_rev {
                self.conn.execute_batch(
                    "ALTER TABLE media_edits ADD COLUMN current_revision_id TEXT;",
                )?;
            }
            self.conn.execute_batch(
                "CREATE TABLE IF NOT EXISTS media_edit_revisions (
                    revision_id TEXT PRIMARY KEY,
                    media_id TEXT NOT NULL REFERENCES media_files(id),
                    parent_revision_id TEXT,
                    schema_version INTEGER NOT NULL,
                    source_fingerprint TEXT NOT NULL,
                    edit_json TEXT NOT NULL,
                    label TEXT NOT NULL DEFAULT 'Edit',
                    created_at INTEGER NOT NULL
                 );
                 CREATE INDEX IF NOT EXISTS ix_edit_revisions_media ON media_edit_revisions(media_id, created_at DESC);
                 INSERT OR IGNORE INTO schema_migrations VALUES(13);",
            )?;
        }
        if version < 14 {
            let cols: std::collections::HashSet<String> = self
                .conn
                .prepare("PRAGMA table_info(media_metadata)")?
                .query_map([], |r| r.get::<_, String>(1))?
                .filter_map(Result::ok)
                .collect();
            for (col, ddl) in [
                (
                    "duration_ms",
                    "ALTER TABLE media_metadata ADD COLUMN duration_ms INTEGER;",
                ),
                (
                    "video_codec",
                    "ALTER TABLE media_metadata ADD COLUMN video_codec TEXT;",
                ),
                (
                    "audio_codec",
                    "ALTER TABLE media_metadata ADD COLUMN audio_codec TEXT;",
                ),
                ("fps", "ALTER TABLE media_metadata ADD COLUMN fps REAL;"),
            ] {
                if !cols.contains(col) {
                    self.conn.execute_batch(ddl)?;
                }
            }
            self.conn
                .execute_batch("INSERT OR IGNORE INTO schema_migrations VALUES(14);")?;
        }
        if version < 15 {
            let has_watch: bool = self
                .conn
                .prepare("PRAGMA table_info(roots)")?
                .query_map([], |r| r.get::<_, String>(1))?
                .filter_map(Result::ok)
                .any(|c| c == "watch_enabled");
            if !has_watch {
                self.conn.execute_batch(
                    "ALTER TABLE roots ADD COLUMN watch_enabled INTEGER NOT NULL DEFAULT 1;",
                )?;
            }
            self.conn
                .execute_batch("INSERT OR IGNORE INTO schema_migrations VALUES(15);")?;
        }
        if version < 16 {
            self.conn.execute_batch(
                "CREATE TABLE IF NOT EXISTS import_manifests (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    batch_id TEXT NOT NULL,
                    source_dir TEXT NOT NULL,
                    dest_dir TEXT NOT NULL,
                    sha256 TEXT NOT NULL,
                    source_path TEXT NOT NULL,
                    dest_path TEXT NOT NULL,
                    imported_at INTEGER NOT NULL
                 );
                 CREATE INDEX IF NOT EXISTS ix_import_sha256 ON import_manifests(sha256);
                 INSERT OR IGNORE INTO schema_migrations VALUES(16);",
            )?;
        }
        if version < 17 {
            self.conn.execute_batch(
                "CREATE TABLE IF NOT EXISTS media_embeddings (
                    media_id TEXT PRIMARY KEY REFERENCES media_files(id),
                    model TEXT NOT NULL,
                    dim INTEGER NOT NULL,
                    embedding BLOB NOT NULL,
                    updated_at INTEGER NOT NULL
                 );
                 CREATE TABLE IF NOT EXISTS smart_albums (
                    id TEXT PRIMARY KEY,
                    name TEXT NOT NULL,
                    query_json TEXT NOT NULL,
                    created_at INTEGER NOT NULL
                 );
                 INSERT OR IGNORE INTO schema_migrations VALUES(17);",
            )?;
        }
        Ok(())
    }

    pub fn root_exists(&self, path: &str) -> Result<bool, Error> {
        Ok(self
            .conn
            .query_row("SELECT 1 FROM roots WHERE path=?", [path], |_| Ok(()))
            .optional()?
            .is_some())
    }

    fn resolve_root_id(conn: &Connection, root_path: &Path) -> String {
        let p = root_path.to_string_lossy();
        if let Ok(Some(existing)) = conn
            .query_row("SELECT id FROM roots WHERE path=?", [p.as_ref()], |r| {
                r.get::<_, String>(0)
            })
            .optional()
        {
            return existing;
        }
        Uuid::new_v5(&Uuid::NAMESPACE_URL, p.as_bytes()).to_string()
    }

    pub fn add_scan(&mut self, root_path: &Path, media: &[ScannedMedia]) -> Result<(), Error> {
        let root_id = Self::resolve_root_id(&self.conn, root_path);
        let now = ts(Some(SystemTime::now())).unwrap_or(0);
        let tx = self.conn.transaction()?;
        tx.execute(
            "INSERT OR IGNORE INTO roots(id,path,created_at)VALUES(?,?,?)",
            params![root_id, root_path.to_string_lossy(), now],
        )?;
        {
            let mut folder_paths = std::collections::BTreeSet::new();
            let mut folder_counts: std::collections::HashMap<String, (i64, i64)> =
                std::collections::HashMap::new();
            folder_paths.insert(root_path.to_string_lossy().into_owned());
            for m in media {
                if let Some(parent) = m.path.parent() {
                    let entry = folder_counts
                        .entry(parent.to_string_lossy().into_owned())
                        .or_insert((0, 0));
                    entry.0 += 1;
                    entry.1 += m.size_bytes;
                }
                let mut cur = m.path.parent();
                while let Some(dir) = cur {
                    if !dir.starts_with(root_path) {
                        break;
                    }
                    folder_paths.insert(dir.to_string_lossy().into_owned());
                    if dir == root_path {
                        break;
                    }
                    cur = dir.parent();
                }
            }
            tx.execute(
                "UPDATE folders SET file_count=0, total_bytes=0 WHERE root_id=?",
                [&root_id],
            )?;
            let mut folder_stmt = tx.prepare(
                "INSERT INTO folders(root_id,path,file_count,total_bytes)VALUES(?,?,?,?)
                 ON CONFLICT(root_id,path) DO UPDATE SET file_count=excluded.file_count,total_bytes=excluded.total_bytes",
            )?;
            for folder in folder_paths {
                let (cnt, bytes) = folder_counts.get(&folder).copied().unwrap_or((0, 0));
                folder_stmt.execute(params![root_id, folder, cnt, bytes])?;
            }

            let mut existing: std::collections::HashMap<String, (String, i64, Option<i64>)> =
                std::collections::HashMap::new();
            {
                let mut ex_stmt = tx.prepare(
                    "SELECT id,path,size_bytes,modified_at FROM media_files WHERE root_id=?",
                )?;
                let mut rows = ex_stmt.query([&root_id])?;
                while let Some(row) = rows.next()? {
                    let id: String = row.get(0)?;
                    let path: String = row.get(1)?;
                    let size: i64 = row.get(2)?;
                    let modified: Option<i64> = row.get(3)?;
                    existing.insert(path, (id, size, modified));
                }
            }

            let mut media_stmt = tx.prepare(
                "INSERT INTO media_files(id,root_id,path,filename,extension,size_bytes,created_at,modified_at,sort_at,mime_type,indexing_status)
                 VALUES(?,?,?,?,?,?,?,?,?,?,'indexed')
                 ON CONFLICT(path) DO UPDATE SET size_bytes=excluded.size_bytes,modified_at=excluded.modified_at,sort_at=excluded.sort_at,mime_type=excluded.mime_type,indexing_status='indexed'",
            )?;
            let mut meta_stmt = tx.prepare(
                "INSERT INTO media_metadata(media_id,width,height)VALUES(?,?,?)
                 ON CONFLICT(media_id) DO UPDATE SET width=COALESCE(excluded.width,media_metadata.width),height=COALESCE(excluded.height,media_metadata.height)",
            )?;
            for m in media {
                let path_str = m.path.to_string_lossy();
                let mod_ts = ts(m.modified_at);
                if let Some((_, old_size, old_mod)) = existing.remove(path_str.as_ref()) {
                    if old_size == m.size_bytes && old_mod == mod_ts {
                        continue;
                    }
                }
                let ext = m
                    .path
                    .extension()
                    .and_then(|x| x.to_str())
                    .unwrap_or("")
                    .to_ascii_lowercase();
                let sort_at = mod_ts.unwrap_or(0);
                media_stmt.execute(params![
                    m.id.to_string(),
                    root_id,
                    path_str.as_ref(),
                    m.filename,
                    ext,
                    m.size_bytes,
                    ts(m.created_at),
                    mod_ts,
                    sort_at,
                    m.mime_type
                ])?;
                meta_stmt.execute(params![m.id.to_string(), m.width, m.height])?;
            }

            if !existing.is_empty() {
                let mut del_thumb = tx.prepare("DELETE FROM thumbnails WHERE media_id=?")?;
                let mut del_meta = tx.prepare("DELETE FROM media_metadata WHERE media_id=?")?;
                let mut del_album = tx.prepare("DELETE FROM album_items WHERE media_id=?")?;
                let mut del_tag = tx.prepare("DELETE FROM media_tags WHERE media_id=?")?;
                let mut del_face_emb = tx.prepare(
                    "DELETE FROM face_embeddings WHERE face_id IN (SELECT id FROM face_detections WHERE media_id=?)",
                )?;
                let mut del_face = tx.prepare("DELETE FROM face_detections WHERE media_id=?")?;
                let mut del_cls = tx.prepare("DELETE FROM classifications WHERE media_id=?")?;
                let mut del_dup =
                    tx.prepare("DELETE FROM duplicate_group_items WHERE media_id=?")?;
                let mut del_ocr = tx.prepare("DELETE FROM ocr_text WHERE media_id=?")?;
                let mut del_face_scan =
                    tx.prepare("DELETE FROM media_face_scans WHERE media_id=?")?;
                let mut del_org = tx.prepare("DELETE FROM organise_plans WHERE media_id=?")?;
                let mut del_bak = tx.prepare("DELETE FROM backup_items WHERE media_id=?")?;
                let mut del_manifest =
                    tx.prepare("DELETE FROM backup_manifest WHERE media_id=?")?;
                let mut del_flags = tx.prepare("DELETE FROM media_flags WHERE media_id=?")?;
                let mut del_file = tx.prepare("DELETE FROM media_files WHERE id=?")?;
                for (_, (stale_id, _, _)) in existing {
                    del_thumb.execute([&stale_id])?;
                    del_meta.execute([&stale_id])?;
                    del_album.execute([&stale_id])?;
                    del_tag.execute([&stale_id])?;
                    del_face_emb.execute([&stale_id])?;
                    del_face.execute([&stale_id])?;
                    del_cls.execute([&stale_id])?;
                    del_dup.execute([&stale_id])?;
                    del_ocr.execute([&stale_id])?;
                    del_face_scan.execute([&stale_id])?;
                    del_org.execute([&stale_id])?;
                    del_bak.execute([&stale_id])?;
                    del_manifest.execute([&stale_id])?;
                    del_flags.execute([&stale_id])?;
                    del_file.execute([&stale_id])?;
                }
                tx.execute(
                    "DELETE FROM person_prototypes WHERE person_id NOT IN (SELECT DISTINCT person_id FROM face_detections WHERE person_id IS NOT NULL)",
                    [],
                )?;
                tx.execute(
                    "DELETE FROM merge_suggestions WHERE person_a NOT IN (SELECT DISTINCT person_id FROM face_detections WHERE person_id IS NOT NULL) OR person_b NOT IN (SELECT DISTINCT person_id FROM face_detections WHERE person_id IS NOT NULL)",
                    [],
                )?;
                tx.execute(
                    "DELETE FROM people WHERE id NOT IN (SELECT DISTINCT person_id FROM face_detections WHERE person_id IS NOT NULL)",
                    [],
                )?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn ensure_root(&self, root_path: &Path) -> Result<String, Error> {
        let root_id = Self::resolve_root_id(&self.conn, root_path);
        let now = ts(Some(SystemTime::now())).unwrap_or(0);
        self.conn.execute(
            "INSERT OR IGNORE INTO roots(id,path,created_at)VALUES(?,?,?)",
            params![root_id, root_path.to_string_lossy(), now],
        )?;
        Ok(root_id)
    }

    /// Streaming batch upsert: preserves existing `media_files.id` and all user/AI annotations.
    pub fn add_scan_batch(
        &mut self,
        root_path: &Path,
        media: &[ScannedMedia],
    ) -> Result<(), Error> {
        if media.is_empty() {
            return Ok(());
        }
        let root_id = self.ensure_root(root_path)?;
        let tx = self.conn.transaction()?;
        {
            let mut check_stmt = tx.prepare(
                "SELECT size_bytes, modified_at FROM media_files WHERE path=? AND root_id=?",
            )?;
            let mut media_stmt = tx.prepare(
                "INSERT INTO media_files(id,root_id,path,filename,extension,size_bytes,created_at,modified_at,sort_at,mime_type,indexing_status)
                 VALUES(?,?,?,?,?,?,?,?,?,?,'indexed')
                 ON CONFLICT(path) DO UPDATE SET size_bytes=excluded.size_bytes,modified_at=excluded.modified_at,sort_at=excluded.sort_at,mime_type=excluded.mime_type,indexing_status='indexed'",
            )?;
            let mut meta_stmt = tx.prepare(
                "INSERT INTO media_metadata(media_id,width,height)VALUES(?,?,?)
                 ON CONFLICT(media_id) DO UPDATE SET width=COALESCE(excluded.width,media_metadata.width),height=COALESCE(excluded.height,media_metadata.height)",
            )?;
            for m in media {
                let path_str = m.path.to_string_lossy();
                let mod_ts = ts(m.modified_at);
                let unchanged: bool = check_stmt
                    .query_row(params![path_str.as_ref(), &root_id], |r| {
                        Ok((r.get::<_, i64>(0)?, r.get::<_, Option<i64>>(1)?))
                    })
                    .optional()?
                    .map(|(sz, mt)| sz == m.size_bytes && mt == mod_ts)
                    .unwrap_or(false);
                if unchanged {
                    continue;
                }
                let ext = m
                    .path
                    .extension()
                    .and_then(|x| x.to_str())
                    .unwrap_or("")
                    .to_ascii_lowercase();
                let sort_at = mod_ts.unwrap_or(0);
                media_stmt.execute(params![
                    m.id.to_string(),
                    root_id,
                    path_str.as_ref(),
                    m.filename,
                    ext,
                    m.size_bytes,
                    ts(m.created_at),
                    mod_ts,
                    sort_at,
                    m.mime_type
                ])?;
                meta_stmt.execute(params![m.id.to_string(), m.width, m.height])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Reconciles missing files and folder counts ONLY after a complete, uncancelled scan.
    pub fn reconcile_root_after_scan(
        &mut self,
        root_path: &Path,
        seen_paths: &std::collections::HashSet<String>,
    ) -> Result<(), Error> {
        let root_id = Self::resolve_root_id(&self.conn, root_path);
        let tx = self.conn.transaction()?;
        struct StaleRow {
            id: String,
            path: String,
            filename: String,
            size_bytes: i64,
            modified_at: Option<i64>,
            sha256: Option<String>,
        }
        struct SeenCandidate {
            id: String,
            path: String,
            filename: String,
            modified_at: Option<i64>,
            is_unassociated: bool,
        }
        let mut stale_rows: Vec<StaleRow> = Vec::new();
        let mut seen_by_size: std::collections::HashMap<i64, Vec<SeenCandidate>> =
            std::collections::HashMap::new();
        let mut folder_paths = std::collections::BTreeSet::new();
        let mut folder_counts: std::collections::HashMap<String, (i64, i64)> =
            std::collections::HashMap::new();
        folder_paths.insert(root_path.to_string_lossy().into_owned());
        {
            let mut stmt = tx.prepare(
                "SELECT m.id,m.path,m.filename,m.size_bytes,m.modified_at,mm.sha256,
                        (NOT EXISTS(SELECT 1 FROM album_items ai WHERE ai.media_id=m.id)
                         AND NOT EXISTS(SELECT 1 FROM media_edits me WHERE me.media_id=m.id)
                         AND NOT EXISTS(SELECT 1 FROM media_edit_revisions mer WHERE mer.media_id=m.id)
                         AND NOT EXISTS(SELECT 1 FROM media_tags mt WHERE mt.media_id=m.id)
                         AND NOT EXISTS(SELECT 1 FROM face_detections fd WHERE fd.media_id=m.id)
                         AND NOT EXISTS(SELECT 1 FROM classifications cl WHERE cl.media_id=m.id)
                         AND NOT EXISTS(SELECT 1 FROM ocr_text ot WHERE ot.media_id=m.id)
                         AND NOT EXISTS(SELECT 1 FROM media_flags mf WHERE mf.media_id=m.id AND (mf.is_favourite!=0 OR mf.rating!=0 OR mf.is_hidden!=0))) AS is_unassociated
                 FROM media_files m
                 LEFT JOIN media_metadata mm ON mm.media_id=m.id
                 WHERE m.root_id=?",
            )?;
            let mut rows = stmt.query([&root_id])?;
            while let Some(r) = rows.next()? {
                let id: String = r.get(0)?;
                let p: String = r.get(1)?;
                let fname: String = r.get(2)?;
                let sz: i64 = r.get(3)?;
                let mod_at: Option<i64> = r.get(4)?;
                let sha: Option<String> = r.get(5)?;
                let is_unassociated: bool = r.get::<_, i64>(6)? != 0;
                if !seen_paths.contains(&p) {
                    stale_rows.push(StaleRow {
                        id,
                        path: p,
                        filename: fname,
                        size_bytes: sz,
                        modified_at: mod_at,
                        sha256: sha,
                    });
                    continue;
                }
                seen_by_size.entry(sz).or_default().push(SeenCandidate {
                    id,
                    path: p.clone(),
                    filename: fname,
                    modified_at: mod_at,
                    is_unassociated,
                });
                let path_buf = Path::new(&p);
                if let Some(parent) = path_buf.parent() {
                    let entry = folder_counts
                        .entry(parent.to_string_lossy().into_owned())
                        .or_insert((0, 0));
                    entry.0 += 1;
                    entry.1 += sz;
                }
                let mut cur = path_buf.parent();
                while let Some(dir) = cur {
                    if !dir.starts_with(root_path) {
                        break;
                    }
                    folder_paths.insert(dir.to_string_lossy().into_owned());
                    if dir == root_path {
                        break;
                    }
                    cur = dir.parent();
                }
            }
        }
        let mut stale_sha_counts: std::collections::HashMap<String, usize> =
            std::collections::HashMap::new();
        for s in &stale_rows {
            if let Some(ref sha) = s.sha256 {
                *stale_sha_counts.entry(sha.clone()).or_insert(0) += 1;
            }
        }
        let mut stale_ids = Vec::new();
        let mut claimed_candidate_ids: std::collections::HashSet<String> =
            std::collections::HashSet::new();
        for s in stale_rows {
            let mut matched_idx: Option<usize> = None;
            if let Some(cands) = seen_by_size.get(&s.size_bytes) {
                if let Some(ref expected_sha) = s.sha256 {
                    let mut sha_matches: Vec<usize> = Vec::new();
                    for (idx, c) in cands.iter().enumerate() {
                        if !c.is_unassociated
                            || claimed_candidate_ids.contains(&c.id)
                            || c.path == s.path
                        {
                            continue;
                        }
                        if let Ok(actual_sha) =
                            photoagent_filesystem::sha256_file(Path::new(&c.path))
                        {
                            if &actual_sha == expected_sha {
                                sha_matches.push(idx);
                            }
                        }
                    }
                    let stale_dups = stale_sha_counts.get(expected_sha).copied().unwrap_or(0);
                    if sha_matches.len() == 1 && stale_dups == 1 {
                        matched_idx = Some(sha_matches[0]);
                    } else if sha_matches.len() > 1 || (stale_dups > 1 && !sha_matches.is_empty()) {
                        let fn_matches: Vec<usize> = sha_matches
                            .into_iter()
                            .filter(|&idx| cands[idx].filename == s.filename)
                            .collect();
                        if fn_matches.len() == 1 {
                            matched_idx = Some(fn_matches[0]);
                        }
                    }
                } else {
                    let same_size_mtime_count = cands
                        .iter()
                        .filter(|c| c.modified_at == s.modified_at)
                        .count();
                    if same_size_mtime_count == 1 {
                        if let Some((idx, _)) = cands.iter().enumerate().find(|(_, c)| {
                            c.is_unassociated
                                && !claimed_candidate_ids.contains(&c.id)
                                && c.path != s.path
                                && c.modified_at == s.modified_at
                                && c.filename == s.filename
                        }) {
                            matched_idx = Some(idx);
                        }
                    }
                }
            }
            if let Some(idx) = matched_idx {
                let cand = &seen_by_size.get(&s.size_bytes).unwrap()[idx];
                claimed_candidate_ids.insert(cand.id.clone());
                tx.execute("DELETE FROM thumbnails WHERE media_id=?", [&cand.id])?;
                tx.execute("DELETE FROM media_metadata WHERE media_id=?", [&cand.id])?;
                tx.execute("DELETE FROM media_files WHERE id=?", [&cand.id])?;
                tx.execute(
                    "UPDATE media_files SET path=?, filename=? WHERE id=?",
                    params![cand.path, cand.filename, s.id],
                )?;
            } else {
                stale_ids.push(s.id);
            }
        }
        tx.execute(
            "UPDATE folders SET file_count=0, total_bytes=0 WHERE root_id=?",
            [&root_id],
        )?;
        {
            let mut folder_stmt = tx.prepare(
                "INSERT INTO folders(root_id,path,file_count,total_bytes)VALUES(?,?,?,?)
                 ON CONFLICT(root_id,path) DO UPDATE SET file_count=excluded.file_count,total_bytes=excluded.total_bytes",
            )?;
            for folder in folder_paths {
                let (cnt, bytes) = folder_counts.get(&folder).copied().unwrap_or((0, 0));
                folder_stmt.execute(params![root_id, folder, cnt, bytes])?;
            }
        }
        if !stale_ids.is_empty() {
            let mut del_thumb = tx.prepare("DELETE FROM thumbnails WHERE media_id=?")?;
            let mut del_meta = tx.prepare("DELETE FROM media_metadata WHERE media_id=?")?;
            let mut del_album = tx.prepare("DELETE FROM album_items WHERE media_id=?")?;
            let mut del_tag = tx.prepare("DELETE FROM media_tags WHERE media_id=?")?;
            let mut del_face_emb = tx.prepare(
                "DELETE FROM face_embeddings WHERE face_id IN (SELECT id FROM face_detections WHERE media_id=?)",
            )?;
            let mut del_face = tx.prepare("DELETE FROM face_detections WHERE media_id=?")?;
            let mut del_cls = tx.prepare("DELETE FROM classifications WHERE media_id=?")?;
            let mut del_dup = tx.prepare("DELETE FROM duplicate_group_items WHERE media_id=?")?;
            let mut del_ocr = tx.prepare("DELETE FROM ocr_text WHERE media_id=?")?;
            let mut del_face_scan = tx.prepare("DELETE FROM media_face_scans WHERE media_id=?")?;
            let mut del_org = tx.prepare("DELETE FROM organise_plans WHERE media_id=?")?;
            let mut del_bak = tx.prepare("DELETE FROM backup_items WHERE media_id=?")?;
            let mut del_manifest = tx.prepare("DELETE FROM backup_manifest WHERE media_id=?")?;
            let mut del_flags = tx.prepare("DELETE FROM media_flags WHERE media_id=?")?;
            let mut del_edit_rev =
                tx.prepare("DELETE FROM media_edit_revisions WHERE media_id=?")?;
            let mut del_edit = tx.prepare("DELETE FROM media_edits WHERE media_id=?")?;
            let mut del_file = tx.prepare("DELETE FROM media_files WHERE id=?")?;
            for stale_id in stale_ids {
                del_thumb.execute([&stale_id])?;
                del_meta.execute([&stale_id])?;
                del_album.execute([&stale_id])?;
                del_tag.execute([&stale_id])?;
                del_face_emb.execute([&stale_id])?;
                del_face.execute([&stale_id])?;
                del_cls.execute([&stale_id])?;
                del_dup.execute([&stale_id])?;
                del_ocr.execute([&stale_id])?;
                del_face_scan.execute([&stale_id])?;
                del_org.execute([&stale_id])?;
                del_bak.execute([&stale_id])?;
                del_manifest.execute([&stale_id])?;
                del_flags.execute([&stale_id])?;
                del_edit_rev.execute([&stale_id])?;
                del_edit.execute([&stale_id])?;
                del_file.execute([&stale_id])?;
            }
            tx.execute(
                "DELETE FROM person_prototypes WHERE person_id NOT IN (SELECT DISTINCT person_id FROM face_detections WHERE person_id IS NOT NULL)",
                [],
            )?;
            tx.execute(
                "DELETE FROM merge_suggestions WHERE person_a NOT IN (SELECT DISTINCT person_id FROM face_detections WHERE person_id IS NOT NULL) OR person_b NOT IN (SELECT DISTINCT person_id FROM face_detections WHERE person_id IS NOT NULL)",
                [],
            )?;
            tx.execute(
                "DELETE FROM people WHERE id NOT IN (SELECT DISTINCT person_id FROM face_detections WHERE person_id IS NOT NULL)",
                [],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn remove_root(&mut self, root_id: &str) -> Result<(), Error> {
        let tx = self.conn.transaction()?;
        tx.execute(
            "DELETE FROM thumbnails WHERE media_id IN (SELECT id FROM media_files WHERE root_id=?)",
            [root_id],
        )?;
        tx.execute(
            "DELETE FROM media_metadata WHERE media_id IN (SELECT id FROM media_files WHERE root_id=?)",
            [root_id],
        )?;
        tx.execute(
            "DELETE FROM album_items WHERE media_id IN (SELECT id FROM media_files WHERE root_id=?)",
            [root_id],
        )?;
        tx.execute(
            "DELETE FROM media_tags WHERE media_id IN (SELECT id FROM media_files WHERE root_id=?)",
            [root_id],
        )?;
        tx.execute(
            "DELETE FROM organise_plans WHERE media_id IN (SELECT id FROM media_files WHERE root_id=?) OR root_id=?",
            params![root_id, root_id],
        )?;
        tx.execute(
            "DELETE FROM media_face_scans WHERE media_id IN (SELECT id FROM media_files WHERE root_id=?)",
            [root_id],
        )?;
        tx.execute(
            "DELETE FROM face_embeddings WHERE face_id IN (SELECT id FROM face_detections WHERE media_id IN (SELECT id FROM media_files WHERE root_id=?))",
            [root_id],
        )?;
        tx.execute(
            "DELETE FROM face_detections WHERE media_id IN (SELECT id FROM media_files WHERE root_id=?)",
            [root_id],
        )?;
        tx.execute(
            "DELETE FROM person_prototypes WHERE person_id NOT IN (SELECT DISTINCT person_id FROM face_detections WHERE person_id IS NOT NULL)",
            [],
        )?;
        tx.execute(
            "DELETE FROM merge_suggestions WHERE person_a NOT IN (SELECT DISTINCT person_id FROM face_detections WHERE person_id IS NOT NULL) OR person_b NOT IN (SELECT DISTINCT person_id FROM face_detections WHERE person_id IS NOT NULL)",
            [],
        )?;
        tx.execute(
            "DELETE FROM people WHERE id NOT IN (SELECT DISTINCT person_id FROM face_detections WHERE person_id IS NOT NULL)",
            [],
        )?;
        tx.execute(
            "DELETE FROM classifications WHERE media_id IN (SELECT id FROM media_files WHERE root_id=?)",
            [root_id],
        )?;
        tx.execute(
            "DELETE FROM duplicate_group_items WHERE media_id IN (SELECT id FROM media_files WHERE root_id=?)",
            [root_id],
        )?;
        tx.execute(
            "DELETE FROM ocr_text WHERE media_id IN (SELECT id FROM media_files WHERE root_id=?)",
            [root_id],
        )?;
        tx.execute(
            "DELETE FROM backup_items WHERE media_id IN (SELECT id FROM media_files WHERE root_id=?)",
            [root_id],
        )?;
        tx.execute(
            "DELETE FROM backup_manifest WHERE media_id IN (SELECT id FROM media_files WHERE root_id=?)",
            [root_id],
        )?;
        tx.execute(
            "DELETE FROM media_flags WHERE media_id IN (SELECT id FROM media_files WHERE root_id=?)",
            [root_id],
        )?;
        tx.execute("DELETE FROM media_files WHERE root_id=?", [root_id])?;
        tx.execute("DELETE FROM folders WHERE root_id=?", [root_id])?;
        tx.execute("DELETE FROM scan_sessions WHERE root_id=?", [root_id])?;
        tx.execute("DELETE FROM roots WHERE id=?", [root_id])?;
        tx.commit()?;
        Ok(())
    }

    pub fn start_scan_session(&self, root_id: &str) -> Result<String, Error> {
        let id = Uuid::new_v4().to_string();
        let now = ts(Some(SystemTime::now())).unwrap_or(0);
        self.conn.execute(
            "INSERT INTO scan_sessions(id,root_id,started_at,status)VALUES(?,?,?,'running')",
            params![id, root_id, now],
        )?;
        Ok(id)
    }

    pub fn finish_scan_session(&self, session_id: &str, status: &str) -> Result<(), Error> {
        let now = ts(Some(SystemTime::now())).unwrap_or(0);
        self.conn.execute(
            "UPDATE scan_sessions SET finished_at=?,status=? WHERE id=?",
            params![now, status, session_id],
        )?;
        Ok(())
    }

    pub fn record_thumbnail(
        &self,
        id: &str,
        key: &str,
        path: &Path,
        w: i64,
        h: i64,
    ) -> Result<(), Error> {
        self.conn.execute(
            "INSERT INTO thumbnails(media_id,cache_key,path,width,height,created_at)VALUES(?,?,?,?,?,?)
             ON CONFLICT(media_id) DO UPDATE SET cache_key=excluded.cache_key,path=excluded.path,width=excluded.width,height=excluded.height,created_at=excluded.created_at",
            params![
                id,
                key,
                path.to_string_lossy(),
                w,
                h,
                ts(Some(SystemTime::now())).unwrap_or(0)
            ],
        )?;
        Ok(())
    }

    pub fn record_thumbnails_batch(&mut self, items: &[ThumbnailRecord]) -> Result<(), Error> {
        if items.is_empty() {
            return Ok(());
        }
        let now = ts(Some(SystemTime::now())).unwrap_or(0);
        let tx = self.conn.transaction()?;
        {
            let mut stmt = tx.prepare(
                "INSERT INTO thumbnails(media_id,cache_key,path,width,height,created_at)VALUES(?,?,?,?,?,?)
                 ON CONFLICT(media_id) DO UPDATE SET cache_key=excluded.cache_key,path=excluded.path,width=excluded.width,height=excluded.height,created_at=excluded.created_at",
            )?;
            let mut meta_stmt = tx.prepare(
                "UPDATE media_metadata SET width=?,height=? WHERE media_id=? AND (width IS NULL OR height IS NULL)",
            )?;
            let mut phash_stmt = tx.prepare(
                "INSERT INTO media_metadata(media_id,perceptual_hash)VALUES(?,?)
                 ON CONFLICT(media_id) DO UPDATE SET perceptual_hash=COALESCE(media_metadata.perceptual_hash,excluded.perceptual_hash)",
            )?;
            for item in items {
                stmt.execute(params![
                    item.media_id,
                    item.cache_key,
                    item.path.to_string_lossy(),
                    item.width,
                    item.height,
                    now
                ])?;
                if let (Some(sw), Some(sh)) = (item.source_width, item.source_height) {
                    meta_stmt.execute(params![sw, sh, item.media_id])?;
                }
                if let Some(ref ph) = item.perceptual_hash {
                    phash_stmt.execute(params![item.media_id, ph])?;
                }
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn remove_thumbnails_by_paths(
        &mut self,
        paths: &[std::path::PathBuf],
    ) -> Result<usize, Error> {
        if paths.is_empty() {
            return Ok(0);
        }
        let tx = self.conn.transaction()?;
        let mut removed = 0usize;
        {
            let mut stmt = tx.prepare("DELETE FROM thumbnails WHERE path=?")?;
            for p in paths {
                removed += stmt.execute([p.to_string_lossy().as_ref()])?;
            }
        }
        tx.commit()?;
        Ok(removed)
    }

    pub fn mark_thumbnail_failed_batch(&mut self, ids: &[String]) -> Result<(), Error> {
        if ids.is_empty() {
            return Ok(());
        }
        let tx = self.conn.transaction()?;
        {
            let mut stmt =
                tx.prepare("UPDATE media_files SET indexing_status='thumb_failed' WHERE id=?")?;
            for id in ids {
                stmt.execute([id])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn roots(&self) -> Result<Vec<RootView>, Error> {
        let mut s = self.conn.prepare(
            "SELECT r.id,r.path,COUNT(m.id),COALESCE(SUM(m.size_bytes),0),COALESCE(r.watch_enabled,1)
             FROM roots r LEFT JOIN media_files m ON m.root_id=r.id
             GROUP BY r.id ORDER BY r.path",
        )?;
        let rows = s
            .query_map([], |r| {
                Ok(RootView {
                    id: r.get(0)?,
                    path: r.get(1)?,
                    file_count: r.get(2)?,
                    total_bytes: r.get(3)?,
                    watch_enabled: r.get::<_, i64>(4)? != 0,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn set_root_watch_enabled(&mut self, root_id: &str, enabled: bool) -> Result<(), Error> {
        self.conn.execute(
            "UPDATE roots SET watch_enabled=? WHERE id=?",
            params![i64::from(enabled), root_id],
        )?;
        Ok(())
    }

    pub fn set_media_sha256(&mut self, media_id: &str, sha256: &str) -> Result<(), Error> {
        self.conn.execute(
            "INSERT INTO media_metadata(media_id,sha256)VALUES(?,?) ON CONFLICT(media_id) DO UPDATE SET sha256=excluded.sha256",
            params![media_id, sha256],
        )?;
        Ok(())
    }

    pub fn integrity_check(&self) -> Result<String, Error> {
        self.conn
            .query_row("PRAGMA integrity_check;", [], |r| r.get(0))
            .map_err(Error::from)
    }

    pub fn known_sha256_set(&self) -> Result<std::collections::HashSet<String>, Error> {
        let mut set = std::collections::HashSet::new();
        for sql in [
            "SELECT DISTINCT sha256 FROM media_metadata WHERE sha256 IS NOT NULL",
            "SELECT DISTINCT sha256 FROM import_manifests WHERE sha256 IS NOT NULL",
        ] {
            let mut stmt = self.conn.prepare(sql)?;
            let mut rows = stmt.query([])?;
            while let Some(r) = rows.next()? {
                set.insert(r.get::<_, String>(0)?);
            }
        }
        Ok(set)
    }

    pub fn record_import_manifest(
        &mut self,
        batch_id: &str,
        source_dir: &str,
        dest_dir: &str,
        entries: &[(String, String, String)],
    ) -> Result<(), Error> {
        if entries.is_empty() {
            return Ok(());
        }
        let now = ts(Some(SystemTime::now())).unwrap_or(0);
        let tx = self.conn.transaction()?;
        {
            let mut stmt = tx.prepare(
                "INSERT INTO import_manifests(batch_id,source_dir,dest_dir,sha256,source_path,dest_path,imported_at)
                 VALUES(?,?,?,?,?,?,?)",
            )?;
            for (sha, src, dst) in entries {
                stmt.execute(params![batch_id, source_dir, dest_dir, sha, src, dst, now])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Relocate an indexed root folder to a new path, preserving all media IDs, albums, edits, tags, and flags.
    pub fn upsert_media_embeddings(
        &mut self,
        model: &str,
        items: &[(String, Vec<f32>)],
    ) -> Result<(), Error> {
        if items.is_empty() {
            return Ok(());
        }
        let now = ts(Some(SystemTime::now())).unwrap_or(0);
        let tx = self.conn.transaction()?;
        {
            let mut stmt = tx.prepare(
                "INSERT INTO media_embeddings(media_id,model,dim,embedding,updated_at)
                 VALUES(?,?,?,?,?)
                 ON CONFLICT(media_id) DO UPDATE SET
                   model=excluded.model,dim=excluded.dim,embedding=excluded.embedding,updated_at=excluded.updated_at",
            )?;
            for (mid, vec) in items {
                let bytes: Vec<u8> = vec.iter().flat_map(|f| f.to_le_bytes()).collect();
                stmt.execute(params![mid, model, vec.len() as i64, bytes, now])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn semantic_search(
        &self,
        model: &str,
        query_vec: &[f32],
        limit: usize,
        min_score: f32,
    ) -> Result<Vec<SemanticSearchHit>, Error> {
        if query_vec.is_empty() {
            return Ok(Vec::new());
        }
        let mut stmt = self.conn.prepare(
            "SELECT m.id,m.path,m.filename,m.mime_type,m.size_bytes,mm.width,mm.height,
                    COALESCE(m.modified_at,0),m.sort_at,mm.capture_at,t.path,
                    COALESCE(mf.is_favourite,0),COALESCE(mf.rating,0),COALESCE(mf.is_hidden,0),
                    mm.duration_ms,me.embedding
             FROM media_embeddings me
             JOIN media_files m ON m.id=me.media_id
             LEFT JOIN media_metadata mm ON mm.media_id=m.id
             LEFT JOIN thumbnails t ON t.media_id=m.id
             LEFT JOIN media_flags mf ON mf.media_id=m.id
             WHERE me.model=? AND me.dim=? AND COALESCE(mf.is_hidden,0)=0",
        )?;
        let mut scored: Vec<(f32, MediaView)> = Vec::new();
        let mut rows = stmt.query(params![model, query_vec.len() as i64])?;
        while let Some(r) = rows.next()? {
            let blob: Vec<u8> = r.get(15)?;
            if blob.len() != query_vec.len() * 4 {
                continue;
            }
            let mut dot = 0.0f32;
            for (chunk, &q) in blob.chunks_exact(4).zip(query_vec.iter()) {
                let val = f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
                dot += val * q;
            }
            if dot >= min_score {
                let mv = MediaView {
                    id: r.get(0)?,
                    path: r.get(1)?,
                    filename: r.get(2)?,
                    mime_type: r.get(3)?,
                    size_bytes: r.get(4)?,
                    width: r.get(5)?,
                    height: r.get(6)?,
                    modified_at: r.get::<_, i64>(7)?.to_string(),
                    sort_at: r.get(8)?,
                    capture_at: r.get(9)?,
                    thumbnail_path: r.get(10)?,
                    is_favourite: r.get::<_, i64>(11)? != 0,
                    rating: r.get(12)?,
                    is_hidden: r.get::<_, i64>(13)? != 0,
                    duration_ms: r.get(14)?,
                };
                scored.push((dot, mv));
            }
        }
        scored.sort_by(|a, b| b.0.total_cmp(&a.0));
        scored.truncate(limit);
        Ok(scored
            .into_iter()
            .map(|(score, media)| SemanticSearchHit { media, score })
            .collect())
    }

    pub fn list_smart_albums(&self) -> Result<Vec<SmartAlbumView>, Error> {
        let mut stmt = self.conn.prepare(
            "SELECT id,name,query_json,created_at FROM smart_albums ORDER BY created_at DESC",
        )?;
        let rows = stmt
            .query_map([], |r| {
                Ok(SmartAlbumView {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    query_json: r.get(2)?,
                    created_at: r.get(3)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn create_smart_album(
        &mut self,
        name: &str,
        query: &MediaQuery,
    ) -> Result<SmartAlbumView, Error> {
        let id = Uuid::new_v4().to_string();
        let now = ts(Some(SystemTime::now())).unwrap_or(0);
        let query_json = serde_json::to_string(query).unwrap_or_else(|_| "{}".to_owned());
        self.conn.execute(
            "INSERT INTO smart_albums(id,name,query_json,created_at)VALUES(?,?,?,?)",
            params![id, name, query_json, now],
        )?;
        Ok(SmartAlbumView {
            id,
            name: name.to_owned(),
            query_json,
            created_at: now,
        })
    }

    pub fn delete_smart_album(&mut self, id: &str) -> Result<(), Error> {
        self.conn
            .execute("DELETE FROM smart_albums WHERE id=?", [id])?;
        Ok(())
    }

    pub fn relocate_root(&mut self, root_id: &str, new_root_path: &Path) -> Result<usize, Error> {
        let new_root = new_root_path.to_string_lossy().into_owned();
        let tx = self.conn.transaction()?;
        let old_root: String =
            tx.query_row("SELECT path FROM roots WHERE id=?", [root_id], |r| r.get(0))?;
        if old_root == new_root {
            return Ok(0);
        }
        let conflict: Option<String> = tx
            .query_row(
                "SELECT id FROM roots WHERE path=? AND id!=?",
                params![new_root, root_id],
                |r| r.get(0),
            )
            .optional()?;
        if conflict.is_some() {
            return Err(Error::Sql(rusqlite::Error::SqliteFailure(
                rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_CONSTRAINT_UNIQUE),
                Some("Target root path is already indexed".to_owned()),
            )));
        }
        fn norm(s: &str) -> &str {
            s.trim_start_matches(r"\\?\")
        }
        let old_norm = norm(&old_root);
        let target_base = if old_root.starts_with(r"\\?\") && !new_root.starts_with(r"\\?\") {
            format!(r"\\?\{new_root}")
        } else {
            new_root.clone()
        };
        tx.execute(
            "UPDATE roots SET path=? WHERE id=?",
            params![new_root, root_id],
        )?;
        let folder_rows: Vec<(i64, String)> = {
            let mut s = tx.prepare("SELECT id,path FROM folders WHERE root_id=?")?;
            let out = s
                .query_map([root_id], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<Result<Vec<_>, _>>()?;
            out
        };
        {
            let mut upd = tx.prepare("UPDATE folders SET path=? WHERE id=?")?;
            for (fid, fpath) in folder_rows {
                if let Some(rel) = norm(&fpath).strip_prefix(old_norm) {
                    let prefix = if fpath.starts_with(r"\\?\") {
                        format!(r"\\?\{}", norm(&new_root))
                    } else {
                        norm(&target_base).to_owned()
                    };
                    let updated = format!("{prefix}{rel}");
                    upd.execute(params![updated, fid])?;
                }
            }
        }
        let media_rows: Vec<(String, String)> = {
            let mut s = tx.prepare("SELECT id,path FROM media_files WHERE root_id=?")?;
            let out = s
                .query_map([root_id], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<Result<Vec<_>, _>>()?;
            out
        };
        let mut count = 0usize;
        {
            let mut upd = tx.prepare("UPDATE media_files SET path=? WHERE id=?")?;
            for (mid, mpath) in media_rows {
                if let Some(rel) = norm(&mpath).strip_prefix(old_norm) {
                    let prefix = if mpath.starts_with(r"\\?\") {
                        format!(r"\\?\{}", norm(&new_root))
                    } else {
                        norm(&target_base).to_owned()
                    };
                    let updated = format!("{prefix}{rel}");
                    upd.execute(params![updated, mid])?;
                    count += 1;
                }
            }
        }
        tx.commit()?;
        Ok(count)
    }

    pub fn folders(&self) -> Result<Vec<FolderView>, Error> {
        let mut f_stmt = self
            .conn
            .prepare("SELECT id,root_id,path,file_count,total_bytes FROM folders ORDER BY path")?;
        let folders = f_stmt
            .query_map([], |r| {
                let path: String = r.get(2)?;
                let name = Path::new(&path)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .map(str::to_owned)
                    .unwrap_or_else(|| path.clone());
                Ok(FolderView {
                    id: r.get(0)?,
                    root_id: r.get(1)?,
                    path,
                    name,
                    file_count: r.get(3)?,
                    total_bytes: r.get(4)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(folders)
    }

    pub fn media(&self) -> Result<Vec<MediaView>, Error> {
        self.media_in_folder(None)
    }

    pub fn media_in_folder(&self, folder_path: Option<&str>) -> Result<Vec<MediaView>, Error> {
        self.media_page(folder_path, 100_000, 0)
    }

    pub fn media_page(
        &self,
        folder_path: Option<&str>,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<MediaView>, Error> {
        self.media_query(&MediaQuery {
            folder_path: folder_path.map(str::to_owned),
            limit: Some(limit),
            offset: Some(offset),
            ..Default::default()
        })
    }

    pub fn media_query(&self, q: &MediaQuery) -> Result<Vec<MediaView>, Error> {
        let (joins_sql, mut clauses, mut bind_vals) = build_media_filter_sql(q);

        let mut use_keyset = false;
        if let Some(ref cid) = q.cursor_id {
            match q.sort_by.as_deref() {
                None | Some("date_desc") => {
                    if let Some(cs) = q.cursor_sort_at {
                        use_keyset = true;
                        let i1 = bind_vals.len() + 1;
                        let i2 = bind_vals.len() + 2;
                        clauses.push(format!(
                            "(m.sort_at < ?{i1} OR (m.sort_at = ?{i1} AND m.id < ?{i2}))"
                        ));
                        bind_vals.push(Value::Integer(cs));
                        bind_vals.push(Value::Text(cid.clone()));
                    }
                }
                Some("date_asc") => {
                    if let Some(cs) = q.cursor_sort_at {
                        use_keyset = true;
                        let i1 = bind_vals.len() + 1;
                        let i2 = bind_vals.len() + 2;
                        clauses.push(format!(
                            "(m.sort_at > ?{i1} OR (m.sort_at = ?{i1} AND m.id > ?{i2}))"
                        ));
                        bind_vals.push(Value::Integer(cs));
                        bind_vals.push(Value::Text(cid.clone()));
                    }
                }
                Some("name_asc") => {
                    if let Some(ref cstr) = q.cursor_str {
                        use_keyset = true;
                        let i1 = bind_vals.len() + 1;
                        let i2 = bind_vals.len() + 2;
                        clauses.push(format!(
                            "(m.filename COLLATE NOCASE > ?{i1} OR (m.filename COLLATE NOCASE = ?{i1} AND m.id > ?{i2}))"
                        ));
                        bind_vals.push(Value::Text(cstr.clone()));
                        bind_vals.push(Value::Text(cid.clone()));
                    }
                }
                Some("size_desc") => {
                    if let Some(cs) = q.cursor_sort_at {
                        use_keyset = true;
                        let i1 = bind_vals.len() + 1;
                        let i2 = bind_vals.len() + 2;
                        clauses.push(format!(
                            "(COALESCE(m.size_bytes, 0) < ?{i1} OR (COALESCE(m.size_bytes, 0) = ?{i1} AND m.id < ?{i2}))"
                        ));
                        bind_vals.push(Value::Integer(cs));
                        bind_vals.push(Value::Text(cid.clone()));
                    }
                }
                Some("type_asc") => {
                    if let (Some(ref mime), Some(ref fname)) = (&q.cursor_str, &q.cursor_str2) {
                        use_keyset = true;
                        let i1 = bind_vals.len() + 1;
                        let i2 = bind_vals.len() + 2;
                        let i3 = bind_vals.len() + 3;
                        clauses.push(format!(
                            "(m.mime_type > ?{i1} OR (m.mime_type = ?{i1} AND (m.filename COLLATE NOCASE > ?{i2} OR (m.filename COLLATE NOCASE = ?{i2} AND m.id > ?{i3}))))"
                        ));
                        bind_vals.push(Value::Text(mime.clone()));
                        bind_vals.push(Value::Text(fname.clone()));
                        bind_vals.push(Value::Text(cid.clone()));
                    }
                }
                _ => {}
            }
        }

        let where_sql = if clauses.is_empty() {
            String::new()
        } else {
            format!("WHERE {}", clauses.join(" AND "))
        };

        let order_sql = match q.sort_by.as_deref() {
            Some("date_asc") => "m.sort_at ASC, m.id ASC",
            Some("name_asc") => "m.filename COLLATE NOCASE ASC, m.id ASC",
            Some("size_desc") => "COALESCE(m.size_bytes, 0) DESC, m.id DESC",
            Some("type_asc") => "m.mime_type ASC, m.filename COLLATE NOCASE ASC, m.id ASC",
            _ => "m.sort_at DESC, m.id DESC",
        };

        let limit = q.limit.unwrap_or(5_000);
        let lim_idx = bind_vals.len() + 1;
        bind_vals.push(Value::Integer(limit));
        let limit_clause = if use_keyset || q.offset.unwrap_or(0) == 0 {
            format!("LIMIT ?{lim_idx}")
        } else {
            let off_idx = bind_vals.len() + 1;
            bind_vals.push(Value::Integer(q.offset.unwrap_or(0)));
            format!("LIMIT ?{lim_idx} OFFSET ?{off_idx}")
        };

        let sql = format!(
            "SELECT m.id,m.path,m.filename,m.mime_type,m.size_bytes,mm.width,mm.height,COALESCE(m.modified_at,0),m.sort_at,mm.capture_at,t.path,COALESCE(mf.is_favourite,0),COALESCE(mf.rating,0),COALESCE(mf.is_hidden,0),mm.duration_ms
             FROM media_files m
             {joins_sql}
             {where_sql}
             ORDER BY {order_sql}
             {limit_clause}"
        );

        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt
            .query_map(rusqlite::params_from_iter(bind_vals), |r| {
                Ok(MediaView {
                    id: r.get(0)?,
                    path: r.get(1)?,
                    filename: r.get(2)?,
                    mime_type: r.get(3)?,
                    size_bytes: r.get(4)?,
                    width: r.get(5)?,
                    height: r.get(6)?,
                    modified_at: r.get::<_, i64>(7)?.to_string(),
                    sort_at: r.get(8)?,
                    capture_at: r.get(9)?,
                    thumbnail_path: r.get(10)?,
                    is_favourite: r.get::<_, i64>(11)? != 0,
                    rating: r.get(12)?,
                    is_hidden: r.get::<_, i64>(13)? != 0,
                    duration_ms: r.get(14)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn media_detail(&self, media_id: &str) -> Result<Option<MediaDetail>, Error> {
        let detail = self
            .conn
            .query_row(
                "SELECT m.id,m.path,m.filename,m.mime_type,m.size_bytes,m.created_at,COALESCE(m.modified_at,0),
                        mm.width,mm.height,mm.orientation,mm.camera_make,mm.camera_model,mm.capture_at,mm.gps_lat,mm.gps_lon,
                        mm.lens_model,mm.focal_length_mm,mm.aperture_f,mm.shutter_speed,mm.iso,
                        mm.duration_ms,mm.video_codec,mm.audio_codec,mm.fps,
                        t.path,COALESCE(mf.is_favourite,0),COALESCE(mf.rating,0)
                 FROM media_files m
                 LEFT JOIN media_metadata mm ON mm.media_id=m.id
                 LEFT JOIN thumbnails t ON t.media_id=m.id
                 LEFT JOIN media_flags mf ON mf.media_id=m.id
                 WHERE m.id=?",
                [media_id],
                |r| {
                    Ok(MediaDetail {
                        id: r.get(0)?,
                        path: r.get(1)?,
                        filename: r.get(2)?,
                        mime_type: r.get(3)?,
                        size_bytes: r.get(4)?,
                        created_at: r.get(5)?,
                        modified_at: r.get(6)?,
                        width: r.get(7)?,
                        height: r.get(8)?,
                        orientation: r.get(9)?,
                        camera_make: r.get(10)?,
                        camera_model: r.get(11)?,
                        capture_at: r.get(12)?,
                        gps_lat: r.get(13)?,
                        gps_lon: r.get(14)?,
                        lens_model: r.get(15)?,
                        focal_length_mm: r.get(16)?,
                        aperture_f: r.get(17)?,
                        shutter_speed: r.get(18)?,
                        iso: r.get(19)?,
                        duration_ms: r.get(20)?,
                        video_codec: r.get(21)?,
                        audio_codec: r.get(22)?,
                        fps: r.get(23)?,
                        thumbnail_path: r.get(24)?,
                        is_favourite: r.get::<_, i64>(25)? != 0,
                        rating: r.get(26)?,
                        album_ids: Vec::new(),
                        tags: Vec::new(),
                        people: Vec::new(),
                    })
                },
            )
            .optional()?;
        let Some(mut d) = detail else {
            return Ok(None);
        };
        let mut s = self
            .conn
            .prepare("SELECT album_id FROM album_items WHERE media_id=?")?;
        d.album_ids = s
            .query_map([media_id], |r| r.get(0))?
            .collect::<Result<Vec<String>, _>>()?;
        let mut ts_stmt = self.conn.prepare(
            "SELECT t.name FROM media_tags mt JOIN tags t ON t.id=mt.tag_id WHERE mt.media_id=? ORDER BY t.name",
        )?;
        d.tags = ts_stmt
            .query_map([media_id], |r| r.get(0))?
            .collect::<Result<Vec<String>, _>>()?;
        let mut p_stmt = self.conn.prepare(
            "SELECT DISTINCT COALESCE(p.name, 'Cluster ' || substr(fd.person_id, 1, 6))
             FROM face_detections fd
             LEFT JOIN people p ON p.id=fd.person_id
             WHERE fd.media_id=? AND fd.person_id IS NOT NULL",
        )?;
        d.people = p_stmt
            .query_map([media_id], |r| r.get(0))?
            .collect::<Result<Vec<String>, _>>()?;
        Ok(Some(d))
    }

    #[allow(clippy::too_many_arguments)]
    pub fn update_exif_metadata(
        &self,
        media_id: &str,
        width: Option<i64>,
        height: Option<i64>,
        orientation: Option<i64>,
        camera_make: Option<&str>,
        camera_model: Option<&str>,
        capture_at: Option<i64>,
        gps_lat: Option<f64>,
        gps_lon: Option<f64>,
    ) -> Result<(), Error> {
        self.conn.execute(
            "INSERT INTO media_metadata(media_id,width,height,orientation,camera_make,camera_model,capture_at,gps_lat,gps_lon)
             VALUES(?,?,?,?,?,?,?,?,?)
             ON CONFLICT(media_id) DO UPDATE SET
                width=COALESCE(excluded.width,media_metadata.width),
                height=COALESCE(excluded.height,media_metadata.height),
                orientation=COALESCE(excluded.orientation,media_metadata.orientation),
                camera_make=COALESCE(excluded.camera_make,media_metadata.camera_make),
                camera_model=COALESCE(excluded.camera_model,media_metadata.camera_model),
                capture_at=COALESCE(excluded.capture_at,media_metadata.capture_at),
                gps_lat=COALESCE(excluded.gps_lat,media_metadata.gps_lat),
                gps_lon=COALESCE(excluded.gps_lon,media_metadata.gps_lon)",
            params![
                media_id,
                width,
                height,
                orientation,
                camera_make,
                camera_model,
                capture_at,
                gps_lat,
                gps_lon
            ],
        )?;
        if let Some(cap) = capture_at {
            self.conn.execute(
                "UPDATE media_files SET sort_at=? WHERE id=?",
                params![cap, media_id],
            )?;
        }
        Ok(())
    }

    pub fn update_extended_exif(
        &self,
        media_id: &str,
        lens_model: Option<&str>,
        focal_length_mm: Option<f64>,
        aperture_f: Option<f64>,
        shutter_speed: Option<&str>,
        iso: Option<i64>,
    ) -> Result<(), Error> {
        self.conn.execute(
            "INSERT INTO media_metadata(media_id,lens_model,focal_length_mm,aperture_f,shutter_speed,iso)
             VALUES(?,?,?,?,?,?)
             ON CONFLICT(media_id) DO UPDATE SET
                lens_model=COALESCE(excluded.lens_model,media_metadata.lens_model),
                focal_length_mm=COALESCE(excluded.focal_length_mm,media_metadata.focal_length_mm),
                aperture_f=COALESCE(excluded.aperture_f,media_metadata.aperture_f),
                shutter_speed=COALESCE(excluded.shutter_speed,media_metadata.shutter_speed),
                iso=COALESCE(excluded.iso,media_metadata.iso)",
            params![media_id, lens_model, focal_length_mm, aperture_f, shutter_speed, iso],
        )?;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn update_video_metadata(
        &self,
        media_id: &str,
        duration_ms: Option<i64>,
        width: Option<i64>,
        height: Option<i64>,
        video_codec: Option<&str>,
        audio_codec: Option<&str>,
        fps: Option<f64>,
        capture_at: Option<i64>,
        gps_lat: Option<f64>,
        gps_lon: Option<f64>,
    ) -> Result<(), Error> {
        self.conn.execute(
            "INSERT INTO media_metadata(media_id,duration_ms,width,height,video_codec,audio_codec,fps,capture_at,gps_lat,gps_lon)
             VALUES(?,?,?,?,?,?,?,?,?,?)
             ON CONFLICT(media_id) DO UPDATE SET
                duration_ms=COALESCE(excluded.duration_ms,media_metadata.duration_ms),
                width=COALESCE(excluded.width,media_metadata.width),
                height=COALESCE(excluded.height,media_metadata.height),
                video_codec=COALESCE(excluded.video_codec,media_metadata.video_codec),
                audio_codec=COALESCE(excluded.audio_codec,media_metadata.audio_codec),
                fps=COALESCE(excluded.fps,media_metadata.fps),
                capture_at=COALESCE(excluded.capture_at,media_metadata.capture_at),
                gps_lat=COALESCE(excluded.gps_lat,media_metadata.gps_lat),
                gps_lon=COALESCE(excluded.gps_lon,media_metadata.gps_lon)",
            params![
                media_id,
                duration_ms,
                width,
                height,
                video_codec,
                audio_codec,
                fps,
                capture_at,
                gps_lat,
                gps_lon
            ],
        )?;
        if let Some(cap) = capture_at {
            self.conn.execute(
                "UPDATE media_files SET sort_at=? WHERE id=?",
                params![cap, media_id],
            )?;
        }
        Ok(())
    }

    pub fn list_geotagged_media(&self, limit: i64) -> Result<Vec<GeotaggedPoint>, Error> {
        let mut stmt = self.conn.prepare(
            "SELECT m.id,m.filename,mm.gps_lat,mm.gps_lon,t.path
             FROM media_metadata mm
             JOIN media_files m ON m.id=mm.media_id
             LEFT JOIN thumbnails t ON t.media_id=m.id
             WHERE mm.gps_lat IS NOT NULL AND mm.gps_lon IS NOT NULL
             ORDER BY m.sort_at DESC
             LIMIT ?",
        )?;
        let rows = stmt
            .query_map([limit], |r| {
                Ok(GeotaggedPoint {
                    id: r.get(0)?,
                    filename: r.get(1)?,
                    gps_lat: r.get(2)?,
                    gps_lon: r.get(3)?,
                    thumbnail_path: r.get(4)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn set_favourite(&self, media_id: &str, is_favourite: bool) -> Result<(), Error> {
        let fav = if is_favourite { 1 } else { 0 };
        self.conn.execute(
            "INSERT INTO media_flags(media_id,is_favourite,rating)VALUES(?,?,0)
             ON CONFLICT(media_id) DO UPDATE SET is_favourite=excluded.is_favourite",
            params![media_id, fav],
        )?;
        Ok(())
    }

    pub fn set_rating(&self, media_id: &str, rating: i64) -> Result<(), Error> {
        let clamped = rating.clamp(0, 5);
        self.conn.execute(
            "INSERT INTO media_flags(media_id,is_favourite,rating)VALUES(?,0,?)
             ON CONFLICT(media_id) DO UPDATE SET rating=excluded.rating",
            params![media_id, clamped],
        )?;
        Ok(())
    }

    pub fn favourites_count(&self) -> Result<i64, Error> {
        Ok(self.conn.query_row(
            "SELECT COUNT(*) FROM media_flags WHERE is_favourite=1 AND is_hidden=0",
            [],
            |r| r.get(0),
        )?)
    }

    pub fn hidden_count(&self) -> Result<i64, Error> {
        Ok(self.conn.query_row(
            "SELECT COUNT(*) FROM media_flags WHERE is_hidden=1",
            [],
            |r| r.get(0),
        )?)
    }

    pub fn get_media_edit(&self, media_id: &str) -> Result<Option<MediaEditRecord>, Error> {
        Ok(self
            .conn
            .query_row(
                "SELECT media_id,schema_version,source_fingerprint,edit_json,current_revision_id,created_at,updated_at
                 FROM media_edits WHERE media_id=?",
                [media_id],
                |r| {
                    Ok(MediaEditRecord {
                        media_id: r.get(0)?,
                        schema_version: r.get::<_, i64>(1)? as u32,
                        source_fingerprint: r.get(2)?,
                        edit_json: r.get(3)?,
                        current_revision_id: r.get(4)?,
                        created_at: r.get(5)?,
                        updated_at: r.get(6)?,
                    })
                },
            )
            .optional()?)
    }

    pub fn upsert_media_edit(
        &self,
        media_id: &str,
        schema_version: u32,
        source_fingerprint: &str,
        edit_json: &str,
    ) -> Result<MediaEditRecord, Error> {
        let now = ts(Some(SystemTime::now())).unwrap_or(0);
        let parent_rev: Option<String> = self
            .conn
            .query_row(
                "SELECT current_revision_id FROM media_edits WHERE media_id=?",
                [media_id],
                |r| r.get(0),
            )
            .optional()?
            .flatten();
        let rev_id = Uuid::new_v4().to_string();
        self.conn.execute(
            "INSERT INTO media_edit_revisions(revision_id,media_id,parent_revision_id,schema_version,source_fingerprint,edit_json,label,created_at)
             VALUES(?,?,?,?,?,?,'Edit',?)",
            params![
                rev_id,
                media_id,
                parent_rev,
                i64::from(schema_version),
                source_fingerprint,
                edit_json,
                now
            ],
        )?;
        self.conn.execute(
            "INSERT INTO media_edits(media_id,schema_version,source_fingerprint,edit_json,current_revision_id,created_at,updated_at)
             VALUES(?,?,?,?,?,?,?)
             ON CONFLICT(media_id) DO UPDATE SET
                schema_version=excluded.schema_version,
                source_fingerprint=excluded.source_fingerprint,
                edit_json=excluded.edit_json,
                current_revision_id=excluded.current_revision_id,
                updated_at=excluded.updated_at",
            params![media_id, i64::from(schema_version), source_fingerprint, edit_json, rev_id, now, now],
        )?;
        Ok(self.get_media_edit(media_id)?.unwrap())
    }

    pub fn list_edit_revisions(&self, media_id: &str) -> Result<Vec<EditRevisionRecord>, Error> {
        let mut stmt = self.conn.prepare(
            "SELECT revision_id,media_id,parent_revision_id,schema_version,source_fingerprint,edit_json,label,created_at
             FROM media_edit_revisions
             WHERE media_id=?
             ORDER BY rowid DESC
             LIMIT 50",
        )?;
        let rows = stmt
            .query_map([media_id], |r| {
                Ok(EditRevisionRecord {
                    revision_id: r.get(0)?,
                    media_id: r.get(1)?,
                    parent_revision_id: r.get(2)?,
                    schema_version: r.get::<_, i64>(3)? as u32,
                    source_fingerprint: r.get(4)?,
                    edit_json: r.get(5)?,
                    label: r.get(6)?,
                    created_at: r.get(7)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn restore_edit_revision(
        &self,
        media_id: &str,
        revision_id: &str,
    ) -> Result<Option<MediaEditRecord>, Error> {
        let rev: Option<(u32, String, String)> = self
            .conn
            .query_row(
                "SELECT schema_version,source_fingerprint,edit_json FROM media_edit_revisions WHERE revision_id=? AND media_id=?",
                params![revision_id, media_id],
                |r| Ok((r.get::<_, i64>(0)? as u32, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        let Some((sv, fp, ej)) = rev else {
            return Ok(None);
        };
        let now = ts(Some(SystemTime::now())).unwrap_or(0);
        self.conn.execute(
            "INSERT INTO media_edits(media_id,schema_version,source_fingerprint,edit_json,current_revision_id,created_at,updated_at)
             VALUES(?,?,?,?,?,?,?)
             ON CONFLICT(media_id) DO UPDATE SET
                schema_version=excluded.schema_version,
                source_fingerprint=excluded.source_fingerprint,
                edit_json=excluded.edit_json,
                current_revision_id=excluded.current_revision_id,
                updated_at=excluded.updated_at",
            params![media_id, i64::from(sv), fp, ej, revision_id, now, now],
        )?;
        self.get_media_edit(media_id)
    }

    pub fn undo_media_edit(&self, media_id: &str) -> Result<Option<MediaEditRecord>, Error> {
        let Some(cur) = self.get_media_edit(media_id)? else {
            return Ok(None);
        };
        let Some(cur_rev_id) = cur.current_revision_id else {
            self.delete_media_edit(media_id)?;
            return Ok(None);
        };
        let parent_id: Option<String> = self
            .conn
            .query_row(
                "SELECT parent_revision_id FROM media_edit_revisions WHERE revision_id=?",
                [cur_rev_id],
                |r| r.get(0),
            )
            .optional()?
            .flatten();
        if let Some(pid) = parent_id {
            self.restore_edit_revision(media_id, &pid)
        } else {
            self.delete_media_edit(media_id)?;
            Ok(None)
        }
    }

    pub fn delete_media_edit(&self, media_id: &str) -> Result<(), Error> {
        self.conn
            .execute("DELETE FROM media_edits WHERE media_id=?", [media_id])?;
        Ok(())
    }

    pub fn batch_apply_media_edit(
        &mut self,
        selection: &SelectionDescriptor,
        schema_version: u32,
        edit_json: &str,
    ) -> Result<usize, Error> {
        let now = ts(Some(SystemTime::now())).unwrap_or(0);
        match selection {
            SelectionDescriptor::Explicit { ids } => {
                if ids.is_empty() {
                    return Ok(0);
                }
                let tx = self.conn.transaction()?;
                let mut changed = 0usize;
                {
                    let mut stmt = tx.prepare(
                        "INSERT INTO media_edits(media_id,schema_version,source_fingerprint,edit_json,created_at,updated_at)
                         SELECT m.id, ?2, COALESCE(CAST(m.modified_at AS TEXT), ''), ?3, ?4, ?4
                         FROM media_files m
                         WHERE m.id=?1 AND m.mime_type LIKE 'image/%'
                         ON CONFLICT(media_id) DO UPDATE SET
                            schema_version=excluded.schema_version,
                            edit_json=excluded.edit_json,
                            updated_at=excluded.updated_at",
                    )?;
                    for id in ids {
                        changed +=
                            stmt.execute(params![id, i64::from(schema_version), edit_json, now])?;
                    }
                }
                tx.commit()?;
                Ok(changed)
            }
            SelectionDescriptor::AllMatching {
                query,
                excluded_ids,
            } => {
                let (joins_sql, mut clauses, mut bind_vals) = build_media_filter_sql(query);
                clauses.push("m.mime_type LIKE 'image/%'".to_owned());
                let tx = self.conn.transaction()?;
                if !excluded_ids.is_empty() {
                    tx.execute_batch(
                        "CREATE TEMP TABLE IF NOT EXISTS _sel_excluded(id TEXT PRIMARY KEY);
                         DELETE FROM _sel_excluded;",
                    )?;
                    let mut ex = tx.prepare("INSERT OR IGNORE INTO _sel_excluded(id) VALUES(?)")?;
                    for id in excluded_ids {
                        ex.execute([id])?;
                    }
                    clauses.push("m.id NOT IN (SELECT id FROM _sel_excluded)".to_owned());
                }
                let where_sql = format!("WHERE {}", clauses.join(" AND "));
                let sv_idx = bind_vals.len() + 1;
                let ej_idx = bind_vals.len() + 2;
                let now_idx = bind_vals.len() + 3;
                bind_vals.push(Value::Integer(i64::from(schema_version)));
                bind_vals.push(Value::Text(edit_json.to_owned()));
                bind_vals.push(Value::Integer(now));
                let sql = format!(
                    "INSERT INTO media_edits(media_id,schema_version,source_fingerprint,edit_json,created_at,updated_at)
                     SELECT m.id, ?{sv_idx}, COALESCE(CAST(m.modified_at AS TEXT), ''), ?{ej_idx}, ?{now_idx}, ?{now_idx}
                     FROM media_files m
                     {joins_sql}
                     {where_sql}
                     ON CONFLICT(media_id) DO UPDATE SET
                        schema_version=excluded.schema_version,
                        edit_json=excluded.edit_json,
                        updated_at=excluded.updated_at"
                );
                let changed = tx.execute(&sql, rusqlite::params_from_iter(bind_vals))?;
                if !excluded_ids.is_empty() {
                    let _ = tx.execute("DELETE FROM _sel_excluded", []);
                }
                tx.commit()?;
                Ok(changed)
            }
        }
    }

    pub fn set_hidden_selection(
        &mut self,
        selection: &SelectionDescriptor,
        is_hidden: bool,
    ) -> Result<usize, Error> {
        let h_val = if is_hidden { 1i64 } else { 0i64 };
        match selection {
            SelectionDescriptor::Explicit { ids } => {
                if ids.is_empty() {
                    return Ok(0);
                }
                let tx = self.conn.transaction()?;
                let mut changed = 0usize;
                {
                    let mut stmt = tx.prepare(
                        "INSERT INTO media_flags(media_id,is_favourite,rating,is_hidden)VALUES(?,0,0,?)
                         ON CONFLICT(media_id) DO UPDATE SET is_hidden=excluded.is_hidden",
                    )?;
                    for id in ids {
                        changed += stmt.execute(params![id, h_val])?;
                    }
                }
                tx.commit()?;
                Ok(changed)
            }
            SelectionDescriptor::AllMatching {
                query,
                excluded_ids,
            } => {
                let (joins_sql, mut clauses, mut bind_vals) = build_media_filter_sql(query);
                let tx = self.conn.transaction()?;
                if !excluded_ids.is_empty() {
                    tx.execute_batch(
                        "CREATE TEMP TABLE IF NOT EXISTS _sel_excluded(id TEXT PRIMARY KEY);
                         DELETE FROM _sel_excluded;",
                    )?;
                    let mut ex = tx.prepare("INSERT OR IGNORE INTO _sel_excluded(id) VALUES(?)")?;
                    for id in excluded_ids {
                        ex.execute([id])?;
                    }
                    clauses.push("m.id NOT IN (SELECT id FROM _sel_excluded)".to_owned());
                }
                let where_sql = if clauses.is_empty() {
                    String::new()
                } else {
                    format!("WHERE {}", clauses.join(" AND "))
                };
                let h_idx = bind_vals.len() + 1;
                bind_vals.push(Value::Integer(h_val));
                let sql = format!(
                    "INSERT INTO media_flags(media_id,is_favourite,rating,is_hidden)
                     SELECT m.id, 0, 0, ?{h_idx}
                     FROM media_files m
                     {joins_sql}
                     {where_sql}
                     ON CONFLICT(media_id) DO UPDATE SET is_hidden=excluded.is_hidden"
                );
                let changed = tx.execute(&sql, rusqlite::params_from_iter(bind_vals))?;
                if !excluded_ids.is_empty() {
                    let _ = tx.execute("DELETE FROM _sel_excluded", []);
                }
                tx.commit()?;
                Ok(changed)
            }
        }
    }

    pub fn list_albums(&self) -> Result<Vec<AlbumView>, Error> {
        let mut s = self.conn.prepare(
            "SELECT a.id,a.name,a.kind,COUNT(ai.media_id)
             FROM albums a LEFT JOIN album_items ai ON ai.album_id=a.id
             GROUP BY a.id ORDER BY a.name COLLATE NOCASE ASC",
        )?;
        let rows = s
            .query_map([], |r| {
                Ok(AlbumView {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    kind: r.get(2)?,
                    item_count: r.get(3)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn create_album(&self, name: &str) -> Result<AlbumView, Error> {
        let id = Uuid::new_v4().to_string();
        let trimmed = name.trim();
        self.conn.execute(
            "INSERT INTO albums(id,name,kind)VALUES(?,?,'manual')",
            params![id, trimmed],
        )?;
        Ok(AlbumView {
            id,
            name: trimmed.to_owned(),
            kind: "manual".to_owned(),
            item_count: 0,
        })
    }

    pub fn rename_album(&self, album_id: &str, name: &str) -> Result<(), Error> {
        self.conn.execute(
            "UPDATE albums SET name=? WHERE id=?",
            params![name.trim(), album_id],
        )?;
        Ok(())
    }

    pub fn delete_album(&mut self, album_id: &str) -> Result<(), Error> {
        let tx = self.conn.transaction()?;
        tx.execute("DELETE FROM album_items WHERE album_id=?", [album_id])?;
        tx.execute("DELETE FROM albums WHERE id=?", [album_id])?;
        tx.commit()?;
        Ok(())
    }

    pub fn add_to_album(&mut self, album_id: &str, media_ids: &[String]) -> Result<(), Error> {
        if media_ids.is_empty() {
            return Ok(());
        }
        let tx = self.conn.transaction()?;
        {
            let mut stmt = tx.prepare(
                "INSERT OR IGNORE INTO album_items(album_id,media_id,position)VALUES(?,?,0)",
            )?;
            for mid in media_ids {
                stmt.execute(params![album_id, mid])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn remove_from_album(&mut self, album_id: &str, media_ids: &[String]) -> Result<(), Error> {
        if media_ids.is_empty() {
            return Ok(());
        }
        let tx = self.conn.transaction()?;
        {
            let mut stmt = tx.prepare("DELETE FROM album_items WHERE album_id=? AND media_id=?")?;
            for mid in media_ids {
                stmt.execute(params![album_id, mid])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn add_selection_to_album(
        &mut self,
        album_id: &str,
        sel: &SelectionDescriptor,
    ) -> Result<usize, Error> {
        match sel {
            SelectionDescriptor::Explicit { ids } => {
                self.add_to_album(album_id, ids)?;
                Ok(ids.len())
            }
            SelectionDescriptor::AllMatching {
                query,
                excluded_ids,
            } => {
                let (joins_sql, mut clauses, mut bind_vals) = build_media_filter_sql(query);
                let tx = self.conn.transaction()?;
                if !excluded_ids.is_empty() {
                    tx.execute(
                        "CREATE TEMP TABLE IF NOT EXISTS _sel_excluded(id TEXT PRIMARY KEY)",
                        [],
                    )?;
                    tx.execute("DELETE FROM _sel_excluded", [])?;
                    let mut ex_stmt =
                        tx.prepare("INSERT OR IGNORE INTO _sel_excluded(id)VALUES(?)")?;
                    for eid in excluded_ids {
                        ex_stmt.execute([eid])?;
                    }
                    clauses.push("m.id NOT IN (SELECT id FROM _sel_excluded)".to_owned());
                }
                let where_sql = if clauses.is_empty() {
                    String::new()
                } else {
                    format!("WHERE {}", clauses.join(" AND "))
                };
                let alb_idx = bind_vals.len() + 1;
                bind_vals.push(Value::Text(album_id.to_owned()));
                let sql = format!(
                    "INSERT OR IGNORE INTO album_items(album_id,media_id,position)
                     SELECT ?{alb_idx}, m.id, 0 FROM media_files m {joins_sql} {where_sql}"
                );
                let changed = tx.execute(&sql, rusqlite::params_from_iter(bind_vals))?;
                if !excluded_ids.is_empty() {
                    let _ = tx.execute("DELETE FROM _sel_excluded", []);
                }
                tx.commit()?;
                Ok(changed)
            }
        }
    }

    pub fn resolve_selection_paths(
        &self,
        sel: &SelectionDescriptor,
        limit: usize,
        images_only: bool,
    ) -> Result<Vec<(String, String, String)>, Error> {
        let mut out = Vec::new();
        match sel {
            SelectionDescriptor::Explicit { ids } => {
                let mut stmt = self
                    .conn
                    .prepare("SELECT id,path,filename,mime_type FROM media_files WHERE id=?")?;
                for id in ids.iter().take(limit) {
                    if let Some((mid, p, fname, mime)) = stmt
                        .query_row([id], |r| {
                            Ok((
                                r.get::<_, String>(0)?,
                                r.get::<_, String>(1)?,
                                r.get::<_, String>(2)?,
                                r.get::<_, String>(3)?,
                            ))
                        })
                        .optional()?
                    {
                        if !images_only || mime.starts_with("image/") {
                            out.push((mid, p, fname));
                        }
                    }
                }
            }
            SelectionDescriptor::AllMatching {
                query,
                excluded_ids,
            } => {
                let (joins_sql, mut clauses, mut bind_vals) = build_media_filter_sql(query);
                if images_only {
                    clauses.push("m.mime_type LIKE 'image/%'".to_owned());
                }
                let excluded: std::collections::HashSet<&str> =
                    excluded_ids.iter().map(String::as_str).collect();
                let where_sql = if clauses.is_empty() {
                    String::new()
                } else {
                    format!("WHERE {}", clauses.join(" AND "))
                };
                let lim_idx = bind_vals.len() + 1;
                bind_vals.push(Value::Integer((limit + excluded_ids.len()) as i64));
                let sql = format!(
                    "SELECT m.id,m.path,m.filename FROM media_files m {joins_sql} {where_sql} ORDER BY m.sort_at DESC LIMIT ?{lim_idx}"
                );
                let mut stmt = self.conn.prepare(&sql)?;
                let mut rows = stmt.query(rusqlite::params_from_iter(bind_vals))?;
                while let Some(r) = rows.next()? {
                    let id: String = r.get(0)?;
                    if excluded.contains(id.as_str()) {
                        continue;
                    }
                    out.push((id, r.get(1)?, r.get(2)?));
                    if out.len() >= limit {
                        break;
                    }
                }
            }
        }
        Ok(out)
    }

    pub fn remove_selection_from_album(
        &mut self,
        album_id: &str,
        sel: &SelectionDescriptor,
    ) -> Result<usize, Error> {
        match sel {
            SelectionDescriptor::Explicit { ids } => {
                self.remove_from_album(album_id, ids)?;
                Ok(ids.len())
            }
            SelectionDescriptor::AllMatching {
                query,
                excluded_ids,
            } => {
                let (joins_sql, mut clauses, mut bind_vals) = build_media_filter_sql(query);
                let tx = self.conn.transaction()?;
                if !excluded_ids.is_empty() {
                    tx.execute(
                        "CREATE TEMP TABLE IF NOT EXISTS _sel_excluded(id TEXT PRIMARY KEY)",
                        [],
                    )?;
                    tx.execute("DELETE FROM _sel_excluded", [])?;
                    let mut ex_stmt =
                        tx.prepare("INSERT OR IGNORE INTO _sel_excluded(id)VALUES(?)")?;
                    for eid in excluded_ids {
                        ex_stmt.execute([eid])?;
                    }
                    clauses.push("m.id NOT IN (SELECT id FROM _sel_excluded)".to_owned());
                }
                let where_sql = if clauses.is_empty() {
                    String::new()
                } else {
                    format!("WHERE {}", clauses.join(" AND "))
                };
                let alb_idx = bind_vals.len() + 1;
                bind_vals.push(Value::Text(album_id.to_owned()));
                let sql = format!(
                    "DELETE FROM album_items WHERE album_id=?{alb_idx} AND media_id IN (SELECT m.id FROM media_files m {joins_sql} {where_sql})"
                );
                let changed = tx.execute(&sql, rusqlite::params_from_iter(bind_vals))?;
                if !excluded_ids.is_empty() {
                    let _ = tx.execute("DELETE FROM _sel_excluded", []);
                }
                tx.commit()?;
                Ok(changed)
            }
        }
    }

    pub fn backup_sources(&self, album_ids: &[String]) -> Result<Vec<BackupSourceItem>, Error> {
        if album_ids.is_empty() {
            let mut stmt = self.conn.prepare(
                "SELECT m.id,r.path,m.path,m.filename,m.mime_type,m.size_bytes,COALESCE(m.modified_at,0),mm.capture_at,c.category
                 FROM media_files m
                 JOIN roots r ON r.id=m.root_id
                 LEFT JOIN media_metadata mm ON mm.media_id=m.id
                 LEFT JOIN classifications c ON c.media_id=m.id
                 ORDER BY m.path",
            )?;
            let rows = stmt
                .query_map([], |r| {
                    Ok(BackupSourceItem {
                        media_id: r.get(0)?,
                        root_path: std::path::PathBuf::from(r.get::<_, String>(1)?),
                        source_path: std::path::PathBuf::from(r.get::<_, String>(2)?),
                        filename: r.get(3)?,
                        mime_type: r.get(4)?,
                        size_bytes: r.get::<_, i64>(5)?.max(0) as u64,
                        modified_at: r.get(6)?,
                        capture_at: r.get(7)?,
                        album_name: None,
                        category: r.get(8)?,
                    })
                })?
                .collect::<Result<Vec<_>, _>>()?;
            return Ok(rows);
        }

        let placeholders: Vec<String> = (1..=album_ids.len()).map(|i| format!("?{i}")).collect();
        let sql = format!(
            "SELECT m.id,r.path,m.path,m.filename,m.mime_type,m.size_bytes,COALESCE(m.modified_at,0),mm.capture_at,a.name,c.category
             FROM album_items ai
             JOIN albums a ON a.id=ai.album_id
             JOIN media_files m ON m.id=ai.media_id
             JOIN roots r ON r.id=m.root_id
             LEFT JOIN media_metadata mm ON mm.media_id=m.id
             LEFT JOIN classifications c ON c.media_id=m.id
             WHERE ai.album_id IN ({})
             ORDER BY a.name, m.path",
            placeholders.join(",")
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt
            .query_map(
                rusqlite::params_from_iter(album_ids.iter().map(|s| Value::Text(s.clone()))),
                |r| {
                    Ok(BackupSourceItem {
                        media_id: r.get(0)?,
                        root_path: std::path::PathBuf::from(r.get::<_, String>(1)?),
                        source_path: std::path::PathBuf::from(r.get::<_, String>(2)?),
                        filename: r.get(3)?,
                        mime_type: r.get(4)?,
                        size_bytes: r.get::<_, i64>(5)?.max(0) as u64,
                        modified_at: r.get(6)?,
                        capture_at: r.get(7)?,
                        album_name: r.get(8)?,
                        category: r.get(9)?,
                    })
                },
            )?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn load_backup_manifest(
        &self,
        dest_root: &str,
    ) -> Result<std::collections::HashMap<String, ExistingManifestEntry>, Error> {
        let mut map = std::collections::HashMap::new();
        let mut stmt = self.conn.prepare(
            "SELECT media_id,dest_path,source_size,source_mtime,sha256,status
             FROM backup_manifest WHERE dest_root=?",
        )?;
        let mut rows = stmt.query([dest_root])?;
        while let Some(row) = rows.next()? {
            let media_id: String = row.get(0)?;
            map.insert(
                media_id,
                ExistingManifestEntry {
                    dest_path: row.get(1)?,
                    source_size: row.get(2)?,
                    source_mtime: row.get(3)?,
                    sha256: row.get(4)?,
                    status: row.get(5)?,
                },
            );
        }
        Ok(map)
    }

    pub fn save_backup_run(
        &mut self,
        run: &BackupRunView,
        outcomes: &[BackupItemOutcome],
        dest_root: &str,
    ) -> Result<(), Error> {
        let now = ts(Some(SystemTime::now())).unwrap_or(0);
        let tx = self.conn.transaction()?;
        tx.execute(
            "INSERT INTO backup_runs(id,profile_name,dest_path,layout,verify_mode,status,copied,skipped,failed,bytes_copied,started_at,finished_at)
             VALUES(?,?,?,?,?,?,?,?,?,?,?,?)
             ON CONFLICT(id) DO UPDATE SET status=excluded.status,copied=excluded.copied,skipped=excluded.skipped,failed=excluded.failed,bytes_copied=excluded.bytes_copied,finished_at=excluded.finished_at",
            params![
                run.id,
                run.profile_name,
                run.dest_path,
                run.layout,
                run.verify_mode,
                run.status,
                run.copied,
                run.skipped,
                run.failed,
                run.bytes_copied,
                run.started_at,
                run.finished_at
            ],
        )?;
        {
            let mut stmt = tx.prepare(
                "INSERT INTO backup_manifest(dest_root,media_id,dest_path,source_size,source_mtime,sha256,status,error,updated_at)
                 VALUES(?,?,?,?,?,?,?,?,?)
                 ON CONFLICT(dest_root,media_id) DO UPDATE SET dest_path=excluded.dest_path,source_size=excluded.source_size,source_mtime=excluded.source_mtime,sha256=COALESCE(excluded.sha256,backup_manifest.sha256),status=excluded.status,error=excluded.error,updated_at=excluded.updated_at",
            )?;
            for o in outcomes {
                stmt.execute(params![
                    dest_root,
                    o.media_id,
                    o.dest_path,
                    o.source_size,
                    o.source_mtime,
                    o.sha256,
                    o.status,
                    o.error,
                    now
                ])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn list_backup_runs(&self) -> Result<Vec<BackupRunView>, Error> {
        let mut stmt = self.conn.prepare(
            "SELECT id,profile_name,dest_path,layout,verify_mode,status,copied,skipped,failed,bytes_copied,started_at,finished_at
             FROM backup_runs ORDER BY started_at DESC LIMIT 30",
        )?;
        let rows = stmt
            .query_map([], |r| {
                Ok(BackupRunView {
                    id: r.get(0)?,
                    profile_name: r.get(1)?,
                    dest_path: r.get(2)?,
                    layout: r.get(3)?,
                    verify_mode: r.get(4)?,
                    status: r.get(5)?,
                    copied: r.get(6)?,
                    skipped: r.get(7)?,
                    failed: r.get(8)?,
                    bytes_copied: r.get(9)?,
                    started_at: r.get(10)?,
                    finished_at: r.get(11)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn list_backup_profiles(&self) -> Result<Vec<BackupProfileView>, Error> {
        let mut stmt = self.conn.prepare(
            "SELECT id,name,album_ids_json,dest_path,layout,verify_mode
             FROM backup_profiles ORDER BY name COLLATE NOCASE ASC",
        )?;
        let rows = stmt
            .query_map([], |r| {
                let json: String = r.get(2)?;
                let album_ids: Vec<String> = serde_json::from_str(&json).unwrap_or_default();
                Ok(BackupProfileView {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    album_ids,
                    dest_path: r.get(3)?,
                    layout: r.get(4)?,
                    verify_mode: r.get(5)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn save_backup_profile(
        &self,
        name: &str,
        album_ids: &[String],
        dest_path: &str,
        layout: &str,
        verify_mode: &str,
    ) -> Result<BackupProfileView, Error> {
        let id = Uuid::new_v4().to_string();
        let now = ts(Some(SystemTime::now())).unwrap_or(0);
        let json = serde_json::to_string(album_ids).unwrap_or_else(|_| "[]".to_owned());
        self.conn.execute(
            "INSERT INTO backup_profiles(id,name,album_ids_json,dest_path,layout,verify_mode,created_at)
             VALUES(?,?,?,?,?,?,?)
             ON CONFLICT(name) DO UPDATE SET album_ids_json=excluded.album_ids_json,dest_path=excluded.dest_path,layout=excluded.layout,verify_mode=excluded.verify_mode",
            params![id, name.trim(), json, dest_path, layout, verify_mode, now],
        )?;
        Ok(BackupProfileView {
            id,
            name: name.trim().to_owned(),
            album_ids: album_ids.to_vec(),
            dest_path: dest_path.to_owned(),
            layout: layout.to_owned(),
            verify_mode: verify_mode.to_owned(),
        })
    }

    pub fn delete_backup_profile(&self, profile_id: &str) -> Result<(), Error> {
        self.conn
            .execute("DELETE FROM backup_profiles WHERE id=?", [profile_id])?;
        Ok(())
    }

    pub fn get_setting(&self, key: &str) -> Result<Option<String>, Error> {
        Ok(self
            .conn
            .query_row("SELECT value FROM settings WHERE key=?", [key], |r| {
                r.get(0)
            })
            .optional()?)
    }

    pub fn set_setting(&self, key: &str, value: &str) -> Result<(), Error> {
        self.conn.execute(
            "INSERT INTO settings(key,value)VALUES(?,?)
             ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            params![key, value],
        )?;
        Ok(())
    }

    pub fn list_unscanned_media_for_faces(
        &self,
        model_name: &str,
    ) -> Result<Vec<(String, String, Option<i64>)>, Error> {
        let mut stmt = self.conn.prepare(
            "SELECT m.id,m.path,mm.capture_at
             FROM media_files m
             LEFT JOIN media_metadata mm ON mm.media_id=m.id
             LEFT JOIN media_face_scans mfs ON mfs.media_id=m.id
             LEFT JOIN classifications cls ON cls.media_id=m.id
             WHERE m.mime_type LIKE 'image/%'
               AND (mfs.media_id IS NULL OR mfs.model_name != ?1)
               AND COALESCE(cls.category, '') NOT IN ('Screenshots', 'Documents', 'Receipts')
               AND LOWER(m.filename) NOT LIKE '%screenshot%'
               AND LOWER(m.filename) NOT LIKE '%screen_shot%'
               AND LOWER(m.path) NOT LIKE '%\\screenshots\\%'
               AND LOWER(m.path) NOT LIKE '%/screenshots/%'",
        )?;
        let rows = stmt
            .query_map([model_name], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn load_existing_person_clusters(&self) -> Result<Vec<ExistingPersonCluster>, Error> {
        let mut p_stmt = self.conn.prepare(
            "SELECT DISTINCT person_id FROM face_detections WHERE person_id IS NOT NULL",
        )?;
        let person_ids: Vec<String> = p_stmt
            .query_map([], |r| r.get(0))?
            .collect::<Result<Vec<_>, _>>()?;

        let mut media_stmt = self
            .conn
            .prepare("SELECT DISTINCT media_id FROM face_detections WHERE person_id=?")?;
        let mut proto_stmt = self.conn.prepare(
            "SELECT embedding FROM person_prototypes WHERE person_id=? ORDER BY prototype_idx ASC",
        )?;
        let mut emb_fallback_stmt = self.conn.prepare(
            "SELECT fe.embedding FROM face_embeddings fe
             JOIN face_detections fd ON fd.id = fe.face_id
             WHERE fd.person_id=? LIMIT 5",
        )?;

        let mut out = Vec::with_capacity(person_ids.len());
        for pid in person_ids {
            let media_ids: std::collections::HashSet<String> = media_stmt
                .query_map([&pid], |r| r.get(0))?
                .collect::<Result<Vec<String>, _>>()?
                .into_iter()
                .collect();
            let mut prototypes: Vec<Vec<f32>> = proto_stmt
                .query_map([&pid], |r| {
                    let bytes: Vec<u8> = r.get(0)?;
                    Ok(le_bytes_to_f32_vec(&bytes))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            if prototypes.is_empty() {
                prototypes = emb_fallback_stmt
                    .query_map([&pid], |r| {
                        let bytes: Vec<u8> = r.get(0)?;
                        Ok(le_bytes_to_f32_vec(&bytes))
                    })?
                    .collect::<Result<Vec<_>, _>>()?;
            }
            if !prototypes.is_empty() {
                out.push(ExistingPersonCluster {
                    person_id: pid,
                    media_ids,
                    prototypes,
                });
            }
        }
        Ok(out)
    }

    pub fn clear_all_face_data(&mut self) -> Result<(), Error> {
        let tx = self.conn.transaction()?;
        tx.execute("DELETE FROM merge_suggestions", [])?;
        tx.execute("DELETE FROM person_prototypes", [])?;
        tx.execute("DELETE FROM face_embeddings", [])?;
        tx.execute("DELETE FROM face_detections", [])?;
        tx.execute("DELETE FROM people", [])?;
        tx.execute("DELETE FROM media_face_scans", [])?;
        tx.commit()?;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn append_face_clustering_result(
        &mut self,
        attached_to_existing: &[(String, FaceDetectionRecord)],
        new_clusters: &[FaceClusterRecord],
        unassigned: &[FaceDetectionRecord],
        new_pair_suggestions: &[MergeSuggestionRecord],
        cross_suggestions: &[(usize, String, f32)],
        scanned_media_ids: &[String],
        model_name: &str,
    ) -> Result<(), Error> {
        let now = ts(Some(SystemTime::now())).unwrap_or(0);
        let tx = self.conn.transaction()?;
        {
            let mut p_stmt = tx.prepare("INSERT OR IGNORE INTO people(id,name)VALUES(?,NULL)")?;
            let mut f_stmt = tx.prepare(
                "INSERT INTO face_detections(id,media_id,person_id,bounds)VALUES(?,?,?,?)",
            )?;
            let mut e_stmt = tx.prepare(
                "INSERT INTO face_embeddings(face_id,model_version,embedding,quality_score,is_core,yaw_angle)
                 VALUES(?,?,?,?,?,?)",
            )?;
            let mut proto_stmt = tx.prepare(
                "INSERT INTO person_prototypes(person_id,prototype_idx,embedding)VALUES(?,?,?)",
            )?;

            for (existing_pid, face) in attached_to_existing {
                f_stmt.execute(params![
                    face.face_id,
                    face.media_id,
                    existing_pid,
                    face.bounds_with_crop
                ])?;
                e_stmt.execute(params![
                    face.face_id,
                    face.model_version,
                    f32_slice_to_le_bytes(&face.embedding),
                    f64::from(face.quality_score),
                    if face.is_core { 1_i64 } else { 0_i64 },
                    face.yaw_angle.map(f64::from)
                ])?;
            }

            let mut new_person_ids = Vec::with_capacity(new_clusters.len());
            for cluster in new_clusters {
                if cluster.faces.is_empty() {
                    new_person_ids.push(None);
                    continue;
                }
                let person_id = format!("cluster-{}", Uuid::new_v4());
                p_stmt.execute([&person_id])?;
                for face in &cluster.faces {
                    f_stmt.execute(params![
                        face.face_id,
                        face.media_id,
                        person_id,
                        face.bounds_with_crop
                    ])?;
                    e_stmt.execute(params![
                        face.face_id,
                        face.model_version,
                        f32_slice_to_le_bytes(&face.embedding),
                        f64::from(face.quality_score),
                        if face.is_core { 1_i64 } else { 0_i64 },
                        face.yaw_angle.map(f64::from)
                    ])?;
                }
                for (p_idx, proto) in cluster.prototypes.iter().enumerate() {
                    proto_stmt.execute(params![
                        person_id,
                        p_idx as i64,
                        f32_slice_to_le_bytes(proto)
                    ])?;
                }
                new_person_ids.push(Some(person_id));
            }

            for face in unassigned {
                f_stmt.execute(params![
                    face.face_id,
                    face.media_id,
                    Option::<String>::None,
                    face.bounds_with_crop
                ])?;
                e_stmt.execute(params![
                    face.face_id,
                    face.model_version,
                    f32_slice_to_le_bytes(&face.embedding),
                    f64::from(face.quality_score),
                    if face.is_core { 1_i64 } else { 0_i64 },
                    face.yaw_angle.map(f64::from)
                ])?;
            }

            let mut s_stmt = tx.prepare(
                "INSERT OR IGNORE INTO merge_suggestions(person_a,person_b,similarity,status)
                 VALUES(?,?,?,'pending')",
            )?;
            for s in new_pair_suggestions {
                if let (Some(Some(pa)), Some(Some(pb))) = (
                    new_person_ids.get(s.cluster_a),
                    new_person_ids.get(s.cluster_b),
                ) {
                    if pa != pb {
                        let (lo, hi) = if pa < pb { (pa, pb) } else { (pb, pa) };
                        s_stmt.execute(params![lo, hi, f64::from(s.similarity)])?;
                    }
                }
            }
            for (cluster_idx, existing_pid, sim) in cross_suggestions {
                if let Some(Some(pa)) = new_person_ids.get(*cluster_idx) {
                    if pa != existing_pid {
                        let (lo, hi) = if pa.as_str() < existing_pid.as_str() {
                            (pa.as_str(), existing_pid.as_str())
                        } else {
                            (existing_pid.as_str(), pa.as_str())
                        };
                        s_stmt.execute(params![lo, hi, f64::from(*sim)])?;
                    }
                }
            }

            let mut scan_stmt = tx.prepare(
                "INSERT INTO media_face_scans(media_id,model_name,scanned_at)VALUES(?,?,?)
                 ON CONFLICT(media_id) DO UPDATE SET model_name=excluded.model_name,scanned_at=excluded.scanned_at",
            )?;
            for mid in scanned_media_ids {
                scan_stmt.execute(params![mid, model_name, now])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn list_thumbnail_paths(&self) -> Result<std::collections::HashMap<String, String>, Error> {
        let mut stmt = self.conn.prepare("SELECT media_id,path FROM thumbnails")?;
        let mut rows = stmt.query([])?;
        let mut map = std::collections::HashMap::new();
        while let Some(r) = rows.next()? {
            map.insert(r.get(0)?, r.get(1)?);
        }
        Ok(map)
    }

    pub fn list_media_for_hashing(
        &self,
    ) -> Result<
        Vec<(
            String,
            String,
            Option<String>,
            Option<String>,
            Option<String>,
            i64,
        )>,
        Error,
    > {
        let mut stmt = self.conn.prepare(
            "SELECT m.id,m.path,t.path,mm.sha256,mm.perceptual_hash,m.size_bytes
             FROM media_files m
             LEFT JOIN thumbnails t ON t.media_id=m.id
             LEFT JOIN media_metadata mm ON mm.media_id=m.id
             WHERE m.mime_type LIKE 'image/%'",
        )?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn save_hashes_batch(
        &mut self,
        items: &[(String, Option<String>, Option<String>)],
    ) -> Result<(), Error> {
        if items.is_empty() {
            return Ok(());
        }
        let tx = self.conn.transaction()?;
        {
            let mut stmt = tx.prepare(
                "INSERT INTO media_metadata(media_id,sha256,perceptual_hash)VALUES(?,?,?)
                 ON CONFLICT(media_id) DO UPDATE SET
                   sha256=COALESCE(excluded.sha256,media_metadata.sha256),
                   perceptual_hash=COALESCE(excluded.perceptual_hash,media_metadata.perceptual_hash)",
            )?;
            for (id, sha, phash) in items {
                stmt.execute(params![id, sha, phash])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn save_duplicate_groups(&mut self, groups: &[DuplicateGroupResult]) -> Result<(), Error> {
        let tx = self.conn.transaction()?;
        tx.execute("DELETE FROM duplicate_group_items", [])?;
        tx.execute("DELETE FROM duplicate_groups", [])?;
        {
            let mut g_stmt =
                tx.prepare("INSERT OR REPLACE INTO duplicate_groups(id,kind)VALUES(?,?)")?;
            let mut i_stmt = tx.prepare(
                "INSERT OR IGNORE INTO duplicate_group_items(group_id,media_id)VALUES(?,?)",
            )?;
            for g in groups {
                g_stmt.execute(params![g.id, g.kind])?;
                for mid in &g.media_ids {
                    i_stmt.execute(params![g.id, mid])?;
                }
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn list_duplicate_groups(&self, kind: &str) -> Result<Vec<DuplicateGroupView>, Error> {
        let mut stmt = self.conn.prepare(
            "SELECT dg.id,dg.kind,m.id,m.path,m.filename,m.mime_type,m.size_bytes,mm.width,mm.height,COALESCE(m.modified_at,0),m.sort_at,mm.capture_at,t.path,COALESCE(mf.is_favourite,0),COALESCE(mf.rating,0)
             FROM duplicate_groups dg
             JOIN duplicate_group_items dgi ON dgi.group_id=dg.id
             JOIN media_files m ON m.id=dgi.media_id
             LEFT JOIN media_metadata mm ON mm.media_id=m.id
             LEFT JOIN thumbnails t ON t.media_id=m.id
             LEFT JOIN media_flags mf ON mf.media_id=m.id
             WHERE dg.kind=?
             ORDER BY dg.id",
        )?;
        let mut rows = stmt.query([kind])?;
        let mut out: Vec<DuplicateGroupView> = Vec::new();
        while let Some(r) = rows.next()? {
            let gid: String = r.get(0)?;
            let gkind: String = r.get(1)?;
            let item = MediaView {
                id: r.get(2)?,
                path: r.get(3)?,
                filename: r.get(4)?,
                mime_type: r.get(5)?,
                size_bytes: r.get(6)?,
                width: r.get(7)?,
                height: r.get(8)?,
                modified_at: r.get::<_, i64>(9)?.to_string(),
                sort_at: r.get(10)?,
                capture_at: r.get(11)?,
                thumbnail_path: r.get(12)?,
                is_favourite: r.get::<_, i64>(13)? != 0,
                rating: r.get(14)?,
                is_hidden: false,
                duration_ms: None,
            };
            if let Some(last) = out.last_mut().filter(|g| g.id == gid) {
                last.items.push(item);
            } else {
                out.push(DuplicateGroupView {
                    id: gid,
                    kind: gkind,
                    items: vec![item],
                });
            }
        }
        out.retain(|g| g.items.len() > 1);
        Ok(out)
    }

    pub fn list_classification_inputs(&self) -> Result<Vec<ClassificationInput>, Error> {
        let mut stmt = self.conn.prepare(
            "SELECT m.id,m.path,m.filename,m.mime_type,mm.width,mm.height,mm.camera_make,mm.gps_lat,ot.text
             FROM media_files m
             LEFT JOIN media_metadata mm ON mm.media_id=m.id
             LEFT JOIN ocr_text ot ON ot.media_id=m.id
             LEFT JOIN classifications cl ON cl.media_id=m.id
             WHERE cl.media_id IS NULL OR cl.category = 'Other'",
        )?;
        let rows = stmt
            .query_map([], |r| {
                let gps_lat: Option<f64> = r.get(7)?;
                Ok(ClassificationInput {
                    media_id: r.get(0)?,
                    path: r.get(1)?,
                    filename: r.get(2)?,
                    mime_type: r.get(3)?,
                    width: r.get(4)?,
                    height: r.get(5)?,
                    camera_make: r.get(6)?,
                    has_gps: gps_lat.is_some(),
                    ocr_text: r.get(8)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn save_ocr_text_batch(&mut self, items: &[(String, String)]) -> Result<(), Error> {
        if items.is_empty() {
            return Ok(());
        }
        let now = ts(Some(SystemTime::now())).unwrap_or(0);
        let tx = self.conn.transaction()?;
        {
            let mut stmt = tx.prepare(
                "INSERT INTO ocr_text(media_id,text,updated_at)VALUES(?,?,?)
                 ON CONFLICT(media_id) DO UPDATE SET text=excluded.text,updated_at=excluded.updated_at",
            )?;
            for (id, text) in items {
                stmt.execute(params![id, text, now])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn save_classifications_batch(
        &mut self,
        items: &[ClassificationResult],
    ) -> Result<(), Error> {
        if items.is_empty() {
            return Ok(());
        }
        let tx = self.conn.transaction()?;
        {
            let mut del = tx.prepare("DELETE FROM classifications WHERE media_id=?")?;
            let mut ins = tx.prepare(
                "INSERT INTO classifications(id,media_id,category,confidence)VALUES(?,?,?,?)",
            )?;
            for c in items {
                del.execute([&c.media_id])?;
                ins.execute(params![
                    Uuid::new_v4().to_string(),
                    c.media_id,
                    c.category,
                    c.confidence
                ])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn list_tags(&self) -> Result<Vec<CategoryCount>, Error> {
        let mut stmt = self.conn.prepare(
            "SELECT t.name,COUNT(DISTINCT mt.media_id)
             FROM tags t
             JOIN media_tags mt ON mt.tag_id=t.id
             GROUP BY t.id
             ORDER BY COUNT(DISTINCT mt.media_id) DESC, t.name COLLATE NOCASE ASC",
        )?;
        let rows = stmt
            .query_map([], |r| {
                Ok(CategoryCount {
                    category: r.get(0)?,
                    count: r.get(1)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn list_category_counts(&self) -> Result<Vec<CategoryCount>, Error> {
        let mut stmt = self.conn.prepare(
            "SELECT category,COUNT(*) FROM classifications GROUP BY category ORDER BY COUNT(*) DESC",
        )?;
        let rows = stmt
            .query_map([], |r| {
                Ok(CategoryCount {
                    category: r.get(0)?,
                    count: r.get(1)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn list_people(&self) -> Result<Vec<PersonView>, Error> {
        let mut stmt = self.conn.prepare(
            "SELECT p.id,p.name,COUNT(fd.id),MIN(fd.bounds)
             FROM people p
             INNER JOIN face_detections fd ON fd.person_id=p.id
             GROUP BY p.id
             HAVING COUNT(fd.id) > 0
             ORDER BY COUNT(fd.id) DESC",
        )?;
        let rows = stmt
            .query_map([], |r| {
                let bounds: Option<String> = r.get(3)?;
                let avatar_path = bounds
                    .and_then(|b| b.split('|').nth(1).map(str::to_owned))
                    .filter(|s| !s.is_empty());
                Ok(PersonView {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    face_count: r.get(2)?,
                    avatar_path,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn rename_person(&self, person_id: &str, name: &str) -> Result<(), Error> {
        self.conn.execute(
            "UPDATE people SET name=? WHERE id=?",
            params![name.trim(), person_id],
        )?;
        Ok(())
    }

    pub fn merge_people(&mut self, target_id: &str, source_ids: &[String]) -> Result<(), Error> {
        if source_ids.is_empty() {
            return Ok(());
        }
        let tx = self.conn.transaction()?;
        {
            let mut upd = tx.prepare("UPDATE face_detections SET person_id=? WHERE person_id=?")?;
            let mut del_proto = tx.prepare("DELETE FROM person_prototypes WHERE person_id=?")?;
            let mut del_sugg =
                tx.prepare("DELETE FROM merge_suggestions WHERE person_a=? OR person_b=?")?;
            let mut del = tx.prepare("DELETE FROM people WHERE id=?")?;
            for sid in source_ids {
                if sid == target_id {
                    continue;
                }
                upd.execute(params![target_id, sid])?;
                del_proto.execute([sid])?;
                del_sugg.execute(params![sid, sid])?;
                del.execute([sid])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn save_face_clustering_result(
        &mut self,
        clusters: &[FaceClusterRecord],
        unassigned: &[FaceDetectionRecord],
        suggestions: &[MergeSuggestionRecord],
    ) -> Result<(), Error> {
        let tx = self.conn.transaction()?;
        tx.execute("DELETE FROM merge_suggestions", [])?;
        tx.execute("DELETE FROM person_prototypes", [])?;
        tx.execute("DELETE FROM face_embeddings", [])?;
        tx.execute("DELETE FROM face_detections", [])?;
        tx.execute("DELETE FROM people WHERE name IS NULL", [])?;

        let mut person_ids = Vec::with_capacity(clusters.len());
        {
            let mut p_stmt = tx.prepare("INSERT OR IGNORE INTO people(id,name)VALUES(?,NULL)")?;
            let mut f_stmt = tx.prepare(
                "INSERT INTO face_detections(id,media_id,person_id,bounds)VALUES(?,?,?,?)",
            )?;
            let mut e_stmt = tx.prepare(
                "INSERT INTO face_embeddings(face_id,model_version,embedding,quality_score,is_core,yaw_angle)
                 VALUES(?,?,?,?,?,?)",
            )?;
            let mut proto_stmt = tx.prepare(
                "INSERT INTO person_prototypes(person_id,prototype_idx,embedding)VALUES(?,?,?)",
            )?;
            for cluster in clusters {
                if cluster.faces.is_empty() {
                    person_ids.push(None);
                    continue;
                }
                let person_id = format!("cluster-{}", Uuid::new_v4());
                p_stmt.execute([&person_id])?;
                for face in &cluster.faces {
                    f_stmt.execute(params![
                        face.face_id,
                        face.media_id,
                        person_id,
                        face.bounds_with_crop
                    ])?;
                    e_stmt.execute(params![
                        face.face_id,
                        face.model_version,
                        f32_slice_to_le_bytes(&face.embedding),
                        f64::from(face.quality_score),
                        if face.is_core { 1_i64 } else { 0_i64 },
                        face.yaw_angle.map(f64::from)
                    ])?;
                }
                for (p_idx, proto) in cluster.prototypes.iter().enumerate() {
                    proto_stmt.execute(params![
                        person_id,
                        p_idx as i64,
                        f32_slice_to_le_bytes(proto)
                    ])?;
                }
                person_ids.push(Some(person_id));
            }
            for face in unassigned {
                f_stmt.execute(params![
                    face.face_id,
                    face.media_id,
                    Option::<String>::None,
                    face.bounds_with_crop
                ])?;
                e_stmt.execute(params![
                    face.face_id,
                    face.model_version,
                    f32_slice_to_le_bytes(&face.embedding),
                    f64::from(face.quality_score),
                    if face.is_core { 1_i64 } else { 0_i64 },
                    face.yaw_angle.map(f64::from)
                ])?;
            }
            let mut s_stmt = tx.prepare(
                "INSERT OR IGNORE INTO merge_suggestions(person_a,person_b,similarity,status)
                 VALUES(?,?,?,'pending')",
            )?;
            for s in suggestions {
                if let (Some(Some(pa)), Some(Some(pb))) =
                    (person_ids.get(s.cluster_a), person_ids.get(s.cluster_b))
                {
                    if pa != pb {
                        let (lo, hi) = if pa < pb { (pa, pb) } else { (pb, pa) };
                        s_stmt.execute(params![lo, hi, f64::from(s.similarity)])?;
                    }
                }
            }
        }
        tx.execute(
            "DELETE FROM people WHERE id NOT IN (SELECT DISTINCT person_id FROM face_detections WHERE person_id IS NOT NULL)",
            [],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn unassigned_face_count(&self) -> Result<i64, Error> {
        Ok(self.conn.query_row(
            "SELECT COUNT(*) FROM face_detections WHERE person_id IS NULL",
            [],
            |r| r.get(0),
        )?)
    }

    pub fn list_merge_suggestions(&self) -> Result<Vec<MergeSuggestionView>, Error> {
        let mut stmt = self.conn.prepare(
            "SELECT ms.person_a, pa.name, COUNT(DISTINCT fa.id), MIN(fa.bounds),
                    ms.person_b, pb.name, COUNT(DISTINCT fb.id), MIN(fb.bounds),
                    ms.similarity, ms.status
             FROM merge_suggestions ms
             JOIN people pa ON pa.id = ms.person_a
             JOIN people pb ON pb.id = ms.person_b
             JOIN face_detections fa ON fa.person_id = pa.id
             JOIN face_detections fb ON fb.person_id = pb.id
             WHERE ms.status = 'pending'
             GROUP BY ms.person_a, ms.person_b
             ORDER BY ms.similarity DESC",
        )?;
        let parse_avatar = |bounds: Option<String>| -> Option<String> {
            bounds
                .and_then(|b| b.split('|').nth(1).map(str::to_owned))
                .filter(|s| !s.is_empty())
        };
        let rows = stmt
            .query_map([], |r| {
                Ok(MergeSuggestionView {
                    person_a: r.get(0)?,
                    person_a_name: r.get(1)?,
                    person_a_count: r.get(2)?,
                    person_a_avatar: parse_avatar(r.get(3)?),
                    person_b: r.get(4)?,
                    person_b_name: r.get(5)?,
                    person_b_count: r.get(6)?,
                    person_b_avatar: parse_avatar(r.get(7)?),
                    similarity: r.get(8)?,
                    status: r.get(9)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn resolve_merge_suggestion(
        &mut self,
        person_a: &str,
        person_b: &str,
        accept: bool,
    ) -> Result<(), Error> {
        if accept {
            self.merge_people(person_a, &[person_b.to_owned()])?;
        } else {
            self.conn.execute(
                "UPDATE merge_suggestions SET status='rejected'
                 WHERE (person_a=? AND person_b=?) OR (person_a=? AND person_b=?)",
                params![person_a, person_b, person_b, person_a],
            )?;
        }
        Ok(())
    }

    pub fn dismiss_all_merge_suggestions(&self) -> Result<(), Error> {
        self.conn.execute(
            "UPDATE merge_suggestions SET status='rejected' WHERE status='pending'",
            [],
        )?;
        Ok(())
    }

    /// Auto-merges pending suggestions >= `auto_merge_min` (e.g. 0.75) and rejects < `ask_min` (0.70).
    pub fn enforce_merge_thresholds(
        &mut self,
        auto_merge_min: f64,
        ask_min: f64,
    ) -> Result<usize, Error> {
        let mut stmt = self.conn.prepare(
            "SELECT person_a, person_b, similarity FROM merge_suggestions
             WHERE status='pending' AND similarity >= ? ORDER BY similarity DESC",
        )?;
        let to_merge: Vec<(String, String)> = stmt
            .query_map([auto_merge_min], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        drop(stmt);

        let mut merged_count = 0usize;
        for (pa, pb) in to_merge {
            let exists_a: bool = self
                .conn
                .query_row("SELECT 1 FROM people WHERE id=?", [&pa], |_| Ok(()))
                .optional()?
                .is_some();
            let exists_b: bool = self
                .conn
                .query_row("SELECT 1 FROM people WHERE id=?", [&pb], |_| Ok(()))
                .optional()?
                .is_some();
            if exists_a && exists_b && pa != pb {
                self.merge_people(&pa, &[pb])?;
                merged_count += 1;
            }
        }
        self.conn.execute(
            "DELETE FROM merge_suggestions WHERE status='pending' AND similarity < ?",
            [ask_min],
        )?;
        Ok(merged_count)
    }

    pub fn save_ai_tags_batch(&mut self, items: &[(String, Vec<String>)]) -> Result<(), Error> {
        if items.is_empty() {
            return Ok(());
        }
        let tx = self.conn.transaction()?;
        {
            let mut ins_tag = tx.prepare("INSERT OR IGNORE INTO tags(id,name)VALUES(?,?)")?;
            let mut get_tag = tx.prepare("SELECT id FROM tags WHERE name=?")?;
            let mut del_mt = tx.prepare("DELETE FROM media_tags WHERE media_id=?")?;
            let mut ins_mt =
                tx.prepare("INSERT OR IGNORE INTO media_tags(media_id,tag_id)VALUES(?,?)")?;
            for (media_id, tags) in items {
                del_mt.execute([media_id])?;
                for t in tags {
                    ins_tag.execute(params![Uuid::new_v4().to_string(), t])?;
                    let tid: String = get_tag.query_row([t], |r| r.get(0))?;
                    ins_mt.execute(params![media_id, tid])?;
                }
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Streams enriched `OrganiseInput` records in keyset-paginated batches ordered by `m.id`.
    /// Fetches each 1:N relation (classifications, tags, face clusters, duplicate groups) in
    /// independent batch queries against a TEMP table so rows are never multiplied by joins
    /// and unavailable metadata remains `None`.
    pub fn stream_organise_inputs<F>(
        &self,
        root_id: Option<&str>,
        batch_size: usize,
        mut on_batch: F,
    ) -> Result<(), Error>
    where
        F: FnMut(Vec<OrganiseInput>) -> Result<(), Error>,
    {
        let batch_limit = batch_size.max(1) as i64;
        let mut last_id = String::new();
        self.conn
            .execute_batch("CREATE TEMP TABLE IF NOT EXISTS _org_batch(id TEXT PRIMARY KEY);")?;

        loop {
            let mut batch: Vec<OrganiseInput> = if let Some(rid) = root_id {
                let mut stmt = self.conn.prepare(
                    "SELECT m.id,m.root_id,r.path,m.path,m.filename,m.mime_type,m.size_bytes,
                            mm.capture_at,m.modified_at,mm.gps_lat,mm.gps_lon,ot.text
                     FROM media_files m
                     JOIN roots r ON r.id=m.root_id
                     LEFT JOIN media_metadata mm ON mm.media_id=m.id
                     LEFT JOIN ocr_text ot ON ot.media_id=m.id
                     WHERE m.root_id=?1 AND m.id>?2
                     ORDER BY m.id ASC
                     LIMIT ?3",
                )?;
                let rows = stmt
                    .query_map(params![rid, &last_id, batch_limit], |r| {
                        Ok(OrganiseInput {
                            media_id: r.get(0)?,
                            root_id: r.get(1)?,
                            root_path: std::path::PathBuf::from(r.get::<_, String>(2)?),
                            source_path: std::path::PathBuf::from(r.get::<_, String>(3)?),
                            filename: r.get(4)?,
                            mime_type: r.get(5)?,
                            size_bytes: u64::try_from(r.get::<_, i64>(6)?).unwrap_or(0),
                            capture_at: r.get(7)?,
                            modified_at: r.get(8)?,
                            gps_lat: r.get(9)?,
                            gps_lon: r.get(10)?,
                            ocr_text: r.get(11)?,
                            ..Default::default()
                        })
                    })?
                    .collect::<Result<Vec<_>, _>>()?;
                rows
            } else {
                let mut stmt = self.conn.prepare(
                    "SELECT m.id,m.root_id,r.path,m.path,m.filename,m.mime_type,m.size_bytes,
                            mm.capture_at,m.modified_at,mm.gps_lat,mm.gps_lon,ot.text
                     FROM media_files m
                     JOIN roots r ON r.id=m.root_id
                     LEFT JOIN media_metadata mm ON mm.media_id=m.id
                     LEFT JOIN ocr_text ot ON ot.media_id=m.id
                     WHERE m.id>?1
                     ORDER BY m.id ASC
                     LIMIT ?2",
                )?;
                let rows = stmt
                    .query_map(params![&last_id, batch_limit], |r| {
                        Ok(OrganiseInput {
                            media_id: r.get(0)?,
                            root_id: r.get(1)?,
                            root_path: std::path::PathBuf::from(r.get::<_, String>(2)?),
                            source_path: std::path::PathBuf::from(r.get::<_, String>(3)?),
                            filename: r.get(4)?,
                            mime_type: r.get(5)?,
                            size_bytes: u64::try_from(r.get::<_, i64>(6)?).unwrap_or(0),
                            capture_at: r.get(7)?,
                            modified_at: r.get(8)?,
                            gps_lat: r.get(9)?,
                            gps_lon: r.get(10)?,
                            ocr_text: r.get(11)?,
                            ..Default::default()
                        })
                    })?
                    .collect::<Result<Vec<_>, _>>()?;
                rows
            };

            if batch.is_empty() {
                break;
            }
            last_id = batch.last().unwrap().media_id.clone();

            let mut idx_by_id: std::collections::HashMap<String, usize> =
                std::collections::HashMap::with_capacity(batch.len());
            self.conn.execute("DELETE FROM _org_batch", [])?;
            {
                let mut ins = self.conn.prepare("INSERT INTO _org_batch(id) VALUES(?)")?;
                for (i, item) in batch.iter().enumerate() {
                    ins.execute([&item.media_id])?;
                    idx_by_id.insert(item.media_id.clone(), i);
                }
            }

            // 1. Classifications (highest confidence per media_id)
            {
                let mut stmt = self.conn.prepare(
                    "SELECT c.media_id, c.category, c.confidence
                     FROM classifications c
                     JOIN _org_batch b ON b.id=c.media_id
                     ORDER BY c.confidence DESC",
                )?;
                let mut rows = stmt.query([])?;
                while let Some(r) = rows.next()? {
                    let mid: String = r.get(0)?;
                    if let Some(&idx) = idx_by_id.get(&mid) {
                        if batch[idx].category.is_none() {
                            batch[idx].category = Some(r.get(1)?);
                            batch[idx].confidence = Some(r.get::<_, f64>(2)? as f32);
                        }
                    }
                }
            }

            // 2. Tags (distinct per media_id)
            {
                let mut stmt = self.conn.prepare(
                    "SELECT mt.media_id, t.name
                     FROM media_tags mt
                     JOIN _org_batch b ON b.id=mt.media_id
                     JOIN tags t ON t.id=mt.tag_id
                     ORDER BY t.name ASC",
                )?;
                let mut rows = stmt.query([])?;
                while let Some(r) = rows.next()? {
                    let mid: String = r.get(0)?;
                    let tag: String = r.get(1)?;
                    if let Some(&idx) = idx_by_id.get(&mid) {
                        if !batch[idx].tags.contains(&tag) {
                            batch[idx].tags.push(tag);
                        }
                    }
                }
            }

            // 3. Face cluster IDs (grouping signal) + user-confirmed person names
            {
                let mut stmt = self.conn.prepare(
                    "SELECT fd.media_id, fd.person_id, p.name
                     FROM face_detections fd
                     JOIN _org_batch b ON b.id=fd.media_id
                     LEFT JOIN people p ON p.id=fd.person_id
                     WHERE fd.person_id IS NOT NULL
                     ORDER BY fd.person_id ASC",
                )?;
                let mut rows = stmt.query([])?;
                while let Some(r) = rows.next()? {
                    let mid: String = r.get(0)?;
                    let pid: String = r.get(1)?;
                    let pname: Option<String> = r.get(2)?;
                    if let Some(&idx) = idx_by_id.get(&mid) {
                        if !batch[idx].face_cluster_ids.contains(&pid) {
                            batch[idx].face_cluster_ids.push(pid);
                        }
                        if let Some(name) = pname.filter(|s| !s.trim().is_empty()) {
                            if !batch[idx].person_names.contains(&name) {
                                batch[idx].person_names.push(name);
                            }
                        }
                    }
                }
            }

            // 4. Duplicate group membership
            {
                let mut stmt = self.conn.prepare(
                    "SELECT dgi.media_id, dgi.group_id
                     FROM duplicate_group_items dgi
                     JOIN _org_batch b ON b.id=dgi.media_id",
                )?;
                let mut rows = stmt.query([])?;
                while let Some(r) = rows.next()? {
                    let mid: String = r.get(0)?;
                    let gid: String = r.get(1)?;
                    if let Some(&idx) = idx_by_id.get(&mid) {
                        if batch[idx].duplicate_group_id.is_none() {
                            batch[idx].duplicate_group_id = Some(gid);
                        }
                    }
                }
            }

            let done = batch.len() < batch_size;
            on_batch(batch)?;
            if done {
                break;
            }
        }
        let _ = self.conn.execute("DELETE FROM _org_batch", []);
        Ok(())
    }

    pub fn list_organise_inputs(&self, root_id: Option<&str>) -> Result<Vec<OrganiseInput>, Error> {
        let mut out = Vec::new();
        self.stream_organise_inputs(root_id, 2_000, |batch| {
            out.extend(batch);
            Ok(())
        })?;
        Ok(out)
    }

    pub fn save_organise_plan(&mut self, moves: &[ProposedMove]) -> Result<(), Error> {
        let now = ts(Some(SystemTime::now())).unwrap_or(0);
        let tx = self.conn.transaction()?;
        tx.execute(
            "DELETE FROM organise_plans WHERE status IN ('pending','approved','rejected')",
            [],
        )?;
        {
            let mut stmt = tx.prepare(
                "INSERT INTO organise_plans(id,root_id,media_id,source_path,proposed_dest,reason,status,updated_at)
                 VALUES(?,?,?,?,?,?,'pending',?)",
            )?;
            for m in moves {
                stmt.execute(params![
                    Uuid::new_v4().to_string(),
                    m.root_id,
                    m.media_id,
                    m.source_path,
                    m.proposed_dest,
                    m.reason,
                    now
                ])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn list_organise_plan(&self) -> Result<Vec<OrganisePlanItemView>, Error> {
        let mut stmt = self.conn.prepare(
            "SELECT op.id,op.media_id,op.source_path,op.proposed_dest,op.reason,op.status,op.batch_id,t.path,
                    GROUP_CONCAT(DISTINCT tg.name)
             FROM organise_plans op
             LEFT JOIN thumbnails t ON t.media_id=op.media_id
             LEFT JOIN media_tags mt ON mt.media_id=op.media_id
             LEFT JOIN tags tg ON tg.id=mt.tag_id
             WHERE op.status IN ('pending','approved','rejected')
             GROUP BY op.id
             ORDER BY op.proposed_dest",
        )?;
        let rows = stmt
            .query_map([], |r| {
                let tags_csv: Option<String> = r.get(8)?;
                let tags = tags_csv
                    .unwrap_or_default()
                    .split(',')
                    .map(str::trim)
                    .filter(|x| !x.is_empty())
                    .map(str::to_owned)
                    .collect();
                Ok(OrganisePlanItemView {
                    id: r.get(0)?,
                    media_id: r.get(1)?,
                    source_path: r.get(2)?,
                    proposed_dest: r.get(3)?,
                    reason: r.get(4)?,
                    status: r.get(5)?,
                    batch_id: r.get(6)?,
                    thumbnail_path: r.get(7)?,
                    tags,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn update_organise_item(
        &self,
        id: &str,
        status: &str,
        custom_dest: Option<&str>,
    ) -> Result<(), Error> {
        let now = ts(Some(SystemTime::now())).unwrap_or(0);
        if let Some(dest) = custom_dest {
            self.conn.execute(
                "UPDATE organise_plans SET status=?,proposed_dest=?,updated_at=? WHERE id=?",
                params![status, dest.trim(), now, id],
            )?;
        } else {
            self.conn.execute(
                "UPDATE organise_plans SET status=?,updated_at=? WHERE id=?",
                params![status, now, id],
            )?;
        }
        Ok(())
    }

    pub fn approve_all_organise_items(&self) -> Result<(), Error> {
        let now = ts(Some(SystemTime::now())).unwrap_or(0);
        self.conn.execute(
            "UPDATE organise_plans SET status='approved',updated_at=? WHERE status='pending'",
            [now],
        )?;
        Ok(())
    }

    pub fn list_approved_organise_items(
        &self,
    ) -> Result<Vec<(String, String, std::path::PathBuf, std::path::PathBuf)>, Error> {
        let mut stmt = self.conn.prepare(
            "SELECT id,media_id,source_path,proposed_dest FROM organise_plans WHERE status='approved'",
        )?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    std::path::PathBuf::from(r.get::<_, String>(2)?),
                    std::path::PathBuf::from(r.get::<_, String>(3)?),
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// Updates `media_files` paths atomically after physical moves so virtual albums stay valid.
    pub fn record_executed_organise_moves(
        &mut self,
        moved: &[(String, String, String)],
        batch_id: &str,
    ) -> Result<(), Error> {
        if moved.is_empty() {
            return Ok(());
        }
        let now = ts(Some(SystemTime::now())).unwrap_or(0);
        let tx = self.conn.transaction()?;
        {
            let mut info_stmt = tx.prepare(
                "SELECT m.id,m.root_id,m.size_bytes,r.path
                 FROM organise_plans op
                 JOIN media_files m ON m.id=op.media_id
                 JOIN roots r ON r.id=m.root_id
                 WHERE op.id=?",
            )?;
            let mut upd_plan = tx.prepare(
                "UPDATE organise_plans SET status='executed',batch_id=?,updated_at=? WHERE id=?",
            )?;
            let mut upd_media =
                tx.prepare("UPDATE media_files SET path=?,filename=? WHERE id=?")?;
            let mut dec_folder = tx.prepare(
                "UPDATE folders SET file_count=MAX(0,file_count-1),total_bytes=MAX(0,total_bytes-?) WHERE root_id=? AND path=?",
            )?;
            let mut ins_folder = tx.prepare(
                "INSERT INTO folders(root_id,path,file_count,total_bytes)VALUES(?,?,0,0) ON CONFLICT(root_id,path) DO NOTHING",
            )?;
            let mut inc_folder = tx.prepare(
                "UPDATE folders SET file_count=file_count+1,total_bytes=total_bytes+? WHERE root_id=? AND path=?",
            )?;
            for (plan_id, old_path, new_path) in moved {
                let Some((mid, root_id, size_bytes, root_path_str)) = info_stmt
                    .query_row([plan_id], |r| {
                        Ok((
                            r.get::<_, String>(0)?,
                            r.get::<_, String>(1)?,
                            r.get::<_, i64>(2)?,
                            r.get::<_, String>(3)?,
                        ))
                    })
                    .optional()?
                else {
                    continue;
                };
                let fname = Path::new(new_path)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("")
                    .to_owned();
                upd_media.execute(params![new_path, fname, mid])?;
                upd_plan.execute(params![batch_id, now, plan_id])?;
                if let Some(old_parent) = Path::new(old_path).parent() {
                    dec_folder.execute(params![
                        size_bytes,
                        root_id,
                        old_parent.to_string_lossy().as_ref()
                    ])?;
                }
                let root_p = Path::new(&root_path_str);
                let mut cur = Path::new(new_path).parent();
                while let Some(dir) = cur {
                    if !dir.starts_with(root_p) {
                        break;
                    }
                    ins_folder.execute(params![root_id, dir.to_string_lossy().as_ref()])?;
                    if dir == root_p {
                        break;
                    }
                    cur = dir.parent();
                }
                if let Some(new_parent) = Path::new(new_path).parent() {
                    inc_folder.execute(params![
                        size_bytes,
                        root_id,
                        new_parent.to_string_lossy().as_ref()
                    ])?;
                }
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Idempotently updates `media_files.path`, `filename`, and `folders` counts for a single
    /// moved file. Safe to re-run during crash recovery: if `media_files.path` is already
    /// `new_path`, folder counts are not modified again.
    pub fn record_single_organise_move(
        &mut self,
        media_id: &str,
        old_path: &str,
        new_path: &str,
        batch_id: &str,
    ) -> Result<(), Error> {
        let now = ts(Some(SystemTime::now())).unwrap_or(0);
        let tx = self.conn.transaction()?;
        let row: Option<(String, String, i64, String)> = tx
            .query_row(
                "SELECT m.path,m.root_id,m.size_bytes,r.path
                 FROM media_files m
                 JOIN roots r ON r.id=m.root_id
                 WHERE m.id=?",
                [media_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()?;
        if let Some((cur_path, root_id, size_bytes, root_path_str)) = row {
            if cur_path != new_path {
                let fname = Path::new(new_path)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("")
                    .to_owned();
                tx.execute(
                    "UPDATE media_files SET path=?,filename=? WHERE id=?",
                    params![new_path, fname, media_id],
                )?;
                if let Some(old_parent) = Path::new(old_path).parent() {
                    tx.execute(
                        "UPDATE folders SET file_count=MAX(0,file_count-1),total_bytes=MAX(0,total_bytes-?) WHERE root_id=? AND path=?",
                        params![size_bytes, root_id, old_parent.to_string_lossy().as_ref()],
                    )?;
                }
                let root_p = Path::new(&root_path_str);
                let mut cur = Path::new(new_path).parent();
                while let Some(dir) = cur {
                    if !dir.starts_with(root_p) {
                        break;
                    }
                    tx.execute(
                        "INSERT INTO folders(root_id,path,file_count,total_bytes)VALUES(?,?,0,0) ON CONFLICT(root_id,path) DO NOTHING",
                        params![root_id, dir.to_string_lossy().as_ref()],
                    )?;
                    if dir == root_p {
                        break;
                    }
                    cur = dir.parent();
                }
                if let Some(new_parent) = Path::new(new_path).parent() {
                    tx.execute(
                        "UPDATE folders SET file_count=file_count+1,total_bytes=total_bytes+? WHERE root_id=? AND path=?",
                        params![size_bytes, root_id, new_parent.to_string_lossy().as_ref()],
                    )?;
                }
            }
            let updated = tx.execute(
                "UPDATE organise_plans SET status='executed',batch_id=?,updated_at=? WHERE media_id=? AND status IN ('pending','approved','executed')",
                params![batch_id, now, media_id],
            )?;
            if updated == 0 {
                tx.execute(
                    "INSERT INTO organise_plans(id,root_id,media_id,source_path,proposed_dest,reason,status,batch_id,updated_at)
                     VALUES(?,?,?,?,?,'Journaled move','executed',?,?)",
                    params![
                        Uuid::new_v4().to_string(),
                        root_id,
                        media_id,
                        old_path,
                        new_path,
                        batch_id,
                        now
                    ],
                )?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Idempotently restores `media_files.path` and `folders` counts for a single rolled-back move.
    pub fn record_single_organise_rollback(
        &mut self,
        media_id: &str,
        from_path: &str,
        to_path: &str,
    ) -> Result<(), Error> {
        let now = ts(Some(SystemTime::now())).unwrap_or(0);
        let tx = self.conn.transaction()?;
        let row: Option<(String, String, i64, String)> = tx
            .query_row(
                "SELECT m.path,m.root_id,m.size_bytes,r.path
                 FROM media_files m
                 JOIN roots r ON r.id=m.root_id
                 WHERE m.id=?",
                [media_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()?;
        if let Some((cur_path, root_id, size_bytes, root_path_str)) = row {
            if cur_path != to_path {
                let fname = Path::new(to_path)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("")
                    .to_owned();
                tx.execute(
                    "UPDATE media_files SET path=?,filename=? WHERE id=?",
                    params![to_path, fname, media_id],
                )?;
                if let Some(old_parent) = Path::new(from_path).parent() {
                    tx.execute(
                        "UPDATE folders SET file_count=MAX(0,file_count-1),total_bytes=MAX(0,total_bytes-?) WHERE root_id=? AND path=?",
                        params![size_bytes, root_id, old_parent.to_string_lossy().as_ref()],
                    )?;
                }
                let root_p = Path::new(&root_path_str);
                let mut cur = Path::new(to_path).parent();
                while let Some(dir) = cur {
                    if !dir.starts_with(root_p) {
                        break;
                    }
                    tx.execute(
                        "INSERT INTO folders(root_id,path,file_count,total_bytes)VALUES(?,?,0,0) ON CONFLICT(root_id,path) DO NOTHING",
                        params![root_id, dir.to_string_lossy().as_ref()],
                    )?;
                    if dir == root_p {
                        break;
                    }
                    cur = dir.parent();
                }
                if let Some(new_parent) = Path::new(to_path).parent() {
                    tx.execute(
                        "UPDATE folders SET file_count=file_count+1,total_bytes=total_bytes+? WHERE root_id=? AND path=?",
                        params![size_bytes, root_id, new_parent.to_string_lossy().as_ref()],
                    )?;
                }
            }
            tx.execute(
                "UPDATE organise_plans SET status='rolled_back',updated_at=? WHERE media_id=? AND status='executed'",
                params![now, media_id],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn list_organise_batches(&self) -> Result<Vec<OrganiseBatchView>, Error> {
        let mut stmt = self.conn.prepare(
            "SELECT batch_id,COUNT(*),MAX(updated_at)
             FROM organise_plans
             WHERE status='executed' AND batch_id IS NOT NULL
             GROUP BY batch_id
             ORDER BY MAX(updated_at) DESC
             LIMIT 20",
        )?;
        let rows = stmt
            .query_map([], |r| {
                Ok(OrganiseBatchView {
                    batch_id: r.get(0)?,
                    item_count: r.get(1)?,
                    executed_at: r.get(2)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn list_batch_moves_for_rollback(
        &self,
        batch_id: &str,
    ) -> Result<Vec<(String, String, std::path::PathBuf, std::path::PathBuf)>, Error> {
        let mut stmt = self.conn.prepare(
            "SELECT id,media_id,proposed_dest,source_path
             FROM organise_plans
             WHERE batch_id=? AND status='executed'",
        )?;
        let rows = stmt
            .query_map([batch_id], |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    std::path::PathBuf::from(r.get::<_, String>(2)?),
                    std::path::PathBuf::from(r.get::<_, String>(3)?),
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn record_rolled_back_moves(
        &mut self,
        rolled: &[(String, String, String)],
    ) -> Result<(), Error> {
        if rolled.is_empty() {
            return Ok(());
        }
        let now = ts(Some(SystemTime::now())).unwrap_or(0);
        let tx = self.conn.transaction()?;
        {
            let mut upd_plan = tx.prepare(
                "UPDATE organise_plans SET status='rolled_back',updated_at=? WHERE id=?",
            )?;
            let mut upd_media = tx.prepare(
                "UPDATE media_files SET path=?,filename=? WHERE id=(SELECT media_id FROM organise_plans WHERE id=?)",
            )?;
            for (plan_id, _from_path, orig_path) in rolled {
                let fname = Path::new(orig_path)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("")
                    .to_owned();
                upd_media.execute(params![orig_path, fname, plan_id])?;
                upd_plan.execute(params![now, plan_id])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn media_missing_thumbnails(&self) -> Result<Vec<ThumbnailWorkItem>, Error> {
        self.media_missing_thumbnails_prioritized(None, true)
    }

    pub fn media_missing_thumbnails_prioritized(
        &self,
        priority_folder: Option<&str>,
        include_ffmpeg: bool,
    ) -> Result<Vec<ThumbnailWorkItem>, Error> {
        let map_row = |row: &rusqlite::Row<'_>| -> rusqlite::Result<ThumbnailWorkItem> {
            Ok(ThumbnailWorkItem {
                id: row.get(0)?,
                path: std::path::PathBuf::from(row.get::<_, String>(1)?),
                modified_at: row.get(2)?,
                mime_type: row.get(3)?,
            })
        };
        let mime_filter = if include_ffmpeg {
            "(m.mime_type IN ('image/jpeg','image/png','image/webp','image/gif','image/bmp','image/tiff','image/heif') OR m.mime_type LIKE 'video/%')"
        } else if cfg!(windows) {
            "m.mime_type IN ('image/jpeg','image/png','image/webp','image/gif','image/bmp','image/tiff','image/heif')"
        } else {
            "m.mime_type IN ('image/jpeg','image/png','image/webp','image/gif','image/bmp','image/tiff')"
        };
        if let Some(folder) = priority_folder {
            let prefix = folder.trim_end_matches(['\\', '/']);
            let sql = format!(
                "SELECT m.id,m.path,COALESCE(m.modified_at,0),m.mime_type
                 FROM media_files m
                 LEFT JOIN thumbnails t ON t.media_id=m.id
                 WHERE t.media_id IS NULL
                   AND m.indexing_status != 'thumb_failed'
                   AND {mime_filter}
                 ORDER BY CASE WHEN substr(m.path, 1, length(?1)) = ?1 AND substr(m.path, length(?1) + 1, 1) IN ('\\', '/') THEN 0 ELSE 1 END, m.modified_at DESC"
            );
            let mut statement = self.conn.prepare(&sql)?;
            let rows = statement
                .query_map([prefix], map_row)?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        } else {
            let sql = format!(
                "SELECT m.id,m.path,COALESCE(m.modified_at,0),m.mime_type
                 FROM media_files m
                 LEFT JOIN thumbnails t ON t.media_id=m.id
                 WHERE t.media_id IS NULL
                   AND m.indexing_status != 'thumb_failed'
                   AND {mime_filter}
                 ORDER BY m.modified_at DESC"
            );
            let mut statement = self.conn.prepare(&sql)?;
            let rows = statement
                .query_map([], map_row)?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migrates_and_enables_catalogue() {
        let db = tempfile::NamedTempFile::new().unwrap();
        let c = Catalogue::open(db.path()).unwrap();
        assert!(c.roots().unwrap().is_empty());
    }

    #[test]
    fn persists_folders_filters_media_and_removes_root() {
        let db = tempfile::NamedTempFile::new().unwrap();
        let mut c = Catalogue::open(db.path()).unwrap();
        let root = std::path::PathBuf::from("C:/Photos");
        let media = vec![
            ScannedMedia {
                id: Uuid::new_v4(),
                root_path: root.clone(),
                path: root.join("2025/Trip/a.jpg"),
                filename: "a.jpg".into(),
                size_bytes: 100,
                mime_type: "image/jpeg".into(),
                width: Some(10),
                height: Some(10),
                created_at: None,
                modified_at: None,
            },
            ScannedMedia {
                id: Uuid::new_v4(),
                root_path: root.clone(),
                path: root.join("2024/b.png"),
                filename: "b.png".into(),
                size_bytes: 200,
                mime_type: "image/png".into(),
                width: Some(20),
                height: Some(20),
                created_at: None,
                modified_at: None,
            },
        ];
        c.add_scan(&root, &media).unwrap();
        let folders = c.folders().unwrap();
        assert!(folders
            .iter()
            .any(|f| f.path.ends_with("Trip") && f.file_count == 1));
        assert!(folders.iter().any(|f| f.path.ends_with("2025")));
        assert_eq!(c.media().unwrap().len(), 2);
        let trip_folder = folders.iter().find(|f| f.path.ends_with("Trip")).unwrap();
        assert_eq!(c.media_in_folder(Some(&trip_folder.path)).unwrap().len(), 1);

        let root_id = c.roots().unwrap()[0].id.clone();
        c.remove_root(&root_id).unwrap();
        assert!(c.roots().unwrap().is_empty());
        assert!(c.folders().unwrap().is_empty());
        assert!(c.media().unwrap().is_empty());
    }

    #[test]
    fn supports_favourites_ratings_search_and_virtual_albums() {
        let db = tempfile::NamedTempFile::new().unwrap();
        let mut c = Catalogue::open(db.path()).unwrap();
        let root = std::path::PathBuf::from("C:/Photos");
        let id_a = Uuid::new_v4();
        let id_b = Uuid::new_v4();
        c.add_scan(
            &root,
            &[
                ScannedMedia {
                    id: id_a,
                    root_path: root.clone(),
                    path: root.join("sunset.jpg"),
                    filename: "sunset.jpg".into(),
                    size_bytes: 500,
                    mime_type: "image/jpeg".into(),
                    width: None,
                    height: None,
                    created_at: None,
                    modified_at: None,
                },
                ScannedMedia {
                    id: id_b,
                    root_path: root.clone(),
                    path: root.join("receipt.png"),
                    filename: "receipt.png".into(),
                    size_bytes: 100,
                    mime_type: "image/png".into(),
                    width: None,
                    height: None,
                    created_at: None,
                    modified_at: None,
                },
            ],
        )
        .unwrap();

        c.set_favourite(&id_a.to_string(), true).unwrap();
        c.set_rating(&id_a.to_string(), 5).unwrap();
        assert_eq!(c.favourites_count().unwrap(), 1);

        let favs = c
            .media_query(&MediaQuery {
                favourites_only: Some(true),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(favs.len(), 1);
        assert_eq!(favs[0].rating, 5);

        let search_res = c
            .media_query(&MediaQuery {
                search: Some("sun".into()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(search_res.len(), 1);

        let album = c.create_album("Favorites 2025").unwrap();
        c.add_to_album(&album.id, &[id_a.to_string()]).unwrap();
        assert_eq!(c.list_albums().unwrap()[0].item_count, 1);

        let in_album = c
            .media_query(&MediaQuery {
                album_id: Some(album.id.clone()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(in_album.len(), 1);

        c.delete_album(&album.id).unwrap();
        assert!(c.list_albums().unwrap().is_empty());
        // Deleting an album must never delete indexed media records.
        assert_eq!(c.media().unwrap().len(), 2);

        // Keyset cursor pagination + read-only WAL connection
        let ro = Catalogue::open_read_only(db.path()).unwrap();
        let page1 = ro
            .media_query(&MediaQuery {
                limit: Some(1),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(page1.len(), 1);
        let page2 = ro
            .media_query(&MediaQuery {
                cursor_sort_at: Some(page1[0].sort_at),
                cursor_id: Some(page1[0].id.clone()),
                limit: Some(1),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(page2.len(), 1);
        assert_ne!(page1[0].id, page2[0].id);
    }

    #[test]
    fn persists_v6_face_embeddings_prototypes_and_merge_suggestions() {
        let db = tempfile::NamedTempFile::new().unwrap();
        let mut c = Catalogue::open(db.path()).unwrap();
        let root = std::path::PathBuf::from("C:/Photos");
        let id_a = Uuid::new_v4();
        let id_b = Uuid::new_v4();
        let id_u = Uuid::new_v4();
        c.add_scan(
            &root,
            &[
                ScannedMedia {
                    id: id_a,
                    root_path: root.clone(),
                    path: root.join("a.jpg"),
                    filename: "a.jpg".into(),
                    size_bytes: 100,
                    mime_type: "image/jpeg".into(),
                    width: None,
                    height: None,
                    created_at: None,
                    modified_at: None,
                },
                ScannedMedia {
                    id: id_b,
                    root_path: root.clone(),
                    path: root.join("b.jpg"),
                    filename: "b.jpg".into(),
                    size_bytes: 100,
                    mime_type: "image/jpeg".into(),
                    width: None,
                    height: None,
                    created_at: None,
                    modified_at: None,
                },
                ScannedMedia {
                    id: id_u,
                    root_path: root.clone(),
                    path: root.join("u.jpg"),
                    filename: "u.jpg".into(),
                    size_bytes: 100,
                    mime_type: "image/jpeg".into(),
                    width: None,
                    height: None,
                    created_at: None,
                    modified_at: None,
                },
            ],
        )
        .unwrap();

        let mk_rec = |mid: Uuid, emb: Vec<f32>, is_core: bool| FaceDetectionRecord {
            face_id: Uuid::new_v4().to_string(),
            media_id: mid.to_string(),
            bounds_with_crop: "10,10,60,60|C:/cache/face.jpg".into(),
            model_version: "pixel_luma8x8_v1".into(),
            embedding: emb,
            quality_score: if is_core { 0.9 } else { 0.3 },
            is_core,
            yaw_angle: None,
        };

        let clusters = vec![
            FaceClusterRecord {
                faces: vec![mk_rec(id_a, vec![1.0, 0.0], true)],
                prototypes: vec![vec![1.0, 0.0]],
            },
            FaceClusterRecord {
                faces: vec![mk_rec(id_b, vec![0.55, 0.835], true)],
                prototypes: vec![vec![0.55, 0.835]],
            },
        ];
        let unassigned = vec![mk_rec(id_u, vec![0.0, 1.0], false)];
        let suggestions = vec![MergeSuggestionRecord {
            cluster_a: 0,
            cluster_b: 1,
            similarity: 0.55,
        }];

        c.save_face_clustering_result(&clusters, &unassigned, &suggestions)
            .unwrap();
        assert_eq!(c.list_people().unwrap().len(), 2);
        assert_eq!(c.unassigned_face_count().unwrap(), 1);
        let suggs = c.list_merge_suggestions().unwrap();
        assert_eq!(suggs.len(), 1);

        // Rejecting hides from pending without merging
        c.resolve_merge_suggestion(&suggs[0].person_a, &suggs[0].person_b, false)
            .unwrap();
        assert!(c.list_merge_suggestions().unwrap().is_empty());
        assert_eq!(c.list_people().unwrap().len(), 2);

        // Accepting merges cleanly with FK safety
        c.resolve_merge_suggestion(&suggs[0].person_a, &suggs[0].person_b, true)
            .unwrap();
        assert_eq!(c.list_people().unwrap().len(), 1);
        assert_eq!(c.list_people().unwrap()[0].face_count, 2);
    }

    #[test]
    fn incremental_face_append_preserves_existing_people_and_skips_scanned() {
        let db = tempfile::NamedTempFile::new().unwrap();
        let mut c = Catalogue::open(db.path()).unwrap();
        let root = std::path::PathBuf::from("C:/Photos");
        let id_a = Uuid::new_v4();
        let id_b = Uuid::new_v4();
        c.add_scan(
            &root,
            &[
                ScannedMedia {
                    id: id_a,
                    root_path: root.clone(),
                    path: root.join("a.jpg"),
                    filename: "a.jpg".into(),
                    size_bytes: 100,
                    mime_type: "image/jpeg".into(),
                    width: None,
                    height: None,
                    created_at: None,
                    modified_at: None,
                },
                ScannedMedia {
                    id: id_b,
                    root_path: root.clone(),
                    path: root.join("b.jpg"),
                    filename: "b.jpg".into(),
                    size_bytes: 100,
                    mime_type: "image/jpeg".into(),
                    width: None,
                    height: None,
                    created_at: None,
                    modified_at: None,
                },
            ],
        )
        .unwrap();

        let mk_rec = |mid: Uuid, emb: Vec<f32>| FaceDetectionRecord {
            face_id: Uuid::new_v4().to_string(),
            media_id: mid.to_string(),
            bounds_with_crop: "10,10,60,60|C:/cache/face.jpg".into(),
            model_version: "arcface_w600k_r50_v1".into(),
            embedding: emb,
            quality_score: 0.9,
            is_core: true,
            yaw_angle: Some(0.0),
        };

        // Batch 1: scan photo A -> creates 1 person; user renames them "Alice"
        c.append_face_clustering_result(
            &[],
            &[FaceClusterRecord {
                faces: vec![mk_rec(id_a, vec![1.0, 0.0])],
                prototypes: vec![vec![1.0, 0.0]],
            }],
            &[],
            &[],
            &[],
            &[id_a.to_string()],
            "scrfd_buffalo_l",
        )
        .unwrap();
        let pid = c.list_people().unwrap()[0].id.clone();
        c.rename_person(&pid, "Alice").unwrap();

        // Only photo B should remain unscanned for scrfd_buffalo_l
        let unscanned = c.list_unscanned_media_for_faces("scrfd_buffalo_l").unwrap();
        assert_eq!(unscanned.len(), 1);
        assert_eq!(unscanned[0].0, id_b.to_string());

        // Batch 2: attach photo B to Alice -> Alice's name stays intact and face_count becomes 2
        c.append_face_clustering_result(
            &[(pid.clone(), mk_rec(id_b, vec![0.99, 0.14]))],
            &[],
            &[],
            &[],
            &[],
            &[id_b.to_string()],
            "scrfd_buffalo_l",
        )
        .unwrap();
        let people = c.list_people().unwrap();
        assert_eq!(people.len(), 1);
        assert_eq!(people[0].name.as_deref(), Some("Alice"));
        assert_eq!(people[0].face_count, 2);
        assert!(c
            .list_unscanned_media_for_faces("scrfd_buffalo_l")
            .unwrap()
            .is_empty());
    }

    #[test]
    fn list_classification_inputs_skips_categorized_and_keeps_other() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        let mut c = Catalogue::open(&root.join("cat.db")).unwrap();
        let mk = |name: &str| ScannedMedia {
            id: Uuid::new_v4(),
            root_path: root.clone(),
            path: root.join(name),
            filename: name.to_owned(),
            size_bytes: 100,
            mime_type: "image/jpeg".into(),
            width: None,
            height: None,
            created_at: None,
            modified_at: None,
        };
        let done_item = mk("done.jpg");
        let other_item = mk("other.jpg");
        let new_item = mk("new.jpg");
        let (done_id, other_id, new_id) = (
            done_item.id.to_string(),
            other_item.id.to_string(),
            new_item.id.to_string(),
        );
        c.add_scan(&root, &[done_item, other_item, new_item])
            .unwrap();
        c.save_classifications_batch(&[
            photoagent_intelligence::ClassificationResult {
                media_id: done_id.clone(),
                category: "Travel".to_owned(),
                confidence: 0.9,
            },
            photoagent_intelligence::ClassificationResult {
                media_id: other_id.clone(),
                category: "Other".to_owned(),
                confidence: 0.5,
            },
        ])
        .unwrap();

        let pending: Vec<String> = c
            .list_classification_inputs()
            .unwrap()
            .into_iter()
            .map(|i| i.media_id)
            .collect();
        assert!(!pending.contains(&done_id));
        assert!(pending.contains(&other_id));
        assert!(pending.contains(&new_id));
    }

    #[test]
    fn streaming_scan_preserves_annotations_and_skips_prune_when_cancelled() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        let mut c = Catalogue::open(&root.join("cat.db")).unwrap();
        let mk = |name: &str| ScannedMedia {
            id: Uuid::new_v4(),
            root_path: root.clone(),
            path: root.join(name),
            filename: name.to_owned(),
            size_bytes: 100,
            mime_type: "image/jpeg".into(),
            width: None,
            height: None,
            created_at: None,
            modified_at: None,
        };
        let a = mk("a.jpg");
        let b = mk("b.jpg");
        let a_id = a.id.to_string();
        let b_path = b.path.to_string_lossy().into_owned();
        c.add_scan(&root, &[a, b]).unwrap();
        c.set_favourite(&a_id, true).unwrap();
        c.save_ai_tags_batch(&[(a_id.clone(), vec!["Travel".into()])])
            .unwrap();

        // Streaming batch of only b.jpg (simulating interrupted scan before a.jpg is seen)
        let root_id = c.ensure_root(&root).unwrap();
        let sid = c.start_scan_session(&root_id).unwrap();
        c.add_scan_batch(&root, &[mk("b.jpg")]).unwrap();
        c.finish_scan_session(&sid, "cancelled").unwrap();
        // Because cancelled, reconcile_root_after_scan is NOT called -> a.jpg & its favourite/tags survive.
        let all = c.media().unwrap();
        assert_eq!(all.len(), 2);
        assert!(all.iter().find(|m| m.id == a_id).unwrap().is_favourite);

        // Full completion with only b.jpg seen prunes missing a.jpg cleanly.
        let mut seen = std::collections::HashSet::new();
        seen.insert(b_path);
        c.reconcile_root_after_scan(&root, &seen).unwrap();
        assert_eq!(c.media().unwrap().len(), 1);
    }

    #[test]
    fn keyset_pagination_matches_unpaginated_across_all_sort_orders() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        let mut c = Catalogue::open(&root.join("cat.db")).unwrap();
        let items = vec![
            ("Alpha.jpg", 100_i64, "image/jpeg", Some(1000_i64)),
            ("alpha.jpg", 100, "image/jpeg", Some(1000)),
            ("bravo.png", 500, "image/png", None),
            ("Charlie.mp4", 500, "video/mp4", Some(2000)),
            ("delta.jpg", 200, "image/jpeg", None),
            ("echo.png", 300, "image/png", Some(1000)),
            ("foxtrot.jpg", 100, "image/jpeg", Some(500)),
        ];
        let scanned: Vec<ScannedMedia> = items
            .into_iter()
            .map(|(name, size, mime, mtime)| ScannedMedia {
                id: Uuid::new_v4(),
                root_path: root.clone(),
                path: root.join(name),
                filename: name.to_owned(),
                size_bytes: size,
                mime_type: mime.to_owned(),
                width: None,
                height: None,
                created_at: None,
                modified_at: mtime.map(|s| UNIX_EPOCH + std::time::Duration::from_secs(s as u64)),
            })
            .collect();
        c.add_scan(&root, &scanned).unwrap();

        for sort_by in ["date_desc", "date_asc", "name_asc", "size_desc", "type_asc"] {
            let full: Vec<String> = c
                .media_query(&MediaQuery {
                    sort_by: Some(sort_by.to_owned()),
                    limit: Some(100),
                    ..Default::default()
                })
                .unwrap()
                .into_iter()
                .map(|m| m.id)
                .collect();
            assert_eq!(full.len(), 7);

            let mut paged = Vec::new();
            let mut cursor_sort_at = None;
            let mut cursor_str = None;
            let mut cursor_str2 = None;
            let mut cursor_id = None;
            loop {
                let page = c
                    .media_query(&MediaQuery {
                        sort_by: Some(sort_by.to_owned()),
                        cursor_sort_at,
                        cursor_str: cursor_str.clone(),
                        cursor_str2: cursor_str2.clone(),
                        cursor_id: cursor_id.clone(),
                        limit: Some(2),
                        ..Default::default()
                    })
                    .unwrap();
                if page.is_empty() {
                    break;
                }
                let last = page.last().unwrap();
                let last_id = last.id.clone();
                let last_sort_at = last.sort_at;
                let last_size_bytes = last.size_bytes;
                let last_filename = last.filename.clone();
                let last_mime_type = last.mime_type.clone();
                for m in page {
                    paged.push(m.id);
                }
                cursor_id = Some(last_id);
                match sort_by {
                    "date_desc" | "date_asc" => cursor_sort_at = Some(last_sort_at),
                    "size_desc" => cursor_sort_at = Some(last_size_bytes),
                    "name_asc" => cursor_str = Some(last_filename),
                    "type_asc" => {
                        cursor_str = Some(last_mime_type);
                        cursor_str2 = Some(last_filename);
                    }
                    _ => {}
                }
            }
            assert_eq!(paged, full, "mismatch on sort_by={sort_by}");
        }
    }

    #[test]
    fn selection_descriptor_executes_bulk_album_ops_in_sqlite_with_exclusions() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        let mut c = Catalogue::open(&root.join("cat.db")).unwrap();
        let mk = |name: &str, mime: &str| ScannedMedia {
            id: Uuid::new_v4(),
            root_path: root.clone(),
            path: root.join(name),
            filename: name.to_owned(),
            size_bytes: 100,
            mime_type: mime.to_owned(),
            width: None,
            height: None,
            created_at: None,
            modified_at: None,
        };
        let a = mk("a.jpg", "image/jpeg");
        let b = mk("b.jpg", "image/jpeg");
        let v = mk("c.mp4", "video/mp4");
        let (a_id, b_id, v_id) = (a.id.to_string(), b.id.to_string(), v.id.to_string());
        c.add_scan(&root, &[a, b, v]).unwrap();
        let album = c.create_album("PicsOnly").unwrap();

        let added = c
            .add_selection_to_album(
                &album.id,
                &SelectionDescriptor::AllMatching {
                    query: MediaQuery {
                        media_kind: Some("image".into()),
                        ..Default::default()
                    },
                    excluded_ids: vec![b_id.clone()],
                },
            )
            .unwrap();
        assert_eq!(added, 1);
        let in_album: Vec<String> = c
            .media_query(&MediaQuery {
                album_id: Some(album.id.clone()),
                ..Default::default()
            })
            .unwrap()
            .into_iter()
            .map(|m| m.id)
            .collect();
        assert_eq!(in_album, vec![a_id.clone()]);
        assert!(!in_album.contains(&v_id));

        let removed = c
            .remove_selection_from_album(
                &album.id,
                &SelectionDescriptor::AllMatching {
                    query: MediaQuery {
                        album_id: Some(album.id.clone()),
                        ..Default::default()
                    },
                    excluded_ids: vec![],
                },
            )
            .unwrap();
        assert_eq!(removed, 1);
        assert!(c
            .media_query(&MediaQuery {
                album_id: Some(album.id),
                ..Default::default()
            })
            .unwrap()
            .is_empty());
    }

    #[test]
    fn stream_organise_inputs_enriches_metadata_without_join_multiplication_or_fabricated_nulls() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        let mut c = Catalogue::open(&root.join("cat.db")).unwrap();
        let p1 = root.join("enriched.jpg");
        let p2 = root.join("minimal.jpg");
        std::fs::write(&p1, b"abc").unwrap();
        std::fs::write(&p2, b"xy").unwrap();
        let s1 = ScannedMedia {
            id: Uuid::new_v4(),
            root_path: root.clone(),
            path: p1.clone(),
            filename: "enriched.jpg".into(),
            size_bytes: 3,
            mime_type: "image/jpeg".into(),
            width: Some(100),
            height: Some(100),
            created_at: None,
            modified_at: None,
        };
        let s2 = ScannedMedia {
            id: Uuid::new_v4(),
            root_path: root.clone(),
            path: p2.clone(),
            filename: "minimal.jpg".into(),
            size_bytes: 2,
            mime_type: "image/jpeg".into(),
            width: None,
            height: None,
            created_at: None,
            modified_at: None,
        };
        let m1 = s1.id.to_string();
        let m2 = s2.id.to_string();
        c.add_scan(&root, &[s1, s2]).unwrap();

        // Populate multiple 1:N relations + metadata on m1 to verify no row multiplication.
        c.conn
            .execute_batch(&format!(
                "INSERT INTO media_metadata(media_id,capture_at,gps_lat,gps_lon) VALUES('{m1}',1700000123,19.99,73.79)
                 ON CONFLICT(media_id) DO UPDATE SET capture_at=excluded.capture_at,gps_lat=excluded.gps_lat,gps_lon=excluded.gps_lon;
                 INSERT INTO classifications(id,media_id,category,confidence) VALUES('c1','{m1}','Travel',0.91),('c2','{m1}','Nature',0.40);
                 INSERT INTO tags(id,name) VALUES('t1','Beach'),('t2','Sunset');
                 INSERT INTO media_tags(media_id,tag_id) VALUES('{m1}','t1'),('{m1}','t2');
                 INSERT INTO people(id,name) VALUES('p1','Alice'),('p2',NULL);
                 INSERT INTO face_detections(id,media_id,person_id,bounds) VALUES('f1','{m1}','p1','{{}}'),('f2','{m1}','p2','{{}}');
                 INSERT INTO duplicate_groups(id,kind) VALUES('dg1','exact');
                 INSERT INTO duplicate_group_items(group_id,media_id) VALUES('dg1','{m1}');
                 INSERT INTO ocr_text(media_id,text,updated_at) VALUES('{m1}','Flight Ticket',1700000000);"
            ))
            .unwrap();

        // Stream with batch_size = 1 to verify keyset batching across multiple batches.
        let mut collected = Vec::new();
        let mut batch_count = 0usize;
        c.stream_organise_inputs(None, 1, |b| {
            batch_count += 1;
            collected.extend(b);
            Ok(())
        })
        .unwrap();

        assert_eq!(batch_count, 2);
        assert_eq!(collected.len(), 2);

        let e1 = collected.iter().find(|i| i.media_id == m1).unwrap();
        assert_eq!(e1.size_bytes, 3);
        assert_eq!(e1.category.as_deref(), Some("Travel"));
        assert!((e1.confidence.unwrap() - 0.91).abs() < 1e-5);
        assert_eq!(e1.gps_lat, Some(19.99));
        assert_eq!(e1.gps_lon, Some(73.79));
        assert_eq!(e1.ocr_text.as_deref(), Some("Flight Ticket"));
        assert_eq!(e1.duplicate_group_id.as_deref(), Some("dg1"));
        assert_eq!(e1.tags, vec!["Beach", "Sunset"]);
        assert_eq!(e1.face_cluster_ids, vec!["p1", "p2"]);
        assert_eq!(e1.person_names, vec!["Alice"]);

        // Missing metadata on m2 must stay None (never fabricated).
        let e2 = collected.iter().find(|i| i.media_id == m2).unwrap();
        assert_eq!(e2.size_bytes, 2);
        assert_eq!(e2.capture_at, None);
        assert_eq!(e2.gps_lat, None);
        assert_eq!(e2.gps_lon, None);
        assert_eq!(e2.category, None);
        assert_eq!(e2.confidence, None);
        assert_eq!(e2.ocr_text, None);
        assert_eq!(e2.duplicate_group_id, None);
        assert!(e2.tags.is_empty());
        assert!(e2.face_cluster_ids.is_empty());
    }

    #[test]
    fn journal_crash_recovery_preserves_albums_tags_flags_and_sha256_then_rolls_back() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("lib");
        let jdir = dir.path().join("journals");
        std::fs::create_dir_all(root.join("DCIM")).unwrap();
        let p1 = root.join("DCIM/one.jpg");
        let p2 = root.join("DCIM/two.jpg");
        std::fs::write(&p1, b"img-one-bytes").unwrap();
        std::fs::write(&p2, b"img-two-bytes").unwrap();

        let mut c = Catalogue::open(&dir.path().join("cat.db")).unwrap();
        let s1 = ScannedMedia {
            id: Uuid::new_v4(),
            root_path: root.clone(),
            path: p1.clone(),
            filename: "one.jpg".into(),
            size_bytes: 13,
            mime_type: "image/jpeg".into(),
            width: None,
            height: None,
            created_at: None,
            modified_at: None,
        };
        let s2 = ScannedMedia {
            id: Uuid::new_v4(),
            root_path: root.clone(),
            path: p2.clone(),
            filename: "two.jpg".into(),
            size_bytes: 13,
            mime_type: "image/jpeg".into(),
            width: None,
            height: None,
            created_at: None,
            modified_at: None,
        };
        let id1 = s1.id.to_string();
        let id2 = s2.id.to_string();
        c.add_scan(&root, &[s1, s2]).unwrap();

        let album = c.create_album("Keep").unwrap();
        c.add_to_album(&album.id, &[id1.clone(), id2.clone()])
            .unwrap();
        c.set_favourite(&id1, true).unwrap();
        c.set_rating(&id1, 5).unwrap();
        c.conn
            .execute_batch(&format!(
                "INSERT INTO classifications(id,media_id,category,confidence) VALUES('c1','{id1}','Travel',0.9),('c2','{id2}','Travel',0.9);
                 INSERT INTO tags(id,name) VALUES('t1','Trip');
                 INSERT INTO media_tags(media_id,tag_id) VALUES('{id1}','t1'),('{id2}','t1');"
            ))
            .unwrap();

        let h1 = photoagent_filesystem::sha256_file(&p1).unwrap();
        let h2 = photoagent_filesystem::sha256_file(&p2).unwrap();

        let inputs = c.list_organise_inputs(None).unwrap();
        let cfg = photoagent_organiser::OrganiseConfig {
            strategy: photoagent_organiser::OrganisationStrategy::CategoryFirst,
            ..Default::default()
        };
        let tree = photoagent_organiser::generate_folder_tree(
            "p1",
            &inputs[0].root_id,
            &inputs,
            &cfg,
            None,
        );
        let plan = photoagent_organiser::build_immutable_plan(&tree, &inputs, &root, &cfg);
        assert_eq!(plan.moves.len(), 2);

        // Crash right after FilesystemCommitted on the 2nd move (before SQLite commit for move 2).
        let cancel = std::sync::atomic::AtomicBool::new(false);
        let second_id = plan.moves[1].media_id.clone();
        let crash_res = photoagent_organiser::execute_plan_with_journal(
            &plan,
            &jdir,
            &cancel,
            |mid, old_p, new_p, bid| {
                c.record_single_organise_move(mid, old_p, new_p, bid)
                    .map_err(|e| e.to_string())
            },
            Some(|mid: &str, st: photoagent_organiser::MoveState| {
                if mid == second_id && st == photoagent_organiser::MoveState::FilesystemCommitted {
                    return Err("INJECTED_CRASH:FilesystemCommitted".into());
                }
                Ok(())
            }),
        );
        assert!(crash_res.is_err());

        let jpath = std::fs::read_dir(&jdir)
            .unwrap()
            .filter_map(Result::ok)
            .map(|e| e.path())
            .next()
            .unwrap();
        let rec = photoagent_organiser::recover_journal(&jpath, |mid, old_p, new_p, bid| {
            c.record_single_organise_move(mid, old_p, new_p, bid)
                .map_err(|e| e.to_string())
        })
        .unwrap();
        assert!(rec.errors.is_empty());

        // Verify both media IDs point to existing SHA-256-verified files and keep album/tags/flags.
        let rows = c
            .media_query(&MediaQuery {
                album_id: Some(album.id.clone()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(rows.len(), 2);
        for row in &rows {
            let actual = photoagent_filesystem::sha256_file(Path::new(&row.path)).unwrap();
            let expected = if row.id == id1 { &h1 } else { &h2 };
            assert_eq!(&actual, expected);
        }
        let d1 = c.media_detail(&id1).unwrap().unwrap();
        assert!(d1.is_favourite);
        assert_eq!(d1.rating, 5);
        assert_eq!(d1.tags, vec!["Trip"]);

        // Rollback restores original DCIM paths & hashes.
        let rb = photoagent_organiser::rollback_journal(&jpath, |mid, from_p, to_p| {
            c.record_single_organise_rollback(mid, from_p, to_p)
                .map_err(|e| e.to_string())
        })
        .unwrap();
        assert!(rb.errors.is_empty());
        assert_eq!(
            c.media_detail(&id1).unwrap().unwrap().path,
            p1.to_string_lossy()
        );
        assert_eq!(
            c.media_detail(&id2).unwrap().unwrap().path,
            p2.to_string_lossy()
        );
        assert_eq!(photoagent_filesystem::sha256_file(&p1).unwrap(), h1);
        assert_eq!(photoagent_filesystem::sha256_file(&p2).unwrap(), h2);
    }

    #[test]
    fn geotagged_only_and_hidden_filters_and_selection_hide() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        let mut c = Catalogue::open(&root.join("cat.db")).unwrap();
        let mk = |name: &str| ScannedMedia {
            id: Uuid::new_v4(),
            root_path: root.clone(),
            path: root.join(name),
            filename: name.to_owned(),
            size_bytes: 100,
            mime_type: "image/jpeg".into(),
            width: None,
            height: None,
            created_at: None,
            modified_at: None,
        };
        let geo = mk("geo.jpg");
        let plain = mk("plain.jpg");
        let (geo_id, plain_id) = (geo.id.to_string(), plain.id.to_string());
        c.add_scan(&root, &[geo, plain]).unwrap();
        c.update_exif_metadata(
            &geo_id,
            None,
            None,
            None,
            None,
            None,
            None,
            Some(19.0),
            Some(72.8),
        )
        .unwrap();

        let geo_res = c
            .media_query(&MediaQuery {
                geotagged_only: Some(true),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(geo_res.len(), 1);
        assert_eq!(geo_res[0].id, geo_id);

        // Hide plain.jpg via SelectionDescriptor
        let hidden = c
            .set_hidden_selection(
                &SelectionDescriptor::Explicit {
                    ids: vec![plain_id.clone()],
                },
                true,
            )
            .unwrap();
        assert_eq!(hidden, 1);
        assert_eq!(c.hidden_count().unwrap(), 1);

        // Default query excludes hidden items
        let visible = c.media_query(&MediaQuery::default()).unwrap();
        assert_eq!(visible.len(), 1);
        assert_eq!(visible[0].id, geo_id);

        // hidden_only returns only hidden items
        let only_hidden = c
            .media_query(&MediaQuery {
                hidden_only: Some(true),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(only_hidden.len(), 1);
        assert_eq!(only_hidden[0].id, plain_id);
        assert!(only_hidden[0].is_hidden);
    }

    #[test]
    fn persists_and_batch_applies_non_destructive_edits() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        let mut c = Catalogue::open(&root.join("cat.db")).unwrap();
        let mk = |name: &str, mime: &str| ScannedMedia {
            id: Uuid::new_v4(),
            root_path: root.clone(),
            path: root.join(name),
            filename: name.to_owned(),
            size_bytes: 100,
            mime_type: mime.to_owned(),
            width: None,
            height: None,
            created_at: None,
            modified_at: None,
        };
        let img = mk("a.jpg", "image/jpeg");
        let vid = mk("v.mp4", "video/mp4");
        let (img_id, vid_id) = (img.id.to_string(), vid.id.to_string());
        c.add_scan(&root, &[img, vid]).unwrap();

        let rec = c
            .upsert_media_edit(&img_id, 1, "fp1", "{\"brightness\":0.2}")
            .unwrap();
        assert_eq!(rec.schema_version, 1);
        assert_eq!(
            c.get_media_edit(&img_id).unwrap().unwrap().edit_json,
            "{\"brightness\":0.2}"
        );

        c.delete_media_edit(&img_id).unwrap();
        assert!(c.get_media_edit(&img_id).unwrap().is_none());

        // Batch apply skips videos
        let applied = c
            .batch_apply_media_edit(
                &SelectionDescriptor::AllMatching {
                    query: MediaQuery::default(),
                    excluded_ids: vec![],
                },
                1,
                "{\"auto_contrast\":true}",
            )
            .unwrap();
        assert_eq!(applied, 1);
        assert!(c.get_media_edit(&img_id).unwrap().is_some());
        assert!(c.get_media_edit(&vid_id).unwrap().is_none());

        // Persistent revision history + undo/restore across restart
        let r1 = c
            .upsert_media_edit(&img_id, 1, "fp1", "{\"brightness\":0.1}")
            .unwrap();
        let r2 = c
            .upsert_media_edit(&img_id, 1, "fp1", "{\"brightness\":0.4}")
            .unwrap();
        assert_ne!(r1.current_revision_id, r2.current_revision_id);
        let revs = c.list_edit_revisions(&img_id).unwrap();
        assert!(revs.len() >= 2);
        let undone = c.undo_media_edit(&img_id).unwrap().unwrap();
        assert_eq!(undone.edit_json, "{\"brightness\":0.1}");
        let restored = c
            .restore_edit_revision(&img_id, &r2.current_revision_id.unwrap())
            .unwrap()
            .unwrap();
        assert_eq!(restored.edit_json, "{\"brightness\":0.4}");
    }

    #[test]
    fn persists_clip_embeddings_semantic_search_and_smart_albums() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        let mut c = Catalogue::open(&root.join("cat.db")).unwrap();
        let mk = |name: &str| ScannedMedia {
            id: Uuid::new_v4(),
            root_path: root.clone(),
            path: root.join(name),
            filename: name.to_owned(),
            size_bytes: 100,
            mime_type: "image/jpeg".to_owned(),
            width: None,
            height: None,
            created_at: None,
            modified_at: None,
        };
        let m1 = mk("beach.jpg");
        let m2 = mk("receipt.jpg");
        let (id1, id2) = (m1.id.to_string(), m2.id.to_string());
        c.add_scan(&root, &[m1, m2]).unwrap();

        c.upsert_media_embeddings(
            "clip-vit-b32",
            &[
                (id1.clone(), vec![1.0, 0.0, 0.0, 0.0]),
                (id2.clone(), vec![0.0, 1.0, 0.0, 0.0]),
            ],
        )
        .unwrap();

        let hits = c
            .semantic_search("clip-vit-b32", &[0.9, 0.1, 0.0, 0.0], 10, 0.5)
            .unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].media.id, id1);
        assert!(hits[0].score > 0.85);

        let sa = c
            .create_smart_album(
                "Recent JPEGs",
                &MediaQuery {
                    media_kind: Some("image".to_owned()),
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(c.list_smart_albums().unwrap().len(), 1);
        c.delete_smart_album(&sa.id).unwrap();
        assert!(c.list_smart_albums().unwrap().is_empty());
    }

    #[test]
    fn persists_video_metadata_across_v14_migration() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        let mut c = Catalogue::open(&root.join("cat.db")).unwrap();
        let vid = ScannedMedia {
            id: Uuid::new_v4(),
            root_path: root.clone(),
            path: root.join("clip.mp4"),
            filename: "clip.mp4".to_owned(),
            size_bytes: 2048,
            mime_type: "video/mp4".to_owned(),
            width: None,
            height: None,
            created_at: None,
            modified_at: None,
        };
        let vid_id = vid.id.to_string();
        c.add_scan(&root, &[vid]).unwrap();
        c.update_video_metadata(
            &vid_id,
            Some(14_250),
            Some(1920),
            Some(1080),
            Some("H.264"),
            Some("AAC"),
            Some(29.97),
            Some(1_700_000_500),
            Some(19.076),
            Some(72.8777),
        )
        .unwrap();

        let detail = c.media_detail(&vid_id).unwrap().unwrap();
        assert_eq!(detail.duration_ms, Some(14_250));
        assert_eq!(detail.width, Some(1920));
        assert_eq!(detail.height, Some(1080));
        assert_eq!(detail.video_codec.as_deref(), Some("H.264"));
        assert_eq!(detail.audio_codec.as_deref(), Some("AAC"));
        assert_eq!(detail.fps, Some(29.97));
        assert_eq!(detail.capture_at, Some(1_700_000_500));

        let rows = c.media().unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].duration_ms, Some(14_250));
    }

    #[test]
    fn reattaches_externally_moved_file_and_relocates_root_preserving_albums_and_edits() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("lib1");
        std::fs::create_dir_all(&root).unwrap();
        let orig_path = root.join("photo.jpg");
        std::fs::write(&orig_path, b"unique-photo-bytes-12345").unwrap();
        let orig_sha = photoagent_filesystem::sha256_file(&orig_path).unwrap();

        let mut c = Catalogue::open(&dir.path().join("cat.db")).unwrap();
        let m_orig = ScannedMedia {
            id: Uuid::new_v5(&Uuid::NAMESPACE_URL, orig_path.to_string_lossy().as_bytes()),
            root_path: root.clone(),
            path: orig_path.clone(),
            filename: "photo.jpg".to_owned(),
            size_bytes: 24,
            mime_type: "image/jpeg".to_owned(),
            width: Some(100),
            height: Some(100),
            created_at: None,
            modified_at: None,
        };
        let orig_id = m_orig.id.to_string();
        c.add_scan(&root, &[m_orig]).unwrap();
        c.conn
            .execute(
                "INSERT INTO media_metadata(media_id,sha256)VALUES(?,?) ON CONFLICT(media_id) DO UPDATE SET sha256=excluded.sha256",
                params![orig_id, orig_sha],
            )
            .unwrap();

        let album = c.create_album("Trip").unwrap();
        c.add_to_album(&album.id, &[orig_id.clone()]).unwrap();
        c.upsert_media_edit(&orig_id, 1, "fp1", "{\"brightness\":0.25}")
            .unwrap();

        // Simulate external move/rename in Explorer
        let moved_dir = root.join("sub");
        std::fs::create_dir_all(&moved_dir).unwrap();
        let moved_path = moved_dir.join("renamed.jpg");
        std::fs::rename(&orig_path, &moved_path).unwrap();

        let m_moved = ScannedMedia {
            id: Uuid::new_v5(
                &Uuid::NAMESPACE_URL,
                moved_path.to_string_lossy().as_bytes(),
            ),
            root_path: root.clone(),
            path: moved_path.clone(),
            filename: "renamed.jpg".to_owned(),
            size_bytes: 24,
            mime_type: "image/jpeg".to_owned(),
            width: None,
            height: None,
            created_at: None,
            modified_at: None,
        };
        c.add_scan_batch(&root, &[m_moved]).unwrap();
        let mut seen = std::collections::HashSet::new();
        seen.insert(moved_path.to_string_lossy().into_owned());
        c.reconcile_root_after_scan(&root, &seen).unwrap();

        // Original media ID, album, and edit history survived!
        let detail = c.media_detail(&orig_id).unwrap().unwrap();
        assert_eq!(detail.filename, "renamed.jpg");
        assert_eq!(detail.path, moved_path.to_string_lossy());
        assert_eq!(detail.album_ids, vec![album.id]);
        assert!(c.get_media_edit(&orig_id).unwrap().is_some());

        // Per-root watch toggle + root relocation
        let root_id = c.roots().unwrap()[0].id.clone();
        assert!(c.roots().unwrap()[0].watch_enabled);
        c.set_root_watch_enabled(&root_id, false).unwrap();
        assert!(!c.roots().unwrap()[0].watch_enabled);

        let root2 = dir.path().join("lib2");
        let moved_count = c.relocate_root(&root_id, &root2).unwrap();
        assert_eq!(moved_count, 1);
        assert_eq!(c.roots().unwrap()[0].path, root2.to_string_lossy());
        assert!(c
            .media_detail(&orig_id)
            .unwrap()
            .unwrap()
            .path
            .starts_with(&root2.to_string_lossy().into_owned()));
    }
}
