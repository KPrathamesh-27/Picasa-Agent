#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod coordinator;

use notify::{EventKind, RecursiveMode, Watcher};
use photoagent_backup_engine::{
    build_plan, execute_plan, BackupControl, BackupPlanSummary, BackupRunResult, ExportLayout,
    VerifyMode,
};
use photoagent_catalogue::{
    AlbumView, BackupProfileView, BackupRunView, Catalogue, CategoryCount, DuplicateGroupView,
    FaceClusterRecord, FaceDetectionRecord, FolderView, MediaDetail, MediaQuery, MediaView,
    MergeSuggestionRecord, MergeSuggestionView, OrganiseBatchView, OrganisePlanItemView,
    PersonView, RootView, SelectionDescriptor, ThumbnailRecord,
};
use photoagent_organiser::{
    analyse_library, apply_tree_mutation, build_immutable_plan, build_organise_plan,
    execute_file_moves, execute_plan_with_journal, generate_folder_tree, recover_journal,
    rollback_journal, ExecuteMovesResult, FolderNodeStats, ImmutableOrganisationPlan,
    JournalExecutionResult, LibraryAnalysisReport, OrganiseConfig, OrganisePlanSummary,
    ProposedFolderTree, TreeMutationOp,
};
use rayon::prelude::*;
use serde::Serialize;
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};
use tauri::{Emitter, Manager, State};
use tracing_subscriber::{fmt, layer::SubscriberExt, util::SubscriberInitExt, EnvFilter};
struct AppState {
    catalogue: Arc<Mutex<Catalogue>>,
    read_catalogue: Arc<Mutex<Catalogue>>,
    read_pool: Vec<Arc<Mutex<Catalogue>>>,
    read_pool_rr: AtomicUsize,
    thumb_cache: PathBuf,
    app_data_dir: PathBuf,
    log_dir: PathBuf,
    cancel_scan: Arc<AtomicBool>,
    thumb_running: Arc<AtomicBool>,
    watcher: Arc<Mutex<Option<notify::RecommendedWatcher>>>,
    watched_roots: Arc<Mutex<Vec<PathBuf>>>,
    watcher_paused: Arc<AtomicBool>,
    intel_cancels: Arc<Mutex<HashMap<String, Arc<AtomicBool>>>>,
    thumb_priority: Arc<Mutex<std::collections::VecDeque<String>>>,
    thumb_l1: Arc<photoagent_thumbnails::ThumbnailCacheL1>,
    backup_control: Arc<Mutex<Option<Arc<BackupControl>>>>,
    coordinator: Arc<coordinator::ResourceCoordinator>,
    supervisor: Arc<coordinator::BackgroundTaskSupervisor>,
    model_registry: Arc<coordinator::ModelSessionRegistry>,
    _log_guard: tracing_appender::non_blocking::WorkerGuard,
}

impl AppState {
    fn read_conn(&self) -> &Arc<Mutex<Catalogue>> {
        if self.read_pool.is_empty() {
            return &self.read_catalogue;
        }
        let idx = self.read_pool_rr.fetch_add(1, Ordering::Relaxed) % self.read_pool.len();
        &self.read_pool[idx]
    }
}
fn intel_cancel_flag(
    map: &Arc<Mutex<HashMap<String, Arc<AtomicBool>>>>,
    task: &str,
    reset: bool,
) -> Arc<AtomicBool> {
    let mut guard = map.lock().unwrap_or_else(|e| e.into_inner());
    let flag = guard
        .entry(task.to_owned())
        .or_insert_with(|| Arc::new(AtomicBool::new(false)));
    if reset {
        flag.store(false, Ordering::Release);
    }
    Arc::clone(flag)
}
#[tauri::command]
fn cancel_intelligence_task(task: String, state: State<'_, AppState>) {
    let flag = intel_cancel_flag(&state.intel_cancels, &task, false);
    flag.store(true, Ordering::Release);
}
#[tauri::command]
fn prioritize_thumbnails(media_ids: Vec<String>, state: State<'_, AppState>) {
    state.thumb_l1.advance_generation();
    if let Ok(mut q) = state.thumb_priority.lock() {
        for id in media_ids.into_iter().rev() {
            if !q.contains(&id) {
                q.push_front(id);
            }
        }
        while q.len() > 256 {
            q.pop_back();
        }
    }
}

#[tauri::command]
fn set_hidden_selection(
    selection: SelectionDescriptor,
    is_hidden: bool,
    state: State<'_, AppState>,
) -> Result<usize, String> {
    state
        .catalogue
        .lock()
        .map_err(|e| e.to_string())?
        .set_hidden_selection(&selection, is_hidden)
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn get_hidden_count(state: State<'_, AppState>) -> Result<i64, String> {
    state
        .read_conn()
        .lock()
        .map_err(|e| e.to_string())?
        .hidden_count()
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn get_thumbnail_metrics(state: State<'_, AppState>) -> photoagent_thumbnails::ThumbnailMetrics {
    state.thumb_l1.metrics()
}

#[tauri::command]
fn set_thumbnail_fast_scroll(active: bool, state: State<'_, AppState>) {
    state.thumb_l1.set_fast_scroll(active);
}
struct WatcherPauseGuard(Arc<AtomicBool>);
impl Drop for WatcherPauseGuard {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}
#[derive(Serialize)]
struct ScanOutcome {
    files_indexed: usize,
    failures: Vec<String>,
    cancelled: bool,
    elapsed_ms: u64,
    files_per_sec: f64,
}
#[derive(Serialize, Clone)]
struct ThumbnailUpdate {
    id: String,
    thumbnail_path: String,
}
fn generate_media_thumbnail(
    source: &Path,
    mime_type: &str,
    cache: &Path,
    file_id: &str,
    modified_at: i64,
) -> Result<photoagent_thumbnails::Thumbnail, photoagent_thumbnails::ThumbnailError> {
    if mime_type.starts_with("video/") {
        photoagent_thumbnails::generate_video(source, cache, file_id, modified_at)
    } else {
        photoagent_thumbnails::generate(source, cache, file_id, modified_at)
    }
}
#[tauri::command]
fn list_roots(state: State<'_, AppState>) -> Result<Vec<RootView>, String> {
    state
        .read_conn()
        .lock()
        .map_err(|e| e.to_string())?
        .roots()
        .map_err(|e| e.to_string())
}
#[tauri::command]
fn list_folders(state: State<'_, AppState>) -> Result<Vec<FolderView>, String> {
    state
        .read_conn()
        .lock()
        .map_err(|e| e.to_string())?
        .folders()
        .map_err(|e| e.to_string())
}
#[tauri::command]
fn list_media(
    folder_path: Option<String>,
    limit: Option<i64>,
    offset: Option<i64>,
    state: State<'_, AppState>,
) -> Result<Vec<MediaView>, String> {
    state
        .read_conn()
        .lock()
        .map_err(|e| e.to_string())?
        .media_page(
            folder_path.as_deref(),
            limit.unwrap_or(5_000),
            offset.unwrap_or(0),
        )
        .map_err(|e| e.to_string())
}
#[tauri::command]
fn query_media(query: MediaQuery, state: State<'_, AppState>) -> Result<Vec<MediaView>, String> {
    state
        .read_conn()
        .lock()
        .map_err(|e| e.to_string())?
        .media_query(&query)
        .map_err(|e| e.to_string())
}
#[tauri::command]
fn get_media_details(media_id: String, state: State<'_, AppState>) -> Result<MediaDetail, String> {
    let existing = state
        .read_conn()
        .lock()
        .map_err(|e| e.to_string())?
        .media_detail(&media_id)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "Media not found".to_string())?;

    if existing.mime_type.starts_with("video/") {
        if existing.duration_ms.is_none() || existing.video_codec.is_none() {
            let vmeta = photoagent_metadata::extract_video_metadata(Path::new(&existing.path));
            if vmeta.duration_ms.is_some()
                || vmeta.width.is_some()
                || vmeta.video_codec.is_some()
                || vmeta.audio_codec.is_some()
                || vmeta.fps.is_some()
                || vmeta.capture_at.is_some()
            {
                let db = state.catalogue.lock().map_err(|e| e.to_string())?;
                let _ = db.update_video_metadata(
                    &media_id,
                    vmeta.duration_ms,
                    vmeta.width,
                    vmeta.height,
                    vmeta.video_codec.as_deref(),
                    vmeta.audio_codec.as_deref(),
                    vmeta.fps,
                    vmeta.capture_at,
                    vmeta.gps_lat,
                    vmeta.gps_lon,
                );
                return db
                    .media_detail(&media_id)
                    .map_err(|e| e.to_string())?
                    .ok_or_else(|| "Media not found".to_string());
            }
        }
        return Ok(existing);
    }

    if (existing.camera_make.is_none() && existing.capture_at.is_none())
        || (existing.iso.is_none() && existing.lens_model.is_none())
    {
        let exif = photoagent_metadata::extract_exif(Path::new(&existing.path));
        if exif.width.is_some()
            || exif.camera_make.is_some()
            || exif.camera_model.is_some()
            || exif.capture_at.is_some()
            || exif.gps_lat.is_some()
            || exif.lens_model.is_some()
            || exif.iso.is_some()
        {
            let db = state.catalogue.lock().map_err(|e| e.to_string())?;
            let _ = db.update_exif_metadata(
                &media_id,
                exif.width,
                exif.height,
                exif.orientation,
                exif.camera_make.as_deref(),
                exif.camera_model.as_deref(),
                exif.capture_at,
                exif.gps_lat,
                exif.gps_lon,
            );
            let _ = db.update_extended_exif(
                &media_id,
                exif.lens_model.as_deref(),
                exif.focal_length_mm,
                exif.aperture_f,
                exif.shutter_speed.as_deref(),
                exif.iso,
            );
            return db
                .media_detail(&media_id)
                .map_err(|e| e.to_string())?
                .ok_or_else(|| "Media not found".to_string());
        }
    }
    Ok(existing)
}

#[tauri::command]
fn list_geotagged_media(
    limit: Option<i64>,
    state: State<'_, AppState>,
) -> Result<Vec<photoagent_catalogue::GeotaggedPoint>, String> {
    state
        .read_conn()
        .lock()
        .map_err(|e| e.to_string())?
        .list_geotagged_media(limit.unwrap_or(500))
        .map_err(|e| e.to_string())
}

#[derive(Serialize)]
struct MediaEditView {
    params: photoagent_thumbnails::EditParams,
    preview_path: Option<String>,
    updated_at: i64,
}

#[tauri::command]
async fn get_media_edit(
    media_id: String,
    state: State<'_, AppState>,
) -> Result<Option<MediaEditView>, String> {
    let read_cat = Arc::clone(state.read_conn());
    let preview_dir = state.app_data_dir.join("edit_previews");
    tauri::async_runtime::spawn_blocking(move || {
        let (rec, detail) = {
            let db = read_cat.lock().map_err(|e| e.to_string())?;
            let rec = db.get_media_edit(&media_id).map_err(|e| e.to_string())?;
            let detail = db.media_detail(&media_id).map_err(|e| e.to_string())?;
            (rec, detail)
        };
        let Some(rec) = rec else {
            return Ok(None);
        };
        let params =
            photoagent_thumbnails::EditParams::from_json(&rec.edit_json).unwrap_or_default();
        let preview_path = if let Some(d) = detail {
            if !params.is_identity() && !d.mime_type.starts_with("video/") {
                photoagent_thumbnails::validate_source_fingerprint(
                    Path::new(&d.path),
                    &rec.source_fingerprint,
                )
                .map_err(|e| e.to_string())?;
                photoagent_thumbnails::render_edit_preview(
                    Path::new(&d.path),
                    &preview_dir,
                    &media_id,
                    &params,
                )
                .ok()
                .map(|p| p.to_string_lossy().into_owned())
            } else {
                None
            }
        } else {
            None
        };
        Ok(Some(MediaEditView {
            params,
            preview_path,
            updated_at: rec.updated_at,
        }))
    })
    .await
    .map_err(|e| format!("Load edit failed: {e}"))?
}

#[tauri::command]
async fn save_media_edit(
    media_id: String,
    params: photoagent_thumbnails::EditParams,
    state: State<'_, AppState>,
) -> Result<MediaEditView, String> {
    let cat = Arc::clone(&state.catalogue);
    let preview_dir = state.app_data_dir.join("edit_previews");
    tauri::async_runtime::spawn_blocking(move || {
        let detail = cat
            .lock()
            .map_err(|e| e.to_string())?
            .media_detail(&media_id)
            .map_err(|e| e.to_string())?
            .ok_or_else(|| "Media not found".to_string())?;
        if params.is_identity() {
            cat.lock()
                .map_err(|e| e.to_string())?
                .delete_media_edit(&media_id)
                .map_err(|e| e.to_string())?;
            return Ok(MediaEditView {
                params,
                preview_path: None,
                updated_at: 0,
            });
        }
        let preview_path = photoagent_thumbnails::render_edit_preview(
            Path::new(&detail.path),
            &preview_dir,
            &media_id,
            &params,
        )
        .map_err(|e| e.to_string())?;
        let fp = photoagent_thumbnails::compute_source_fingerprint(Path::new(&detail.path))
            .map_err(|e| e.to_string())?;
        let rec = cat
            .lock()
            .map_err(|e| e.to_string())?
            .upsert_media_edit(
                &media_id,
                photoagent_thumbnails::EDIT_SCHEMA_VERSION,
                &fp,
                &params.to_json(),
            )
            .map_err(|e| e.to_string())?;
        Ok(MediaEditView {
            params,
            preview_path: Some(preview_path.to_string_lossy().into_owned()),
            updated_at: rec.updated_at,
        })
    })
    .await
    .map_err(|e| format!("Save edit failed: {e}"))?
}

#[tauri::command]
fn reset_media_edit(media_id: String, state: State<'_, AppState>) -> Result<(), String> {
    state
        .catalogue
        .lock()
        .map_err(|e| e.to_string())?
        .delete_media_edit(&media_id)
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn semantic_search_cmd(
    query: String,
    limit: Option<usize>,
    state: State<'_, AppState>,
) -> Result<Vec<photoagent_catalogue::SemanticSearchHit>, String> {
    let trimmed = query.trim().to_owned();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }
    let clip_dir = locate_model_dir(
        "clip_vit_b32",
        &state.thumb_cache,
        photoagent_intelligence::clip_tagger::clip_models_present,
    )
    .ok_or_else(|| "CLIP ViT-B/32 model not found".to_owned())?;
    let qvec = tauri::async_runtime::spawn_blocking(move || {
        photoagent_intelligence::clip_tagger::encode_clip_query_text(&clip_dir, &trimmed)
    })
    .await
    .map_err(|e| format!("Semantic search encode failed: {e}"))??;

    let db = state.read_conn().lock().map_err(|e| e.to_string())?;
    db.semantic_search("clip-vit-b32", &qvec, limit.unwrap_or(80), 0.18)
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn list_smart_albums_cmd(
    state: State<'_, AppState>,
) -> Result<Vec<photoagent_catalogue::SmartAlbumView>, String> {
    state
        .read_conn()
        .lock()
        .map_err(|e| e.to_string())?
        .list_smart_albums()
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn create_smart_album_cmd(
    name: String,
    query: photoagent_catalogue::MediaQuery,
    state: State<'_, AppState>,
) -> Result<photoagent_catalogue::SmartAlbumView, String> {
    state
        .catalogue
        .lock()
        .map_err(|e| e.to_string())?
        .create_smart_album(&name, &query)
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn delete_smart_album_cmd(id: String, state: State<'_, AppState>) -> Result<(), String> {
    state
        .catalogue
        .lock()
        .map_err(|e| e.to_string())?
        .delete_smart_album(&id)
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn import_folder_cmd(
    source_dir: String,
    dest_dir: String,
    app: tauri::AppHandle,
    state: State<'_, AppState>,
) -> Result<photoagent_filesystem::ImportReport, String> {
    let existing = {
        let db = state.read_conn().lock().map_err(|e| e.to_string())?;
        db.known_sha256_set().map_err(|e| e.to_string())?
    };
    let src = PathBuf::from(&source_dir);
    let dst = PathBuf::from(&dest_dir);
    let cancel = intel_cancel_flag(&state.intel_cancels, "creative_export", true);
    let supervisor = Arc::clone(&state.supervisor);
    let app_ev = app.clone();
    let report = tauri::async_runtime::spawn_blocking(move || {
        let _task_guard = supervisor.register("creative_export_import", Arc::clone(&cancel))?;
        photoagent_filesystem::import_from_folder(
            &src,
            &dst,
            &existing,
            || !cancel.load(Ordering::Relaxed),
            |done, total| {
                #[derive(Clone, serde::Serialize)]
                struct ImportProgress {
                    done: usize,
                    total: usize,
                }
                let _ = app_ev.emit("import-progress", ImportProgress { done, total });
            },
        )
        .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| format!("Import task failed: {e}"))??;

    if !report.entries.is_empty() {
        let manifest_rows: Vec<(String, String, String)> = report
            .entries
            .iter()
            .map(|e| (e.sha256.clone(), e.source_path.clone(), e.dest_path.clone()))
            .collect();
        let mut db = state.catalogue.lock().map_err(|e| e.to_string())?;
        db.record_import_manifest(&report.batch_id, &source_dir, &dest_dir, &manifest_rows)
            .map_err(|e| e.to_string())?;
    }
    Ok(report)
}

#[tauri::command]
async fn export_for_share_cmd(
    selection: photoagent_catalogue::SelectionDescriptor,
    dest_dir: String,
    max_edge: Option<u32>,
    open_folder: Option<bool>,
    state: State<'_, AppState>,
) -> Result<Vec<String>, String> {
    let items = {
        let db = state.read_conn().lock().map_err(|e| e.to_string())?;
        db.resolve_selection_paths(&selection, 50, true)
            .map_err(|e| e.to_string())?
    };
    let paths: Vec<PathBuf> = items
        .into_iter()
        .map(|(_, p, _)| PathBuf::from(p))
        .collect();
    let dir = PathBuf::from(&dest_dir);
    let edge = max_edge.unwrap_or(1600);
    let exported = tauri::async_runtime::spawn_blocking(move || {
        photoagent_thumbnails::prepare_share_export(&paths, &dir, edge)
            .map(|v| {
                v.into_iter()
                    .map(|p| p.to_string_lossy().into_owned())
                    .collect::<Vec<_>>()
            })
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| format!("Share export failed: {e}"))??;

    if open_folder.unwrap_or(true) && !exported.is_empty() {
        #[cfg(windows)]
        {
            let _ = std::process::Command::new("explorer.exe")
                .arg(dest_dir.trim_start_matches(r"\\?\"))
                .spawn();
        }
    }
    Ok(exported)
}

#[tauri::command]
async fn render_collage_cmd(
    selection: photoagent_catalogue::SelectionDescriptor,
    dest_dir: Option<String>,
    format: Option<String>,
    options: photoagent_thumbnails::CollageOptions,
    state: State<'_, AppState>,
) -> Result<String, String> {
    let items = {
        let db = state.read_conn().lock().map_err(|e| e.to_string())?;
        db.resolve_selection_paths(&selection, 16, true)
            .map_err(|e| e.to_string())?
    };
    let paths: Vec<PathBuf> = items
        .into_iter()
        .map(|(_, p, _)| PathBuf::from(p))
        .collect();
    let out_dir = if options.preview_only {
        state.app_data_dir.join("edit_previews")
    } else {
        PathBuf::from(dest_dir.ok_or_else(|| "Destination folder required".to_owned())?)
    };
    let stem = if options.preview_only {
        "collage_preview"
    } else {
        "PhotoAgent_Collage"
    };
    let fmt = format.unwrap_or_else(|| "jpg".to_owned());
    tauri::async_runtime::spawn_blocking(move || {
        photoagent_thumbnails::render_collage(&paths, &out_dir, stem, &fmt, &options)
            .map(|p| p.to_string_lossy().into_owned())
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| format!("Collage render failed: {e}"))?
}

#[tauri::command]
async fn export_html_gallery_cmd(
    selection: photoagent_catalogue::SelectionDescriptor,
    dest_dir: String,
    title: String,
    max_edge: Option<u32>,
    app: tauri::AppHandle,
    state: State<'_, AppState>,
) -> Result<photoagent_thumbnails::HtmlGalleryResult, String> {
    let items = {
        let db = state.read_conn().lock().map_err(|e| e.to_string())?;
        db.resolve_selection_paths(&selection, 500, true)
            .map_err(|e| e.to_string())?
    };
    let gallery_items: Vec<photoagent_thumbnails::HtmlGalleryItem> = items
        .into_iter()
        .map(|(_, p, fname)| photoagent_thumbnails::HtmlGalleryItem {
            path: PathBuf::from(p),
            caption: fname,
        })
        .collect();
    let cancel = intel_cancel_flag(&state.intel_cancels, "creative_export", true);
    let supervisor = Arc::clone(&state.supervisor);
    let dir = PathBuf::from(dest_dir);
    let edge = max_edge.unwrap_or(1600);
    tauri::async_runtime::spawn_blocking(move || {
        let _task_guard = supervisor.register("creative_export_html", Arc::clone(&cancel))?;
        photoagent_thumbnails::export_html_gallery(
            &gallery_items,
            &dir,
            &title,
            edge,
            || !cancel.load(Ordering::Relaxed),
            |done, total| {
                #[derive(Clone, serde::Serialize)]
                struct CreativeProgress {
                    done: usize,
                    total: usize,
                }
                let _ = app.emit("creative-progress", CreativeProgress { done, total });
            },
        )
        .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| format!("HTML gallery export failed: {e}"))?
}

#[tauri::command]
async fn export_edited_copy(
    media_id: String,
    dest_dir: String,
    params: photoagent_thumbnails::EditParams,
    state: State<'_, AppState>,
) -> Result<String, String> {
    let read_cat = Arc::clone(state.read_conn());
    tauri::async_runtime::spawn_blocking(move || {
        let (detail, existing_edit) = {
            let db = read_cat.lock().map_err(|e| e.to_string())?;
            let detail = db
                .media_detail(&media_id)
                .map_err(|e| e.to_string())?
                .ok_or_else(|| "Media not found".to_string())?;
            let existing_edit = db.get_media_edit(&media_id).map_err(|e| e.to_string())?;
            (detail, existing_edit)
        };
        if let Some(rec) = existing_edit {
            photoagent_thumbnails::validate_source_fingerprint(
                Path::new(&detail.path),
                &rec.source_fingerprint,
            )
            .map_err(|e| e.to_string())?;
        }
        let out = photoagent_thumbnails::export_edited_copy(
            Path::new(&detail.path),
            Path::new(&dest_dir),
            &params,
            92,
        )
        .map_err(|e| e.to_string())?;
        Ok(out.to_string_lossy().into_owned())
    })
    .await
    .map_err(|e| format!("Export failed: {e}"))?
}

#[tauri::command]
fn list_edit_revisions_cmd(
    media_id: String,
    state: State<'_, AppState>,
) -> Result<Vec<photoagent_catalogue::EditRevisionRecord>, String> {
    state
        .read_conn()
        .lock()
        .map_err(|e| e.to_string())?
        .list_edit_revisions(&media_id)
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn undo_media_edit_cmd(
    media_id: String,
    state: State<'_, AppState>,
) -> Result<Option<MediaEditView>, String> {
    let cat = Arc::clone(&state.catalogue);
    let preview_dir = state.app_data_dir.join("edit_previews");
    tauri::async_runtime::spawn_blocking(move || {
        let (rec, detail) = {
            let db = cat.lock().map_err(|e| e.to_string())?;
            let rec = db.undo_media_edit(&media_id).map_err(|e| e.to_string())?;
            let detail = db.media_detail(&media_id).map_err(|e| e.to_string())?;
            (rec, detail)
        };
        let Some(rec) = rec else { return Ok(None) };
        let params =
            photoagent_thumbnails::EditParams::from_json(&rec.edit_json).unwrap_or_default();
        let preview_path = if let Some(d) = detail {
            photoagent_thumbnails::validate_source_fingerprint(
                Path::new(&d.path),
                &rec.source_fingerprint,
            )
            .map_err(|e| e.to_string())?;
            photoagent_thumbnails::render_edit_preview(
                Path::new(&d.path),
                &preview_dir,
                &media_id,
                &params,
            )
            .ok()
            .map(|p| p.to_string_lossy().into_owned())
        } else {
            None
        };
        Ok(Some(MediaEditView {
            params,
            preview_path,
            updated_at: rec.updated_at,
        }))
    })
    .await
    .map_err(|e| format!("Undo edit failed: {e}"))?
}

#[tauri::command]
async fn restore_edit_revision_cmd(
    media_id: String,
    revision_id: String,
    state: State<'_, AppState>,
) -> Result<Option<MediaEditView>, String> {
    let cat = Arc::clone(&state.catalogue);
    let preview_dir = state.app_data_dir.join("edit_previews");
    tauri::async_runtime::spawn_blocking(move || {
        let (rec, detail) = {
            let db = cat.lock().map_err(|e| e.to_string())?;
            let rec = db
                .restore_edit_revision(&media_id, &revision_id)
                .map_err(|e| e.to_string())?;
            let detail = db.media_detail(&media_id).map_err(|e| e.to_string())?;
            (rec, detail)
        };
        let Some(rec) = rec else { return Ok(None) };
        let params =
            photoagent_thumbnails::EditParams::from_json(&rec.edit_json).unwrap_or_default();
        let preview_path = if let Some(d) = detail {
            photoagent_thumbnails::validate_source_fingerprint(
                Path::new(&d.path),
                &rec.source_fingerprint,
            )
            .map_err(|e| e.to_string())?;
            photoagent_thumbnails::render_edit_preview(
                Path::new(&d.path),
                &preview_dir,
                &media_id,
                &params,
            )
            .ok()
            .map(|p| p.to_string_lossy().into_owned())
        } else {
            None
        };
        Ok(Some(MediaEditView {
            params,
            preview_path,
            updated_at: rec.updated_at,
        }))
    })
    .await
    .map_err(|e| format!("Restore revision failed: {e}"))?
}

#[tauri::command]
fn batch_apply_edit(
    selection: SelectionDescriptor,
    params: photoagent_thumbnails::EditParams,
    state: State<'_, AppState>,
) -> Result<usize, String> {
    state
        .catalogue
        .lock()
        .map_err(|e| e.to_string())?
        .batch_apply_media_edit(
            &selection,
            photoagent_thumbnails::EDIT_SCHEMA_VERSION,
            &params.to_json(),
        )
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn get_osm_tile(z: u8, x: u32, y: u32, state: State<'_, AppState>) -> Result<String, String> {
    let z = z.min(18);
    let tile_path = state
        .app_data_dir
        .join("map_tiles")
        .join(z.to_string())
        .join(x.to_string())
        .join(format!("{y}.png"));
    if tile_path.exists() {
        return Ok(tile_path.to_string_lossy().into_owned());
    }
    tauri::async_runtime::spawn_blocking(move || {
        if let Some(p) = tile_path.parent() {
            std::fs::create_dir_all(p).map_err(|e| e.to_string())?;
        }
        let tmp = tile_path.with_extension("png.tmp");
        let url = format!("https://tile.openstreetmap.org/{z}/{x}/{y}.png");
        let mut cmd = std::process::Command::new("curl.exe");
        cmd.args([
            "-fsSL",
            "--max-time",
            "8",
            "-A",
            "PhotoAgent/0.1 (local-first photo manager)",
            "-o",
            tmp.to_string_lossy().as_ref(),
            &url,
        ]);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000);
        }
        let out = cmd.output().map_err(|e| e.to_string())?;
        if !out.status.success() {
            let _ = std::fs::remove_file(&tmp);
            return Err("Tile download failed".into());
        }
        std::fs::rename(&tmp, &tile_path).map_err(|e| e.to_string())?;
        Ok(tile_path.to_string_lossy().into_owned())
    })
    .await
    .map_err(|e| format!("Tile task failed: {e}"))?
}
#[tauri::command]
fn set_favourite(
    media_id: String,
    is_favourite: bool,
    state: State<'_, AppState>,
) -> Result<(), String> {
    state
        .catalogue
        .lock()
        .map_err(|e| e.to_string())?
        .set_favourite(&media_id, is_favourite)
        .map_err(|e| e.to_string())
}
#[tauri::command]
fn set_rating(media_id: String, rating: i64, state: State<'_, AppState>) -> Result<(), String> {
    state
        .catalogue
        .lock()
        .map_err(|e| e.to_string())?
        .set_rating(&media_id, rating)
        .map_err(|e| e.to_string())
}
#[tauri::command]
fn get_favourites_count(state: State<'_, AppState>) -> Result<i64, String> {
    state
        .read_catalogue
        .lock()
        .map_err(|e| e.to_string())?
        .favourites_count()
        .map_err(|e| e.to_string())
}
#[tauri::command]
fn list_albums(state: State<'_, AppState>) -> Result<Vec<AlbumView>, String> {
    state
        .read_catalogue
        .lock()
        .map_err(|e| e.to_string())?
        .list_albums()
        .map_err(|e| e.to_string())
}
#[tauri::command]
fn create_album(name: String, state: State<'_, AppState>) -> Result<AlbumView, String> {
    if name.trim().is_empty() {
        return Err("Album name cannot be empty".into());
    }
    state
        .catalogue
        .lock()
        .map_err(|e| e.to_string())?
        .create_album(&name)
        .map_err(|e| e.to_string())
}
#[tauri::command]
fn rename_album(album_id: String, name: String, state: State<'_, AppState>) -> Result<(), String> {
    if name.trim().is_empty() {
        return Err("Album name cannot be empty".into());
    }
    state
        .catalogue
        .lock()
        .map_err(|e| e.to_string())?
        .rename_album(&album_id, &name)
        .map_err(|e| e.to_string())
}
#[tauri::command]
fn delete_album(album_id: String, state: State<'_, AppState>) -> Result<(), String> {
    state
        .catalogue
        .lock()
        .map_err(|e| e.to_string())?
        .delete_album(&album_id)
        .map_err(|e| e.to_string())
}
#[tauri::command]
fn add_to_album(
    album_id: String,
    media_ids: Vec<String>,
    state: State<'_, AppState>,
) -> Result<(), String> {
    state
        .catalogue
        .lock()
        .map_err(|e| e.to_string())?
        .add_to_album(&album_id, &media_ids)
        .map_err(|e| e.to_string())
}
#[tauri::command]
fn remove_from_album(
    album_id: String,
    media_ids: Vec<String>,
    state: State<'_, AppState>,
) -> Result<(), String> {
    state
        .catalogue
        .lock()
        .map_err(|e| e.to_string())?
        .remove_from_album(&album_id, &media_ids)
        .map_err(|e| e.to_string())
}
#[tauri::command]
fn add_selection_to_album(
    album_id: String,
    selection: SelectionDescriptor,
    state: State<'_, AppState>,
) -> Result<usize, String> {
    state
        .catalogue
        .lock()
        .map_err(|e| e.to_string())?
        .add_selection_to_album(&album_id, &selection)
        .map_err(|e| e.to_string())
}
#[tauri::command]
fn remove_selection_from_album(
    album_id: String,
    selection: SelectionDescriptor,
    state: State<'_, AppState>,
) -> Result<usize, String> {
    state
        .catalogue
        .lock()
        .map_err(|e| e.to_string())?
        .remove_selection_from_album(&album_id, &selection)
        .map_err(|e| e.to_string())
}
#[tauri::command]
fn open_in_explorer(path: String) -> Result<(), String> {
    #[cfg(windows)]
    {
        std::process::Command::new("explorer.exe")
            .arg(format!("/select,{}", path.trim_start_matches(r"\\?\")))
            .spawn()
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[tauri::command]
fn open_with_default_app(path: String, state: State<'_, AppState>) -> Result<(), String> {
    let target = std::fs::canonicalize(&path).map_err(|e| format!("Invalid path: {e}"))?;
    let roots = state
        .read_conn()
        .lock()
        .map_err(|e| e.to_string())?
        .roots()
        .map_err(|e| e.to_string())?;
    let allowed = roots.iter().any(|r| {
        std::fs::canonicalize(&r.path)
            .map(|rp| target.starts_with(&rp))
            .unwrap_or(false)
    });
    if !allowed {
        return Err("Refusing to open file outside indexed library roots".to_owned());
    }
    #[cfg(windows)]
    {
        let clean = target
            .to_string_lossy()
            .trim_start_matches(r"\\?\")
            .to_owned();
        std::process::Command::new("explorer.exe")
            .arg(clean)
            .spawn()
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}
#[tauri::command]
fn open_logs_folder(state: State<'_, AppState>) -> Result<(), String> {
    #[cfg(windows)]
    {
        std::process::Command::new("explorer.exe")
            .arg(&state.log_dir)
            .spawn()
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}
fn layout_key(layout: ExportLayout) -> &'static str {
    match layout {
        ExportLayout::PreserveHierarchy => "preserve_hierarchy",
        ExportLayout::ByYear => "by_year",
        ExportLayout::ByAlbum => "by_album",
        ExportLayout::ByCategory => "by_category",
    }
}
fn verify_key(v: VerifyMode) -> &'static str {
    match v {
        VerifyMode::Size => "size",
        VerifyMode::Sha256 => "sha256",
    }
}
#[tauri::command]
fn plan_backup(
    album_ids: Vec<String>,
    dest_path: String,
    layout: ExportLayout,
    state: State<'_, AppState>,
) -> Result<BackupPlanSummary, String> {
    if dest_path.trim().is_empty() {
        return Err("Destination folder is required".into());
    }
    let db = state.read_conn().lock().map_err(|e| e.to_string())?;
    let items = db.backup_sources(&album_ids).map_err(|e| e.to_string())?;
    let manifest = db
        .load_backup_manifest(&dest_path)
        .map_err(|e| e.to_string())?;
    Ok(build_plan(&items, Path::new(&dest_path), layout, &manifest))
}
#[tauri::command]
async fn start_backup(
    album_ids: Vec<String>,
    dest_path: String,
    layout: ExportLayout,
    verify_mode: VerifyMode,
    profile_name: Option<String>,
    window: tauri::Window,
    state: State<'_, AppState>,
) -> Result<BackupRunResult, String> {
    if dest_path.trim().is_empty() {
        return Err("Destination folder is required".into());
    }
    let catalogue = Arc::clone(&state.catalogue);
    let control = Arc::new(BackupControl::default());
    {
        let mut guard = state.backup_control.lock().map_err(|e| e.to_string())?;
        if guard.is_some() {
            return Err("A backup job is already running".into());
        }
        *guard = Some(Arc::clone(&control));
    }
    let control_slot = Arc::clone(&state.backup_control);
    let job_id = uuid::Uuid::new_v4().to_string();
    let started_at = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);

    let res = tauri::async_runtime::spawn_blocking(move || {
        let (items, manifest) = {
            let db = catalogue.lock().map_err(|e| e.to_string())?;
            let items = db.backup_sources(&album_ids).map_err(|e| e.to_string())?;
            let manifest = db
                .load_backup_manifest(&dest_path)
                .map_err(|e| e.to_string())?;
            (items, manifest)
        };
        let dest = PathBuf::from(&dest_path);
        let plan = build_plan(&items, &dest, layout, &manifest);
        let result = execute_plan(&job_id, &plan, &dest, verify_mode, &control, |prog| {
            let _ = window.emit("backup-progress", prog);
        });
        let finished_at = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        let status = if result.cancelled {
            "cancelled"
        } else if result.failed > 0 {
            "completed_with_errors"
        } else {
            "completed"
        };
        let run_view = BackupRunView {
            id: result.job_id.clone(),
            profile_name,
            dest_path: dest_path.clone(),
            layout: layout_key(layout).to_owned(),
            verify_mode: verify_key(verify_mode).to_owned(),
            status: status.to_owned(),
            copied: result.copied as i64,
            skipped: result.skipped as i64,
            failed: result.failed as i64,
            bytes_copied: result.bytes_copied as i64,
            started_at,
            finished_at: Some(finished_at),
        };
        {
            let mut db = catalogue.lock().map_err(|e| e.to_string())?;
            db.save_backup_run(&run_view, &result.outcomes, &dest_path)
                .map_err(|e| e.to_string())?;
        }
        tracing::info!(
            task = "backup",
            job_id = %result.job_id,
            copied = result.copied,
            skipped = result.skipped,
            failed = result.failed,
            cancelled = result.cancelled,
            bytes_copied = result.bytes_copied,
            elapsed_ms = result.elapsed_ms,
            mb_per_sec = format_args!("{:.1}", result.mb_per_sec),
            "backup finished"
        );
        Ok::<BackupRunResult, String>(result)
    })
    .await
    .map_err(|e| format!("Backup task failed: {e}"));

    if let Ok(mut guard) = control_slot.lock() {
        *guard = None;
    }
    res?
}
#[tauri::command]
fn pause_backup(state: State<'_, AppState>) {
    if let Ok(guard) = state.backup_control.lock() {
        if let Some(ref c) = *guard {
            c.paused.store(true, Ordering::Relaxed);
        }
    }
}
#[tauri::command]
fn resume_backup(state: State<'_, AppState>) {
    if let Ok(guard) = state.backup_control.lock() {
        if let Some(ref c) = *guard {
            c.paused.store(false, Ordering::Relaxed);
        }
    }
}
#[tauri::command]
fn cancel_backup(state: State<'_, AppState>) {
    if let Ok(guard) = state.backup_control.lock() {
        if let Some(ref c) = *guard {
            c.cancelled.store(true, Ordering::Relaxed);
        }
    }
}
#[tauri::command]
fn list_backup_runs(state: State<'_, AppState>) -> Result<Vec<BackupRunView>, String> {
    state
        .read_catalogue
        .lock()
        .map_err(|e| e.to_string())?
        .list_backup_runs()
        .map_err(|e| e.to_string())
}
#[tauri::command]
fn list_backup_profiles(state: State<'_, AppState>) -> Result<Vec<BackupProfileView>, String> {
    state
        .read_catalogue
        .lock()
        .map_err(|e| e.to_string())?
        .list_backup_profiles()
        .map_err(|e| e.to_string())
}
#[tauri::command]
fn save_backup_profile(
    name: String,
    album_ids: Vec<String>,
    dest_path: String,
    layout: String,
    verify_mode: String,
    state: State<'_, AppState>,
) -> Result<BackupProfileView, String> {
    if name.trim().is_empty() {
        return Err("Profile name is required".into());
    }
    state
        .catalogue
        .lock()
        .map_err(|e| e.to_string())?
        .save_backup_profile(&name, &album_ids, &dest_path, &layout, &verify_mode)
        .map_err(|e| e.to_string())
}
#[tauri::command]
fn delete_backup_profile(profile_id: String, state: State<'_, AppState>) -> Result<(), String> {
    state
        .catalogue
        .lock()
        .map_err(|e| e.to_string())?
        .delete_backup_profile(&profile_id)
        .map_err(|e| e.to_string())
}
#[derive(Serialize)]
struct IntelligenceSummary {
    classified: usize,
    ocr_processed: usize,
    exact_groups: usize,
    similar_groups: usize,
}
#[derive(Serialize, Clone)]
struct IntelligenceProgress {
    task: String,
    label: String,
    percent: f64,
    detail: String,
    elapsed_ms: u64,
    done: bool,
}
fn emit_intel(
    window: &tauri::Window,
    task: &str,
    label: &str,
    percent: f64,
    detail: impl Into<String>,
    elapsed_ms: u64,
    done: bool,
) {
    let _ = window.emit(
        "intelligence-progress",
        IntelligenceProgress {
            task: task.to_owned(),
            label: label.to_owned(),
            percent,
            detail: detail.into(),
            elapsed_ms,
            done,
        },
    );
}
struct StageWatchdog {
    done: Arc<AtomicUsize>,
    errors: Arc<AtomicUsize>,
    in_flight: Arc<Mutex<HashMap<usize, (String, Instant)>>>,
    stop: Arc<AtomicBool>,
    handle: Option<std::thread::JoinHandle<()>>,
}
impl StageWatchdog {
    fn start(
        window: tauri::Window,
        task: &'static str,
        label: &'static str,
        total: usize,
        pct_base: f64,
        pct_span: f64,
    ) -> Self {
        let done = Arc::new(AtomicUsize::new(0));
        let errors = Arc::new(AtomicUsize::new(0));
        let in_flight: Arc<Mutex<HashMap<usize, (String, Instant)>>> =
            Arc::new(Mutex::new(HashMap::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let d_c = Arc::clone(&done);
        let e_c = Arc::clone(&errors);
        let f_c = Arc::clone(&in_flight);
        let s_c = Arc::clone(&stop);
        let started = Instant::now();
        let handle = std::thread::spawn(move || {
            let mut last_log = Instant::now();
            while !s_c.load(Ordering::Acquire) {
                std::thread::sleep(Duration::from_millis(250));
                if s_c.load(Ordering::Acquire) {
                    break;
                }
                let n = d_c.load(Ordering::Relaxed);
                let errs = e_c.load(Ordering::Relaxed);
                let secs = started.elapsed().as_secs_f64().max(0.001);
                let rate = n as f64 / secs;
                let pct = pct_base + (n as f64 / total.max(1) as f64) * pct_span;
                emit_intel(
                    &window,
                    task,
                    label,
                    pct,
                    format!("{n}/{total} ({rate:.1}/s)"),
                    started.elapsed().as_millis() as u64,
                    false,
                );
                if last_log.elapsed() >= Duration::from_secs(2) {
                    last_log = Instant::now();
                    let q_depth = if let Ok(map) = f_c.lock() {
                        for (path, t0) in map.values() {
                            let ms = t0.elapsed().as_millis() as u64;
                            if ms > 2000 {
                                tracing::warn!(
                                    task = "pipeline_watchdog",
                                    stage = task,
                                    file = %path,
                                    elapsed_ms = ms,
                                    "slow in-flight file"
                                );
                            }
                        }
                        map.len()
                    } else {
                        0
                    };
                    tracing::info!(
                        task = "pipeline_stage",
                        stage = task,
                        items_done = n,
                        total,
                        items_per_sec = format_args!("{rate:.1}"),
                        queue_depth = q_depth,
                        error_count = errs,
                        "heartbeat"
                    );
                }
            }
        });
        Self {
            done,
            errors,
            in_flight,
            stop,
            handle: Some(handle),
        }
    }
    fn enter(&self, idx: usize, path: &str) {
        if let Ok(mut map) = self.in_flight.lock() {
            map.insert(idx, (path.to_owned(), Instant::now()));
        }
    }
    fn leave(&self, idx: usize, ok: bool) {
        if let Ok(mut map) = self.in_flight.lock() {
            map.remove(&idx);
        }
        self.done.fetch_add(1, Ordering::Relaxed);
        if !ok {
            self.errors.fetch_add(1, Ordering::Relaxed);
        }
    }
}
impl Drop for StageWatchdog {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}
#[tauri::command]
async fn run_duplicate_scan(
    window: tauri::Window,
    state: State<'_, AppState>,
) -> Result<(usize, usize), String> {
    let catalogue = Arc::clone(&state.catalogue);
    let read_catalogue = Arc::clone(&state.read_catalogue);
    let cancel_flag = intel_cancel_flag(&state.intel_cancels, "duplicates", true);
    let supervisor = Arc::clone(&state.supervisor);
    let coordinator = Arc::clone(&state.coordinator);
    tauri::async_runtime::spawn_blocking(move || {
        let _task_guard = supervisor.register("duplicates", Arc::clone(&cancel_flag))?;
        let start = Instant::now();
        emit_intel(
            &window,
            "duplicates",
            "Duplicate Scan",
            0.0,
            "Starting duplicate scan…",
            0,
            false,
        );
        let rows = read_catalogue
            .lock()
            .map_err(|e| e.to_string())?
            .list_media_for_hashing()
            .map_err(|e| e.to_string())?;
        let total = rows.len();

        // Only compute SHA-256 for files that share a file size with at least one other file
        let mut size_counts: HashMap<i64, usize> = HashMap::new();
        for (_, _, _, _, _, size_bytes) in &rows {
            *size_counts.entry(*size_bytes).or_insert(0) += 1;
        }

        let is_hdd = rows
            .first()
            .map(|r| photoagent_filesystem::drive_is_hdd(Path::new(&r.1)))
            .unwrap_or(false);
        let _io_permit = coordinator.acquire_storage_blocking(is_hdd, &cancel_flag)?;
        let hash_start = Instant::now();
        let watchdog = StageWatchdog::start(
            window.clone(),
            "duplicates",
            "Duplicate Scan",
            total,
            15.0,
            70.0,
        );
        let pool_threads = if is_hdd { 2 } else { 6 };
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(pool_threads)
            .build()
            .map_err(|e| e.to_string())?;
        let hashed: Vec<(String, Option<String>, Option<String>, Option<u64>, bool)> = pool
            .install(|| {
                rows.into_par_iter()
                    .enumerate()
                    .map(
                        |(
                            idx,
                            (id, path, thumb_path, existing_sha, existing_phash, size_bytes),
                        )| {
                            if cancel_flag.load(Ordering::Acquire) {
                                return (id, existing_sha, existing_phash, None, false);
                            }
                            watchdog.enter(idx, &path);
                            let dhash = existing_phash
                                .as_deref()
                                .and_then(|s| u64::from_str_radix(s, 16).ok())
                                .or_else(|| {
                                    let target = thumb_path
                                        .as_deref()
                                        .filter(|p| Path::new(p).is_file())
                                        .unwrap_or(&path);
                                    photoagent_duplicate_detection::compute_dhash(Path::new(target))
                                });
                            let sha = if existing_sha.is_some() {
                                existing_sha.clone()
                            } else if size_counts.get(&size_bytes).copied().unwrap_or(0) > 1 {
                                photoagent_duplicate_detection::sha256_file(Path::new(&path)).ok()
                            } else {
                                None
                            };
                            watchdog.leave(idx, dhash.is_some());
                            let phash_str = dhash.map(|h| format!("{h:016x}"));
                            let dirty = (existing_sha.is_none() && sha.is_some())
                                || (existing_phash.is_none() && phash_str.is_some());
                            (id, sha, phash_str, dhash, dirty)
                        },
                    )
                    .collect()
            });
        drop(watchdog);
        let dhash_sha_ms = hash_start.elapsed().as_millis() as u64;

        let to_save: Vec<(String, Option<String>, Option<String>)> = hashed
            .iter()
            .filter(|(_, _, _, _, dirty)| *dirty)
            .map(|(id, sha, phash_str, _, _)| (id.clone(), sha.clone(), phash_str.clone()))
            .collect();
        let group_inputs: Vec<(String, Option<String>, Option<u64>)> = hashed
            .into_iter()
            .map(|(id, sha, _, dhash, _)| (id, sha, dhash))
            .collect();

        if cancel_flag.load(Ordering::Acquire) {
            emit_intel(
                &window,
                "duplicates",
                "Duplicate Scan",
                100.0,
                "Cancelled.",
                start.elapsed().as_millis() as u64,
                true,
            );
            return Ok((0, 0));
        }

        emit_intel(
            &window,
            "duplicates",
            "Duplicate Scan",
            90.0,
            format!("Grouping {total} image hashes (4×16-bit MIH)…"),
            start.elapsed().as_millis() as u64,
            false,
        );
        let groups = photoagent_duplicate_detection::find_duplicate_groups(&group_inputs, 6);
        let exact_count = groups.iter().filter(|g| g.kind == "exact").count();
        let similar_count = groups.iter().filter(|g| g.kind == "similar").count();

        emit_intel(
            &window,
            "duplicates",
            "Duplicate Scan",
            95.0,
            format!(
                "Saving {} new hashes & {} groups to SQLite…",
                to_save.len(),
                groups.len()
            ),
            start.elapsed().as_millis() as u64,
            false,
        );
        let mut db = catalogue.lock().map_err(|e| e.to_string())?;
        db.save_hashes_batch(&to_save).map_err(|e| e.to_string())?;
        db.save_duplicate_groups(&groups)
            .map_err(|e| e.to_string())?;

        let elapsed_ms = start.elapsed().as_millis() as u64;
        emit_intel(
            &window,
            "duplicates",
            "Duplicate Scan",
            100.0,
            format!("Found {exact_count} exact, {similar_count} similar group(s)."),
            elapsed_ms,
            true,
        );
        tracing::info!(
            task = "duplicates",
            total,
            dhash_sha_ms,
            exact_groups = exact_count,
            similar_groups = similar_count,
            elapsed_ms,
            "duplicate scan finished"
        );
        Ok((exact_count, similar_count))
    })
    .await
    .map_err(|e| format!("Duplicate scan failed: {e}"))?
}
#[tauri::command]
fn list_duplicate_groups(
    kind: String,
    state: State<'_, AppState>,
) -> Result<Vec<DuplicateGroupView>, String> {
    state
        .read_catalogue
        .lock()
        .map_err(|e| e.to_string())?
        .list_duplicate_groups(&kind)
        .map_err(|e| e.to_string())
}
#[allow(clippy::too_many_arguments)]
fn stream_clip_classify_to_db(
    tagger: &mut photoagent_intelligence::clip_tagger::ClipTagger,
    budget: &mut photoagent_intelligence::gpu_pipeline::VramBudget,
    catalogue: &Arc<Mutex<Catalogue>>,
    window: &tauri::Window,
    cancel_flag: &AtomicBool,
    items: Vec<(String, PathBuf, Option<String>)>,
    task_id: &str,
    task_label: &str,
    pct_base: f64,
    pct_span: f64,
    start: Instant,
) -> Result<usize, String> {
    if items.is_empty() {
        return Ok(0);
    }
    let total = items.len();
    let paths: Vec<PathBuf> = items.iter().map(|(_, p, _)| p.clone()).collect();
    let clip_start = Instant::now();
    let mut last_emit = Instant::now() - Duration::from_secs(1);
    let mut done = 0usize;
    let mut pending_cls = Vec::with_capacity(500);
    let mut pending_tags = Vec::with_capacity(500);
    let mut pending_embs: Vec<(String, Vec<f32>)> = Vec::with_capacity(500);

    photoagent_intelligence::gpu_pipeline::stream_micro_batches_cancellable(
        &paths,
        224,
        budget.batch_size,
        Duration::from_millis(500),
        || !cancel_flag.load(Ordering::Acquire),
        |batch| {
            let (idxs, imgs): (Vec<_>, Vec<_>) = batch.into_iter().unzip();
            match tagger.classify_batch_with_embeddings(&imgs, budget) {
                Ok(preds) => {
                    for (local_idx, (pred, emb)) in idxs.into_iter().zip(preds) {
                        let (media_id, _, extra_tag) = &items[local_idx];
                        let mut tags = pred.tags;
                        if let Some(t) = extra_tag {
                            if !tags.contains(t) {
                                tags.push(t.clone());
                            }
                        }
                        pending_cls.push(photoagent_intelligence::ClassificationResult {
                            media_id: media_id.clone(),
                            category: pred.primary_category,
                            confidence: pred.confidence,
                        });
                        pending_tags.push((media_id.clone(), tags));
                        pending_embs.push((media_id.clone(), emb));
                        done += 1;
                    }
                }
                Err(err) => {
                    tracing::warn!(task = task_id, error = %err, "CLIP batch failed");
                    done += idxs.len();
                }
            }
            if pending_cls.len() >= 500 {
                if let Ok(mut db) = catalogue.lock() {
                    if let Err(e) = db.save_classifications_batch(&pending_cls) {
                        tracing::warn!(task = task_id, error = %e, "save_classifications_batch failed");
                    }
                    if let Err(e) = db.save_ai_tags_batch(&pending_tags) {
                        tracing::warn!(task = task_id, error = %e, "save_ai_tags_batch failed");
                    }
                    if let Err(e) = db.upsert_media_embeddings("clip-vit-b32", &pending_embs) {
                        tracing::warn!(task = task_id, error = %e, "upsert_media_embeddings failed");
                    }
                }
                pending_cls.clear();
                pending_tags.clear();
                pending_embs.clear();
            }
            if done == total || last_emit.elapsed() >= Duration::from_millis(200) {
                last_emit = Instant::now();
                let rate = done as f64 / clip_start.elapsed().as_secs_f64().max(0.001);
                let pct = pct_base + (done as f64 / total.max(1) as f64) * pct_span;
                emit_intel(
                    window,
                    task_id,
                    task_label,
                    pct,
                    format!("GPU tagging {done}/{total} ({rate:.1} img/s)…"),
                    start.elapsed().as_millis() as u64,
                    false,
                );
            }
        },
    );
    if !pending_cls.is_empty() {
        let mut db = catalogue.lock().map_err(|e| e.to_string())?;
        db.save_classifications_batch(&pending_cls)
            .map_err(|e| e.to_string())?;
        if let Err(e) = db.save_ai_tags_batch(&pending_tags) {
            tracing::warn!(task = task_id, error = %e, "save_ai_tags_batch failed");
        }
        if let Err(e) = db.upsert_media_embeddings("clip-vit-b32", &pending_embs) {
            tracing::warn!(task = task_id, error = %e, "upsert_media_embeddings failed");
        }
    }
    Ok(done)
}

#[tauri::command]
async fn run_intelligence_classification(
    run_ocr: bool,
    window: tauri::Window,
    state: State<'_, AppState>,
) -> Result<IntelligenceSummary, String> {
    let catalogue = Arc::clone(&state.catalogue);
    let read_catalogue = Arc::clone(&state.read_catalogue);
    let thumb_cache = state.thumb_cache.clone();
    let cancel_flag = intel_cancel_flag(&state.intel_cancels, "classify", true);
    let supervisor = Arc::clone(&state.supervisor);
    let coordinator = Arc::clone(&state.coordinator);
    let model_registry = Arc::clone(&state.model_registry);
    tauri::async_runtime::spawn_blocking(move || {
        let _task_guard = supervisor.register("classify", Arc::clone(&cancel_flag))?;
        let start = Instant::now();
        let label = if run_ocr {
            "Classification & OCR"
        } else {
            "Visual Classification (GPU)"
        };
        emit_intel(
            &window,
            "classify",
            label,
            0.0,
            "Starting classification…",
            0,
            false,
        );
        let (mut inputs, thumb_map) = {
            let db = read_catalogue.lock().map_err(|e| e.to_string())?;
            let inp = db.list_classification_inputs().map_err(|e| e.to_string())?;
            let thumbs = db.list_thumbnail_paths().unwrap_or_default();
            (inp, thumbs)
        };
        let total = inputs.len();
        if total == 0 {
            emit_intel(
                &window,
                "classify",
                label,
                100.0,
                "All items already classified.",
                start.elapsed().as_millis() as u64,
                true,
            );
            return Ok(IntelligenceSummary {
                classified: 0,
                ocr_processed: 0,
                exact_groups: 0,
                similar_groups: 0,
            });
        }
        let clip_dir = locate_model_dir(
            "clip_vit_b32",
            &thumb_cache,
            photoagent_intelligence::clip_tagger::clip_models_present,
        );
        let mut budget = photoagent_intelligence::gpu_pipeline::VramBudget::detect(
            photoagent_intelligence::gpu_pipeline::PowerProfile::Turbo,
        );

        let mut ocr_count = 0usize;
        if run_ocr {
            emit_intel(
                &window,
                "classify",
                label,
                5.0,
                "Running local OCR…",
                start.elapsed().as_millis() as u64,
                false,
            );
            let ocr_results: Vec<(String, String)> = inputs
                .par_iter()
                .filter(|inp| {
                    inp.ocr_text.is_none()
                        && (inp.mime_type == "image/png"
                            || inp.filename.to_ascii_lowercase().contains("screen")
                            || inp.filename.to_ascii_lowercase().contains("doc")
                            || inp.filename.to_ascii_lowercase().contains("receipt"))
                })
                .filter_map(|inp| {
                    photoagent_intelligence::extract_ocr_text(Path::new(&inp.path))
                        .map(|txt| (inp.media_id.clone(), txt))
                })
                .collect();
            if !ocr_results.is_empty() {
                let map: HashMap<&str, &str> = ocr_results
                    .iter()
                    .map(|(id, t)| (id.as_str(), t.as_str()))
                    .collect();
                for inp in inputs.iter_mut() {
                    if let Some(txt) = map.get(inp.media_id.as_str()) {
                        inp.ocr_text = Some((*txt).to_owned());
                    }
                }
                ocr_count = ocr_results.len();
                let mut db = catalogue.lock().map_err(|e| e.to_string())?;
                db.save_ocr_text_batch(&ocr_results)
                    .map_err(|e| e.to_string())?;
            }
        }

        let classified: Vec<_> = inputs
            .par_iter()
            .map(photoagent_intelligence::classify_image)
            .collect();

        // Save rule-classified items (Videos, Screenshots, Documents, etc.) immediately so only "Other" goes to GPU.
        let mut rule_batch = Vec::new();
        let mut need_clip = Vec::new();
        for (i, c) in classified.iter().enumerate() {
            if c.category == "Other"
                && !inputs[i].mime_type.starts_with("video/")
                && clip_dir.is_some()
            {
                need_clip.push(i);
            } else {
                rule_batch.push(c.clone());
            }
        }
        let mut cls_count = rule_batch.len();
        if !rule_batch.is_empty() {
            let mut db = catalogue.lock().map_err(|e| e.to_string())?;
            db.save_classifications_batch(&rule_batch)
                .map_err(|e| e.to_string())?;
        }

        if let Some(ref dir) = clip_dir {
            if !need_clip.is_empty() {
                emit_intel(
                    &window,
                    "classify",
                    label,
                    10.0,
                    "Waiting for GPU execution slot…",
                    start.elapsed().as_millis() as u64,
                    false,
                );
                let _gpu_permit = coordinator.acquire_gpu_blocking(&cancel_flag)?;
                emit_intel(
                    &window,
                    "classify",
                    label,
                    12.0,
                    format!("Loading GPU vision model for {} items…", need_clip.len()),
                    start.elapsed().as_millis() as u64,
                    false,
                );
                let items: Vec<(String, PathBuf, Option<String>)> = need_clip
                    .par_iter()
                    .map(|&i| {
                        let p = thumb_map
                            .get(&inputs[i].media_id)
                            .map(PathBuf::from)
                            .filter(|p| p.is_file())
                            .unwrap_or_else(|| PathBuf::from(&inputs[i].path));
                        (inputs[i].media_id.clone(), p, None)
                    })
                    .collect();
                match model_registry.with_clip_tagger(dir, |tagger| {
                    stream_clip_classify_to_db(
                        tagger,
                        &mut budget,
                        &catalogue,
                        &window,
                        &cancel_flag,
                        items,
                        "classify",
                        label,
                        15.0,
                        80.0,
                        start,
                    )
                }) {
                    Ok(n) => cls_count += n,
                    Err(e) => tracing::warn!(task = "classify", error = %e, "CLIP GPU run skipped"),
                }
            }
        }
        let elapsed_ms = start.elapsed().as_millis() as u64;
        let finished_msg = if cancel_flag.load(Ordering::Acquire) {
            format!("Cancelled ({cls_count}/{total} classified).")
        } else {
            format!("Classified {cls_count} item(s) ({ocr_count} OCR).")
        };
        emit_intel(
            &window,
            "classify",
            label,
            100.0,
            finished_msg,
            elapsed_ms,
            true,
        );
        tracing::info!(
            task = "intelligence",
            classified = cls_count,
            ocr_processed = ocr_count,
            elapsed_ms,
            "classification finished"
        );
        Ok(IntelligenceSummary {
            classified: cls_count,
            ocr_processed: ocr_count,
            exact_groups: 0,
            similar_groups: 0,
        })
    })
    .await
    .map_err(|e| format!("Classification failed: {e}"))?
}
#[tauri::command]
fn list_tags(state: State<'_, AppState>) -> Result<Vec<CategoryCount>, String> {
    state
        .read_catalogue
        .lock()
        .map_err(|e| e.to_string())?
        .list_tags()
        .map_err(|e| e.to_string())
}
#[tauri::command]
fn list_category_counts(state: State<'_, AppState>) -> Result<Vec<CategoryCount>, String> {
    state
        .read_catalogue
        .lock()
        .map_err(|e| e.to_string())?
        .list_category_counts()
        .map_err(|e| e.to_string())
}
#[derive(Serialize)]
struct FaceDetectorAvailability {
    scrfd_buffalo_l: bool,
    ultra_light_rfb_320: bool,
    pyramidbox_onnx: bool,
    windows_native: bool,
}
fn locate_model_dir(subdir: &str, face_cache: &Path, check: fn(&Path) -> bool) -> Option<PathBuf> {
    let mut candidates = vec![
        PathBuf::from("models").join(subdir),
        PathBuf::from("..").join("models").join(subdir),
    ];
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("models").join(subdir));
            candidates.push(dir.join("resources").join("models").join(subdir));
        }
    }
    if let Some(parent) = face_cache.parent() {
        candidates.push(parent.join("models").join(subdir));
    }
    candidates.into_iter().find(|p| check(p))
}
fn run_windows_face_fallback(
    rows: &[(String, String, Option<i64>)],
    face_cache: &Path,
) -> Vec<(String, Option<i64>, photoagent_intelligence::FaceCrop)> {
    rows.par_iter()
        .flat_map_iter(|(id, path, cap)| {
            let cap = *cap;
            photoagent_intelligence::detect_faces_with_crops(
                true,
                &id,
                Path::new(&path),
                face_cache,
            )
            .unwrap_or_default()
            .into_iter()
            .map(move |c| (id.clone(), cap, c))
        })
        .collect()
}
#[tauri::command]
fn get_face_detector_model(state: State<'_, AppState>) -> Result<String, String> {
    let val = state
        .read_catalogue
        .lock()
        .map_err(|e| e.to_string())?
        .get_setting("face_detector_model")
        .map_err(|e| e.to_string())?;
    Ok(
        photoagent_intelligence::onnx_faces::FaceDetectorModel::from_setting(val.as_deref())
            .as_str()
            .to_owned(),
    )
}
#[tauri::command]
fn set_face_detector_model(model: String, state: State<'_, AppState>) -> Result<(), String> {
    let parsed = photoagent_intelligence::onnx_faces::FaceDetectorModel::from_setting(Some(&model));
    state
        .catalogue
        .lock()
        .map_err(|e| e.to_string())?
        .set_setting("face_detector_model", parsed.as_str())
        .map_err(|e| e.to_string())
}
#[tauri::command]
fn get_face_detector_availability(state: State<'_, AppState>) -> FaceDetectorAvailability {
    let face_cache = state.thumb_cache.join("faces");
    FaceDetectorAvailability {
        scrfd_buffalo_l: locate_model_dir(
            "buffalo_l",
            &face_cache,
            photoagent_intelligence::onnx_faces::models_present,
        )
        .is_some(),
        ultra_light_rfb_320: locate_model_dir(
            "ultra_light",
            &face_cache,
            photoagent_intelligence::onnx_faces::ultra_light_present,
        )
        .is_some(),
        pyramidbox_onnx: locate_model_dir(
            "pyramidbox",
            &face_cache,
            photoagent_intelligence::onnx_faces::pyramidbox_present,
        )
        .is_some(),
        windows_native: cfg!(windows),
    }
}
#[tauri::command]
fn get_face_processing_enabled(state: State<'_, AppState>) -> Result<bool, String> {
    let val = state
        .read_catalogue
        .lock()
        .map_err(|e| e.to_string())?
        .get_setting("face_processing_enabled")
        .map_err(|e| e.to_string())?;
    Ok(val.as_deref() == Some("true"))
}
#[tauri::command]
fn set_face_processing_enabled(enabled: bool, state: State<'_, AppState>) -> Result<(), String> {
    state
        .catalogue
        .lock()
        .map_err(|e| e.to_string())?
        .set_setting(
            "face_processing_enabled",
            if enabled { "true" } else { "false" },
        )
        .map_err(|e| e.to_string())
}
#[derive(Serialize)]
struct FaceDetectionSummary {
    scanned_images: usize,
    detected: usize,
    attached_to_existing: usize,
    clusters: usize,
    unassigned: usize,
    non_living_rejected: usize,
    suggestions: usize,
    model_version: String,
    elapsed_ms: u64,
}
#[derive(Serialize, Clone)]
struct FaceDetectionProgress {
    stage: usize,
    total_stages: usize,
    stage_name: String,
    percent: f64,
    completed_items: usize,
    total_items: usize,
    faces_found: usize,
    non_living_rejected: usize,
    elapsed_ms: u64,
    eta_seconds: Option<u64>,
    current_file: String,
    message: String,
    completed: bool,
}
fn prefetch_and_run_faces<F>(
    rows: &[(String, String, Option<i64>)],
    max_dim: u32,
    cancel_flag: &AtomicBool,
    mut on_decoded: F,
) -> bool
where
    F: FnMut(usize, &str, &str, Option<i64>, Option<photoagent_intelligence::RgbImage>),
{
    let total = rows.len();
    if total == 0 {
        return false;
    }
    let is_hdd = photoagent_filesystem::drive_is_hdd(Path::new(&rows[0].1));
    let workers = if is_hdd {
        2
    } else {
        std::thread::available_parallelism()
            .map(|n| n.get().clamp(2, 6))
            .unwrap_or(4)
    }
    .min(total);
    let next_idx = AtomicUsize::new(0);
    let (tx, rx) =
        std::sync::mpsc::sync_channel::<(usize, Option<photoagent_intelligence::RgbImage>)>(32);

    std::thread::scope(|scope| {
        scope.spawn(move || {
            std::thread::scope(|inner| {
                for _ in 0..workers {
                    let next_idx = &next_idx;
                    let tx = tx.clone();
                    inner.spawn(move || loop {
                        if cancel_flag.load(Ordering::Acquire) {
                            break;
                        }
                        let idx = next_idx.fetch_add(1, Ordering::Relaxed);
                        if idx >= total {
                            break;
                        }
                        let rgb = photoagent_intelligence::onnx_faces::decode_rgb_max_dim(
                            Path::new(&rows[idx].1),
                            max_dim,
                        );
                        if tx.send((idx, rgb)).is_err() {
                            break;
                        }
                    });
                }
                drop(tx);
            });
        });

        for (done_count, (idx, rgb)) in rx.into_iter().enumerate() {
            if cancel_flag.load(Ordering::Acquire) {
                return true;
            }
            let (ref id, ref path, cap) = rows[idx];
            on_decoded(done_count, id, path, cap, rgb);
        }
        false
    })
}
#[tauri::command]
async fn run_face_detection(
    force_rescan: Option<bool>,
    window: tauri::Window,
    state: State<'_, AppState>,
) -> Result<FaceDetectionSummary, String> {
    let catalogue = Arc::clone(&state.catalogue);
    let read_catalogue = Arc::clone(&state.read_catalogue);
    let cancel_flag = intel_cancel_flag(&state.intel_cancels, "faces", true);
    let face_cache = state.thumb_cache.join("faces");
    let force_rescan = force_rescan.unwrap_or(false);
    let supervisor = Arc::clone(&state.supervisor);
    let coordinator = Arc::clone(&state.coordinator);
    tauri::async_runtime::spawn_blocking(move || {
        let _task_guard = supervisor.register("faces", Arc::clone(&cancel_flag))?;
        let _gpu_permit = coordinator.acquire_gpu_blocking(&cancel_flag)?;
        let total_start = Instant::now();
        let emit_progress = |p: FaceDetectionProgress| {
            emit_intel(
                &window,
                "faces",
                "Face Detection",
                p.percent,
                &p.message,
                p.elapsed_ms,
                p.completed && p.stage == p.total_stages,
            );
            let _ = window.emit("face-detection-progress", p);
        };

        let enabled = read_catalogue
            .lock()
            .map_err(|e| e.to_string())?
            .get_setting("face_processing_enabled")
            .map_err(|e| e.to_string())?
            .as_deref()
            == Some("true");
        if !enabled {
            return Err("Face processing is disabled. Enable it explicitly first.".to_owned());
        }

        if force_rescan {
            catalogue
                .lock()
                .map_err(|e| e.to_string())?
                .clear_all_face_data()
                .map_err(|e| e.to_string())?;
        }

        emit_progress(FaceDetectionProgress {
            stage: 1,
            total_stages: 4,
            stage_name: "Stage 1/4: Loading model & checking unscanned photos".to_owned(),
            percent: 0.0,
            completed_items: 0,
            total_items: 0,
            faces_found: 0,
            non_living_rejected: 0,
            elapsed_ms: total_start.elapsed().as_millis() as u64,
            eta_seconds: None,
            current_file: String::new(),
            message: "Checking which photos are new or unscanned…".to_owned(),
            completed: false,
        });

        let selected_model = {
            let val = read_catalogue
                .lock()
                .map_err(|e| e.to_string())?
                .get_setting("face_detector_model")
                .map_err(|e| e.to_string())?;
            photoagent_intelligence::onnx_faces::FaceDetectorModel::from_setting(val.as_deref())
        };
        let rows = read_catalogue
            .lock()
            .map_err(|e| e.to_string())?
            .list_unscanned_media_for_faces(selected_model.as_str())
            .map_err(|e| e.to_string())?;
        let total_items = rows.len();

        if total_items == 0 {
            let elapsed_ms = total_start.elapsed().as_millis() as u64;
            emit_progress(FaceDetectionProgress {
                stage: 4,
                total_stages: 4,
                stage_name: "Stage 4/4: Up to date".to_owned(),
                percent: 100.0,
                completed_items: 0,
                total_items: 0,
                faces_found: 0,
                non_living_rejected: 0,
                elapsed_ms,
                eta_seconds: Some(0),
                current_file: String::new(),
                message: "All photos already scanned — 0 new images to process.".to_owned(),
                completed: true,
            });
            return Ok(FaceDetectionSummary {
                scanned_images: 0,
                detected: 0,
                attached_to_existing: 0,
                clusters: 0,
                unassigned: 0,
                non_living_rejected: 0,
                suggestions: 0,
                model_version: selected_model.as_str().to_owned(),
                elapsed_ms,
            });
        }

        let buffalo_dir = locate_model_dir(
            "buffalo_l",
            &face_cache,
            photoagent_intelligence::onnx_faces::models_present,
        );

        let stage1_ms = total_start.elapsed().as_millis() as u64;
        emit_progress(FaceDetectionProgress {
            stage: 1,
            total_stages: 4,
            stage_name: "Stage 1/4: Loading model & media list".to_owned(),
            percent: 8.0,
            completed_items: 0,
            total_items,
            faces_found: 0,
            non_living_rejected: 0,
            elapsed_ms: stage1_ms,
            eta_seconds: None,
            current_file: String::new(),
            message: format!(
                "Stage 1 complete ({:.1}s): Loaded {} detector for {} image(s).",
                stage1_ms as f64 / 1000.0,
                selected_model.as_str(),
                total_items
            ),
            completed: true,
        });

        let stage2_start = Instant::now();
        let mut last_emit = Instant::now() - Duration::from_secs(1);
        let mut living_so_far = 0usize;
        let mut non_living_so_far = 0usize;

        let mut record_crops = |done_idx: usize,
                                path: &str,
                                crops: Vec<photoagent_intelligence::FaceCrop>,
                                id: &str,
                                cap: Option<i64>,
                                out: &mut Vec<(String, Option<i64>, photoagent_intelligence::FaceCrop)>| {
            for c in crops {
                if c.entity_type
                    == photoagent_intelligence::stage0_liveness::LivenessVerdict::NonLiving
                {
                    non_living_so_far += 1;
                } else {
                    living_so_far += 1;
                }
                out.push((id.to_owned(), cap, c));
            }
            let completed = done_idx + 1;
            if completed == 1 || completed == total_items || last_emit.elapsed() >= Duration::from_millis(150) {
                last_emit = Instant::now();
                let s2_secs = stage2_start.elapsed().as_secs_f64();
                let eta_seconds = if completed > 0 && completed < total_items && s2_secs > 0.05 {
                    let per_item = s2_secs / completed as f64;
                    Some(((total_items - completed) as f64 * per_item).ceil() as u64)
                } else {
                    Some(0)
                };
                let fname = Path::new(path)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or(path)
                    .to_owned();
                let pct = 8.0 + (completed as f64 / total_items.max(1) as f64) * 76.0;
                emit_progress(FaceDetectionProgress {
                    stage: 2,
                    total_stages: 4,
                    stage_name: "Stage 2/4: Detecting living faces & extracting embeddings".to_owned(),
                    percent: pct,
                    completed_items: completed,
                    total_items,
                    faces_found: living_so_far,
                    non_living_rejected: non_living_so_far,
                    elapsed_ms: total_start.elapsed().as_millis() as u64,
                    eta_seconds,
                    current_file: fname.clone(),
                    message: format!(
                        "Scanning {completed}/{total_items} ({fname}) — {living_so_far} living, {non_living_so_far} non-living rejected"
                    ),
                    completed: false,
                });
            }
        };

        let detected: Vec<(String, Option<i64>, photoagent_intelligence::FaceCrop)> = match selected_model {
            photoagent_intelligence::onnx_faces::FaceDetectorModel::WindowsNative => {
                let res = run_windows_face_fallback(&rows, &face_cache);
                living_so_far = res
                    .iter()
                    .filter(|(_, _, c)| {
                        c.entity_type
                            != photoagent_intelligence::stage0_liveness::LivenessVerdict::NonLiving
                    })
                    .count();
                non_living_so_far = res.len().saturating_sub(living_so_far);
                res
            }
            photoagent_intelligence::onnx_faces::FaceDetectorModel::UltraLightRfb320 => {
                let ul_dir = locate_model_dir(
                    "ultra_light",
                    &face_cache,
                    photoagent_intelligence::onnx_faces::ultra_light_present,
                )
                .ok_or_else(|| {
                    "Ultra-Light RFB-320 model not found in models/ultra_light/version-RFB-320.onnx"
                        .to_owned()
                })?;
                let mut engine = photoagent_intelligence::onnx_faces::UltraLightEngine::load(
                    &ul_dir,
                    buffalo_dir.as_deref(),
                )?;
                let mut out = Vec::new();
                prefetch_and_run_faces(&rows, 1024, &cancel_flag, |done_idx, id, path, cap, rgb| {
                    let crops = match rgb {
                        Some(ref img) => match engine.detect_and_embed_rgb(
                            id,
                            img,
                            &face_cache,
                            photoagent_intelligence::onnx_faces::DEFAULT_ULTRA_LIGHT_SCORE_THRESH,
                        ) {
                            Ok(c) => c,
                            Err(err) => {
                                tracing::warn!(task = "faces", media_id = %id, error = %err, "Ultra-Light detection failed");
                                Vec::new()
                            }
                        },
                        None => Vec::new(),
                    };
                    record_crops(done_idx, path, crops, id, cap, &mut out);
                });
                out
            }
            photoagent_intelligence::onnx_faces::FaceDetectorModel::PyramidBoxOnnx => {
                let pb_dir = locate_model_dir(
                    "pyramidbox",
                    &face_cache,
                    photoagent_intelligence::onnx_faces::pyramidbox_present,
                )
                .ok_or_else(|| {
                    "PyramidBox ONNX not found. Export Baidu PyramidBox (PaddlePaddle) via `paddle2onnx` to models/pyramidbox/pyramidbox.onnx."
                        .to_owned()
                })?;
                let mut engine = photoagent_intelligence::onnx_faces::PyramidBoxEngine::load(
                    &pb_dir,
                    buffalo_dir.as_deref(),
                )?;
                let mut out = Vec::new();
                prefetch_and_run_faces(&rows, 1280, &cancel_flag, |done_idx, id, path, cap, rgb| {
                    let crops = match rgb {
                        Some(ref img) => match engine.detect_and_embed_rgb(
                            id,
                            img,
                            &face_cache,
                            photoagent_intelligence::onnx_faces::DEFAULT_PYRAMIDBOX_SCORE_THRESH,
                        ) {
                            Ok(c) => c,
                            Err(err) => {
                                tracing::warn!(task = "faces", media_id = %id, error = %err, "PyramidBox detection failed");
                                Vec::new()
                            }
                        },
                        None => Vec::new(),
                    };
                    record_crops(done_idx, path, crops, id, cap, &mut out);
                });
                out
            }
            photoagent_intelligence::onnx_faces::FaceDetectorModel::ScrfdBuffaloL => {
                match buffalo_dir {
                    Some(dir) => match photoagent_intelligence::onnx_faces::OnnxFaceEngine::load(&dir) {
                        Ok(mut engine) => {
                            tracing::info!(
                                task = "faces",
                                models_dir = %dir.display(),
                                provider = engine.provider(),
                                "running SCRFD + ArcFace face detection"
                            );
                            let mut out = Vec::new();
                            prefetch_and_run_faces(&rows, 1280, &cancel_flag, |done_idx, id, path, cap, rgb| {
                                let crops = match rgb {
                                    Some(ref img) => match engine.detect_and_embed_rgb(
                                        id,
                                        img,
                                        &face_cache,
                                        photoagent_intelligence::onnx_faces::DEFAULT_SCRFD_SCORE_THRESH,
                                    ) {
                                        Ok(c) => c,
                                        Err(err) => {
                                            tracing::warn!(task = "faces", media_id = %id, error = %err, "ONNX face detection failed for image");
                                            Vec::new()
                                        }
                                    },
                                    None => Vec::new(),
                                };
                                record_crops(done_idx, path, crops, id, cap, &mut out);
                            });
                            out
                        }
                        Err(err) => {
                            tracing::warn!(task = "faces", error = %err, "falling back to Windows FaceDetector");
                            run_windows_face_fallback(&rows, &face_cache)
                        }
                    },
                    None => {
                        tracing::warn!(task = "faces", "buffalo_l ONNX models not found, falling back to Windows FaceDetector");
                        run_windows_face_fallback(&rows, &face_cache)
                    }
                }
            }
        };

        let stage2_ms = stage2_start.elapsed().as_millis() as u64;
        emit_progress(FaceDetectionProgress {
            stage: 2,
            total_stages: 4,
            stage_name: "Stage 2/4: Detecting living faces & extracting embeddings".to_owned(),
            percent: 84.0,
            completed_items: total_items,
            total_items,
            faces_found: living_so_far,
            non_living_rejected: non_living_so_far,
            elapsed_ms: total_start.elapsed().as_millis() as u64,
            eta_seconds: Some(0),
            current_file: String::new(),
            message: format!(
                "Stage 2 complete ({:.1}s): Found {living_so_far} living face(s), rejected {non_living_so_far} non-living.",
                stage2_ms as f64 / 1000.0
            ),
            completed: true,
        });

        let non_living_rejected = detected
            .iter()
            .filter(|(_, _, c)| {
                c.entity_type == photoagent_intelligence::stage0_liveness::LivenessVerdict::NonLiving
            })
            .count();

        let mut records = Vec::new();
        let mut nodes = Vec::new();
        for (media_id, capture_at, crop) in detected {
            let is_non_living = crop.entity_type
                == photoagent_intelligence::stage0_liveness::LivenessVerdict::NonLiving;
            if is_non_living {
                continue;
            }
            let b = &crop.bounds;
            let packed = format!(
                "{},{},{},{}|{}",
                b.x,
                b.y,
                b.width,
                b.height,
                crop.crop_path.to_string_lossy()
            );
            let face_id = uuid::Uuid::new_v4().to_string();
            nodes.push(photoagent_clustering::FaceNode {
                face_id: face_id.clone(),
                media_id: media_id.clone(),
                embedding: crop.descriptor.clone(),
                quality_score: crop.quality_score,
                is_core: crop.is_core,
                signals: photoagent_clustering::FaceSignals {
                    periocular_embedding: crop.periocular_descriptor.clone(),
                    yaw_angle: crop.yaw_angle,
                    capture_at,
                    age_estimate: None,
                    male_prob: None,
                    is_non_living: false,
                },
            });
            records.push(FaceDetectionRecord {
                face_id,
                media_id,
                bounds_with_crop: packed,
                model_version: crop.model_version.to_owned(),
                embedding: crop.descriptor,
                quality_score: crop.quality_score,
                is_core: crop.is_core,
                yaw_angle: crop.yaw_angle,
            });
        }

        // Use calibrated thresholds for the active embedding model.
        let model_version = records
            .first()
            .map(|r| r.model_version.clone())
            .unwrap_or_else(|| photoagent_intelligence::LOCAL_DESCRIPTOR_MODEL.to_owned());
        let cfg = if model_version.ends_with("luma8x8_v1") {
            photoagent_clustering::ClusterConfig::for_local_descriptor()
        } else {
            photoagent_clustering::ClusterConfig::default()
        };

        emit_progress(FaceDetectionProgress {
            stage: 3,
            total_stages: 4,
            stage_name: "Stage 3/4: Matching existing people & clustering new faces".to_owned(),
            percent: 88.0,
            completed_items: total_items,
            total_items,
            faces_found: records.len(),
            non_living_rejected,
            elapsed_ms: total_start.elapsed().as_millis() as u64,
            eta_seconds: Some(0),
            current_file: String::new(),
            message: format!(
                "Comparing {} new face(s) against existing person prototypes, then clustering remaining faces…",
                records.len()
            ),
            completed: false,
        });
        let stage3_start = Instant::now();
        let existing_db = read_catalogue
            .lock()
            .map_err(|e| e.to_string())?
            .load_existing_person_clusters()
            .map_err(|e| e.to_string())?;
        let mut existing_refs: Vec<photoagent_clustering::ExistingPersonRef> = existing_db
            .into_iter()
            .map(|e| photoagent_clustering::ExistingPersonRef {
                person_id: e.person_id,
                media_ids: e.media_ids,
                prototypes: e.prototypes,
            })
            .collect();

        // Auto-merge >= 75%, ask for 70%–75%, reject < 70%.
        let mut match_cfg = cfg.clone();
        match_cfg.assign_threshold = 0.75;
        match_cfg.core_merge_threshold = 0.75;
        match_cfg.suggest_min_threshold = 0.70;

        let inc_match = photoagent_clustering::match_against_existing_prototypes(
            &nodes,
            &mut existing_refs,
            &match_cfg,
        );
        let attached_records: Vec<(String, FaceDetectionRecord)> = inc_match
            .attached
            .iter()
            .map(|(pid, idx)| (pid.clone(), records[*idx].clone()))
            .collect();

        let unmatched_nodes: Vec<photoagent_clustering::FaceNode> = inc_match
            .unmatched
            .iter()
            .map(|&i| nodes[i].clone())
            .collect();
        let unmatched_records: Vec<FaceDetectionRecord> = inc_match
            .unmatched
            .iter()
            .map(|&i| records[i].clone())
            .collect();

        let result = photoagent_clustering::cluster_faces_cancellable(
            &unmatched_nodes,
            &match_cfg,
            Some(&cancel_flag),
        );
        let cross_suggestions = photoagent_clustering::suggest_merges_with_existing(
            &result.clusters,
            &existing_refs,
            &match_cfg,
        );
        let stage3_ms = stage3_start.elapsed().as_millis() as u64;

        emit_progress(FaceDetectionProgress {
            stage: 3,
            total_stages: 4,
            stage_name: "Stage 3/4: Matching existing people & clustering new faces".to_owned(),
            percent: 94.0,
            completed_items: total_items,
            total_items,
            faces_found: records.len(),
            non_living_rejected,
            elapsed_ms: total_start.elapsed().as_millis() as u64,
            eta_seconds: Some(0),
            current_file: String::new(),
            message: format!(
                "Stage 3 complete ({:.2}s): {} matched existing people, {} new cluster(s), {} unassigned, {} merge suggestion(s).",
                stage3_ms as f64 / 1000.0,
                attached_records.len(),
                result.clusters.len(),
                result.unassigned.len(),
                result.merge_suggestions.len() + cross_suggestions.len()
            ),
            completed: true,
        });

        let cluster_records: Vec<FaceClusterRecord> = result
            .clusters
            .iter()
            .map(|c| FaceClusterRecord {
                faces: c
                    .face_indices
                    .iter()
                    .map(|&i| unmatched_records[i].clone())
                    .collect(),
                prototypes: c.prototypes.clone(),
            })
            .collect();
        let unassigned_records: Vec<FaceDetectionRecord> = result
            .unassigned
            .iter()
            .map(|&i| unmatched_records[i].clone())
            .collect();
        let suggestion_records: Vec<MergeSuggestionRecord> = result
            .merge_suggestions
            .iter()
            .map(|s| MergeSuggestionRecord {
                cluster_a: s.person_a,
                cluster_b: s.person_b,
                similarity: s.similarity,
            })
            .collect();

        emit_progress(FaceDetectionProgress {
            stage: 4,
            total_stages: 4,
            stage_name: "Stage 4/4: Saving to catalogue".to_owned(),
            percent: 96.0,
            completed_items: total_items,
            total_items,
            faces_found: records.len(),
            non_living_rejected,
            elapsed_ms: total_start.elapsed().as_millis() as u64,
            eta_seconds: Some(0),
            current_file: String::new(),
            message: "Appending new faces, clusters, and scan checkpoints to SQLite…".to_owned(),
            completed: false,
        });
        let stage4_start = Instant::now();
        let scanned_ids: Vec<String> = rows.iter().map(|(id, _, _)| id.clone()).collect();
        {
            let mut db = catalogue.lock().map_err(|e| e.to_string())?;
            db.append_face_clustering_result(
                &attached_records,
                &cluster_records,
                &unassigned_records,
                &suggestion_records,
                &cross_suggestions,
                &scanned_ids,
                selected_model.as_str(),
            )
            .map_err(|e| e.to_string())?;
            let _ = db.enforce_merge_thresholds(0.75, 0.70);
        }
        let stage4_ms = stage4_start.elapsed().as_millis() as u64;
        let total_ms = total_start.elapsed().as_millis() as u64;

        emit_progress(FaceDetectionProgress {
            stage: 4,
            total_stages: 4,
            stage_name: "Stage 4/4: Saving to catalogue".to_owned(),
            percent: 100.0,
            completed_items: total_items,
            total_items,
            faces_found: records.len(),
            non_living_rejected,
            elapsed_ms: total_ms,
            eta_seconds: Some(0),
            current_file: String::new(),
            message: format!(
                "Stage 4 complete ({:.2}s): Finished in {:.1}s total.",
                stage4_ms as f64 / 1000.0,
                total_ms as f64 / 1000.0
            ),
            completed: true,
        });

        let summary = FaceDetectionSummary {
            scanned_images: total_items,
            detected: records.len(),
            attached_to_existing: attached_records.len(),
            clusters: cluster_records.len(),
            unassigned: unassigned_records.len(),
            non_living_rejected,
            suggestions: suggestion_records.len() + cross_suggestions.len(),
            model_version: model_version.clone(),
            elapsed_ms: total_ms,
        };

        tracing::info!(
            task = "faces",
            model = %model_version,
            scanned_images = summary.scanned_images,
            detected = summary.detected,
            attached_to_existing = summary.attached_to_existing,
            new_clusters = summary.clusters,
            unassigned = summary.unassigned,
            non_living_rejected = summary.non_living_rejected,
            suggestions = summary.suggestions,
            elapsed_ms = summary.elapsed_ms,
            "incremental face clustering finished"
        );
        Ok(summary)
    })
    .await
    .map_err(|e| format!("Face detection failed: {e}"))?
}
#[tauri::command]
fn list_merge_suggestions(state: State<'_, AppState>) -> Result<Vec<MergeSuggestionView>, String> {
    {
        if let Ok(mut db) = state.catalogue.lock() {
            let _ = db.enforce_merge_thresholds(0.75, 0.70);
        }
    }
    state
        .read_catalogue
        .lock()
        .map_err(|e| e.to_string())?
        .list_merge_suggestions()
        .map_err(|e| e.to_string())
}
#[tauri::command]
fn resolve_merge_suggestion(
    person_a: String,
    person_b: String,
    accept: bool,
    state: State<'_, AppState>,
) -> Result<(), String> {
    state
        .catalogue
        .lock()
        .map_err(|e| e.to_string())?
        .resolve_merge_suggestion(&person_a, &person_b, accept)
        .map_err(|e| e.to_string())
}
#[tauri::command]
fn dismiss_all_merge_suggestions(state: State<'_, AppState>) -> Result<(), String> {
    state
        .catalogue
        .lock()
        .map_err(|e| e.to_string())?
        .dismiss_all_merge_suggestions()
        .map_err(|e| e.to_string())
}
#[tauri::command]
fn get_unassigned_face_count(state: State<'_, AppState>) -> Result<i64, String> {
    state
        .read_catalogue
        .lock()
        .map_err(|e| e.to_string())?
        .unassigned_face_count()
        .map_err(|e| e.to_string())
}
#[tauri::command]
fn list_people(state: State<'_, AppState>) -> Result<Vec<PersonView>, String> {
    state
        .read_catalogue
        .lock()
        .map_err(|e| e.to_string())?
        .list_people()
        .map_err(|e| e.to_string())
}
#[tauri::command]
fn rename_person(
    person_id: String,
    name: String,
    state: State<'_, AppState>,
) -> Result<(), String> {
    state
        .catalogue
        .lock()
        .map_err(|e| e.to_string())?
        .rename_person(&person_id, &name)
        .map_err(|e| e.to_string())
}
#[tauri::command]
fn merge_people(
    target_id: String,
    source_ids: Vec<String>,
    state: State<'_, AppState>,
) -> Result<(), String> {
    state
        .catalogue
        .lock()
        .map_err(|e| e.to_string())?
        .merge_people(&target_id, &source_ids)
        .map_err(|e| e.to_string())
}
#[tauri::command]
async fn generate_organise_plan(
    root_id: Option<String>,
    auto_execute: Option<bool>,
    window: tauri::Window,
    state: State<'_, AppState>,
) -> Result<OrganisePlanSummary, String> {
    let catalogue = Arc::clone(&state.catalogue);
    let read_catalogue = Arc::clone(&state.read_catalogue);
    let watcher_paused = Arc::clone(&state.watcher_paused);
    let cancel_flag = intel_cancel_flag(&state.intel_cancels, "organiser", true);
    let thumb_cache = state.thumb_cache.clone();
    let auto_exec = auto_execute.unwrap_or(false);
    let supervisor = Arc::clone(&state.supervisor);
    let coordinator = Arc::clone(&state.coordinator);
    let model_registry = Arc::clone(&state.model_registry);

    tauri::async_runtime::spawn_blocking(move || {
        let _task_guard = supervisor.register("organiser", Arc::clone(&cancel_flag))?;
        let start = Instant::now();
        emit_intel(
            &window,
            "organiser",
            "AI Organiser",
            0.0,
            "Scanning folder structure…",
            0,
            false,
        );

        // 1. Run CLIP ViT-B/32 semantic tagging on images when available
        let clip_dir = locate_model_dir(
            "clip_vit_b32",
            &thumb_cache,
            photoagent_intelligence::clip_tagger::clip_models_present,
        );
        let raw_inputs = read_catalogue
            .lock()
            .map_err(|e| e.to_string())?
            .list_organise_inputs(root_id.as_deref())
            .map_err(|e| e.to_string())?;
        if cancel_flag.load(Ordering::Acquire) {
            emit_intel(
                &window,
                "organiser",
                "AI Organiser",
                100.0,
                "Cancelled.",
                start.elapsed().as_millis() as u64,
                true,
            );
            return Ok(OrganisePlanSummary {
                scanned: raw_inputs.len(),
                preserved_custom_folders: 0,
                proposed_count: 0,
            });
        }

        let year_tag_for = |cap: Option<i64>, mod_at: Option<i64>| -> String {
            photoagent_organiser::year_folder(cap.or(mod_at))
        };

        let mut cls_updates = Vec::new();
        let mut tag_updates = Vec::new();

        // Videos skip CLIP/similarity and are tagged directly as ["Video", "<Year>"].
        for inp in raw_inputs
            .iter()
            .filter(|i| i.tags.is_empty() && i.mime_type.starts_with("video/"))
        {
            let yr = year_tag_for(inp.capture_at, inp.modified_at);
            cls_updates.push(photoagent_intelligence::ClassificationResult {
                media_id: inp.media_id.clone(),
                category: "Video".to_owned(),
                confidence: 1.0,
            });
            tag_updates.push((inp.media_id.clone(), vec!["Video".to_owned(), yr]));
        }

        // Flush initial video tags right away
        if !cls_updates.is_empty() {
            let mut db = catalogue.lock().map_err(|e| e.to_string())?;
            let _ = db.save_classifications_batch(&cls_updates);
            let _ = db.save_ai_tags_batch(&tag_updates);
            cls_updates.clear();
            tag_updates.clear();
        }

        if let Some(dir) = clip_dir {
            let thumb_map = read_catalogue
                .lock()
                .map_err(|e| e.to_string())?
                .list_thumbnail_paths()
                .unwrap_or_default();
            let items: Vec<(String, PathBuf, Option<String>)> = raw_inputs
                .par_iter()
                .filter(|i| i.tags.is_empty() && !i.mime_type.starts_with("video/"))
                .map(|inp| {
                    let p = thumb_map
                        .get(&inp.media_id)
                        .map(PathBuf::from)
                        .filter(|p| p.is_file())
                        .unwrap_or_else(|| inp.source_path.clone());
                    (
                        inp.media_id.clone(),
                        p,
                        Some(year_tag_for(inp.capture_at, inp.modified_at)),
                    )
                })
                .collect();
            if !items.is_empty() {
                let _gpu_permit = coordinator.acquire_gpu_blocking(&cancel_flag)?;
                let mut budget = photoagent_intelligence::gpu_pipeline::VramBudget::detect(
                    photoagent_intelligence::gpu_pipeline::PowerProfile::Turbo,
                );
                let _ = model_registry.with_clip_tagger(&dir, |tagger| {
                    stream_clip_classify_to_db(
                        tagger,
                        &mut budget,
                        &catalogue,
                        &window,
                        &cancel_flag,
                        items,
                        "organiser",
                        "AI Organiser (CLIP)",
                        10.0,
                        70.0,
                        start,
                    )
                });
            }
            if cancel_flag.load(Ordering::Acquire) {
                emit_intel(
                    &window,
                    "organiser",
                    "AI Organiser (CLIP)",
                    100.0,
                    "Cancelled.",
                    start.elapsed().as_millis() as u64,
                    true,
                );
                return Ok(OrganisePlanSummary {
                    scanned: raw_inputs.len(),
                    preserved_custom_folders: 0,
                    proposed_count: 0,
                });
            }
        }

        // 2. Reload enriched inputs (with CLIP tags + named people) & build holistic plan
        emit_intel(
            &window,
            "organiser",
            "AI Organiser",
            85.0,
            "Building holistic folder structure…",
            start.elapsed().as_millis() as u64,
            false,
        );
        let inputs = read_catalogue
            .lock()
            .map_err(|e| e.to_string())?
            .list_organise_inputs(root_id.as_deref())
            .map_err(|e| e.to_string())?;
        let (summary, moves) = build_organise_plan(&inputs);
        {
            let mut db = catalogue.lock().map_err(|e| e.to_string())?;
            db.save_organise_plan(&moves).map_err(|e| e.to_string())?;
            if auto_exec && !moves.is_empty() {
                emit_intel(
                    &window,
                    "organiser",
                    "AI Organiser",
                    92.0,
                    format!("Moving {} file(s) into holistic folders…", moves.len()),
                    start.elapsed().as_millis() as u64,
                    false,
                );
                watcher_paused.store(true, Ordering::Release);
                let _pause_guard = WatcherPauseGuard(Arc::clone(&watcher_paused));
                db.approve_all_organise_items().map_err(|e| e.to_string())?;
                let approved = db
                    .list_approved_organise_items()
                    .map_err(|e| e.to_string())?;
                let move_inputs: Vec<(String, PathBuf, PathBuf)> = approved
                    .into_iter()
                    .map(|(plan_id, _mid, src, dst)| (plan_id, src, dst))
                    .collect();
                let (moved, _errors) = execute_file_moves(&move_inputs);
                let batch_id = uuid::Uuid::new_v4().to_string();
                if !moved.is_empty() {
                    db.record_executed_organise_moves(&moved, &batch_id)
                        .map_err(|e| e.to_string())?;
                }
            }
        }
        let elapsed_ms = start.elapsed().as_millis() as u64;
        emit_intel(
            &window,
            "organiser",
            "AI Organiser",
            100.0,
            if auto_exec {
                format!(
                    "Organised {} file(s) in {:.1}s.",
                    summary.proposed_count,
                    elapsed_ms as f64 / 1000.0
                )
            } else {
                format!(
                    "Preview ready: {} file(s) grouped in {:.1}s.",
                    summary.proposed_count,
                    elapsed_ms as f64 / 1000.0
                )
            },
            elapsed_ms,
            true,
        );
        Ok(summary)
    })
    .await
    .map_err(|e| format!("Organise plan failed: {e}"))?
}
#[tauri::command]
fn list_organise_plan(state: State<'_, AppState>) -> Result<Vec<OrganisePlanItemView>, String> {
    state
        .read_catalogue
        .lock()
        .map_err(|e| e.to_string())?
        .list_organise_plan()
        .map_err(|e| e.to_string())
}
#[tauri::command]
fn update_organise_item(
    id: String,
    status: String,
    custom_dest: Option<String>,
    state: State<'_, AppState>,
) -> Result<(), String> {
    state
        .catalogue
        .lock()
        .map_err(|e| e.to_string())?
        .update_organise_item(&id, &status, custom_dest.as_deref())
        .map_err(|e| e.to_string())
}
#[tauri::command]
fn approve_all_organise_items(state: State<'_, AppState>) -> Result<(), String> {
    state
        .catalogue
        .lock()
        .map_err(|e| e.to_string())?
        .approve_all_organise_items()
        .map_err(|e| e.to_string())
}
#[tauri::command]
async fn execute_organise_plan(state: State<'_, AppState>) -> Result<ExecuteMovesResult, String> {
    let catalogue = Arc::clone(&state.catalogue);
    let watcher_paused = Arc::clone(&state.watcher_paused);
    tauri::async_runtime::spawn_blocking(move || {
        watcher_paused.store(true, Ordering::Release);
        let _pause_guard = WatcherPauseGuard(Arc::clone(&watcher_paused));
        let approved = catalogue
            .lock()
            .map_err(|e| e.to_string())?
            .list_approved_organise_items()
            .map_err(|e| e.to_string())?;
        let move_inputs: Vec<(String, PathBuf, PathBuf)> = approved
            .into_iter()
            .map(|(plan_id, _mid, src, dst)| (plan_id, src, dst))
            .collect();
        let (moved, errors) = execute_file_moves(&move_inputs);
        let batch_id = uuid::Uuid::new_v4().to_string();
        let moved_count = moved.len();
        if !moved.is_empty() {
            catalogue
                .lock()
                .map_err(|e| e.to_string())?
                .record_executed_organise_moves(&moved, &batch_id)
                .map_err(|e| e.to_string())?;
        }
        tracing::info!(
            task = "organiser_execute",
            batch_id = %batch_id,
            moved = moved_count,
            failed = errors.len(),
            "executed approved organiser moves"
        );
        Ok(ExecuteMovesResult {
            batch_id,
            moved: moved_count,
            failed: errors.len(),
            errors,
        })
    })
    .await
    .map_err(|e| format!("Organise execution failed: {e}"))?
}
#[tauri::command]
fn list_organise_batches(state: State<'_, AppState>) -> Result<Vec<OrganiseBatchView>, String> {
    state
        .read_catalogue
        .lock()
        .map_err(|e| e.to_string())?
        .list_organise_batches()
        .map_err(|e| e.to_string())
}
#[tauri::command]
async fn rollback_organise_batch(
    batch_id: String,
    state: State<'_, AppState>,
) -> Result<ExecuteMovesResult, String> {
    let catalogue = Arc::clone(&state.catalogue);
    let watcher_paused = Arc::clone(&state.watcher_paused);
    tauri::async_runtime::spawn_blocking(move || {
        watcher_paused.store(true, Ordering::Release);
        let _pause_guard = WatcherPauseGuard(Arc::clone(&watcher_paused));
        let items = catalogue
            .lock()
            .map_err(|e| e.to_string())?
            .list_batch_moves_for_rollback(&batch_id)
            .map_err(|e| e.to_string())?;
        let move_inputs: Vec<(String, PathBuf, PathBuf)> = items
            .into_iter()
            .map(|(plan_id, _mid, from, to)| (plan_id, from, to))
            .collect();
        let (rolled, errors) = execute_file_moves(&move_inputs);
        let rolled_count = rolled.len();
        if !rolled.is_empty() {
            catalogue
                .lock()
                .map_err(|e| e.to_string())?
                .record_rolled_back_moves(&rolled)
                .map_err(|e| e.to_string())?;
        }
        tracing::info!(
            task = "organiser_rollback",
            batch_id = %batch_id,
            rolled_back = rolled_count,
            failed = errors.len(),
            "rolled back organiser batch"
        );
        Ok(ExecuteMovesResult {
            batch_id,
            moved: rolled_count,
            failed: errors.len(),
            errors,
        })
    })
    .await
    .map_err(|e| format!("Organise rollback failed: {e}"))?
}
#[tauri::command]
fn cancel_scan(state: State<'_, AppState>) {
    state.cancel_scan.store(true, Ordering::Relaxed);
}

fn reconcile_organiser_journals(
    journal_dir: &Path,
    catalogue: &Arc<Mutex<Catalogue>>,
    watcher_paused: &Arc<AtomicBool>,
) -> Result<Vec<JournalExecutionResult>, String> {
    if !journal_dir.exists() {
        return Ok(Vec::new());
    }
    watcher_paused.store(true, Ordering::Release);
    let _pause_guard = WatcherPauseGuard(Arc::clone(watcher_paused));
    let mut results = Vec::new();
    for entry in std::fs::read_dir(journal_dir).map_err(|e| e.to_string())? {
        let Ok(e) = entry else { continue };
        let path = e.path();
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if !name.ends_with(".jsonl") || name.ends_with(".completed.jsonl") {
            continue;
        }
        let res = recover_journal(&path, |mid, old_p, new_p, bid| {
            catalogue
                .lock()
                .map_err(|err| err.to_string())?
                .record_single_organise_move(mid, old_p, new_p, bid)
                .map_err(|err| err.to_string())
        })?;
        if res.failed == 0 && res.errors.is_empty() {
            let done_path = path.with_file_name(name.replace(".jsonl", ".completed.jsonl"));
            let _ = std::fs::rename(&path, done_path);
        }
        results.push(res);
    }
    Ok(results)
}

#[tauri::command]
async fn analyse_library_cmd(
    root_id: Option<String>,
    state: State<'_, AppState>,
) -> Result<LibraryAnalysisReport, String> {
    let read_cat = Arc::clone(state.read_conn());
    tauri::async_runtime::spawn_blocking(move || {
        let inputs = read_cat
            .lock()
            .map_err(|e| e.to_string())?
            .list_organise_inputs(root_id.as_deref())
            .map_err(|e| e.to_string())?;
        Ok(analyse_library(&inputs))
    })
    .await
    .map_err(|e| format!("Analyse library failed: {e}"))?
}

#[tauri::command]
async fn generate_folder_structure_cmd(
    root_id: Option<String>,
    config: OrganiseConfig,
    previous_tree: Option<ProposedFolderTree>,
    state: State<'_, AppState>,
) -> Result<ProposedFolderTree, String> {
    let read_cat = Arc::clone(state.read_conn());
    tauri::async_runtime::spawn_blocking(move || {
        let inputs = read_cat
            .lock()
            .map_err(|e| e.to_string())?
            .list_organise_inputs(root_id.as_deref())
            .map_err(|e| e.to_string())?;
        let rid = root_id
            .or_else(|| inputs.first().map(|i| i.root_id.clone()))
            .unwrap_or_default();
        Ok(generate_folder_tree(
            uuid::Uuid::new_v4().to_string(),
            rid,
            &inputs,
            &config,
            previous_tree.as_ref(),
        ))
    })
    .await
    .map_err(|e| format!("Generate folder structure failed: {e}"))?
}

#[tauri::command]
async fn preview_organisation_plan_cmd(
    tree: ProposedFolderTree,
    config: OrganiseConfig,
    state: State<'_, AppState>,
) -> Result<ImmutableOrganisationPlan, String> {
    let read_cat = Arc::clone(state.read_conn());
    tauri::async_runtime::spawn_blocking(move || {
        let rid = (!tree.root_id.is_empty()).then_some(tree.root_id.as_str());
        let inputs = read_cat
            .lock()
            .map_err(|e| e.to_string())?
            .list_organise_inputs(rid)
            .map_err(|e| e.to_string())?;
        let root_path = inputs
            .first()
            .map(|i| i.root_path.clone())
            .unwrap_or_default();
        Ok(build_immutable_plan(&tree, &inputs, &root_path, &config))
    })
    .await
    .map_err(|e| format!("Preview plan failed: {e}"))?
}

#[derive(Serialize)]
struct OrganiseSampleItem {
    id: String,
    filename: String,
    source_path: String,
    thumbnail_path: Option<String>,
    category: Option<String>,
    tags: Vec<String>,
}

#[derive(Serialize)]
struct FolderNodeDetails {
    stats: FolderNodeStats,
    items: Vec<OrganiseSampleItem>,
}

#[tauri::command]
fn mutate_folder_tree_cmd(
    mut tree: ProposedFolderTree,
    op: TreeMutationOp,
) -> Result<ProposedFolderTree, String> {
    apply_tree_mutation(&mut tree, op)?;
    Ok(tree)
}

#[tauri::command]
async fn get_folder_node_details_cmd(
    tree: ProposedFolderTree,
    folder_id: String,
    state: State<'_, AppState>,
) -> Result<FolderNodeDetails, String> {
    let read_cat = Arc::clone(state.read_conn());
    tauri::async_runtime::spawn_blocking(move || {
        let db = read_cat.lock().map_err(|e| e.to_string())?;
        let rid = (!tree.root_id.is_empty()).then_some(tree.root_id.as_str());
        let inputs = db.list_organise_inputs(rid).map_err(|e| e.to_string())?;
        let by_id: HashMap<&str, &photoagent_organiser::OrganiseInput> =
            inputs.iter().map(|i| (i.media_id.as_str(), i)).collect();
        let stats = tree
            .folder_stats(&folder_id, &by_id)
            .ok_or_else(|| format!("Folder '{folder_id}' not found"))?;
        let node = tree
            .nodes
            .iter()
            .find(|n| n.id == folder_id)
            .ok_or_else(|| format!("Folder '{folder_id}' not found"))?;
        let mut items = Vec::with_capacity(node.file_ids.len().min(60));
        for fid in node.file_ids.iter().take(60) {
            if let Some(inp) = by_id.get(fid.as_str()) {
                let thumb = db
                    .media_detail(fid)
                    .ok()
                    .flatten()
                    .and_then(|d| d.thumbnail_path);
                items.push(OrganiseSampleItem {
                    id: inp.media_id.clone(),
                    filename: inp.filename.clone(),
                    source_path: inp.source_path.to_string_lossy().into_owned(),
                    thumbnail_path: thumb,
                    category: inp.category.clone(),
                    tags: inp.tags.clone(),
                });
            }
        }
        Ok(FolderNodeDetails { stats, items })
    })
    .await
    .map_err(|e| format!("Folder details failed: {e}"))?
}

#[tauri::command]
fn list_organise_journals_cmd(
    state: State<'_, AppState>,
) -> Result<Vec<photoagent_organiser::OrganiserJournalSummary>, String> {
    photoagent_organiser::list_journal_summaries(&state.app_data_dir.join("organiser_journals"))
}

#[tauri::command]
async fn execute_organisation_plan_v2(
    plan: ImmutableOrganisationPlan,
    window: tauri::Window,
    state: State<'_, AppState>,
) -> Result<JournalExecutionResult, String> {
    let catalogue = Arc::clone(&state.catalogue);
    let watcher_paused = Arc::clone(&state.watcher_paused);
    let journal_dir = state.app_data_dir.join("organiser_journals");
    let cancel = Arc::new(AtomicBool::new(false));
    if let Ok(mut map) = state.intel_cancels.lock() {
        map.insert("organiser".to_owned(), Arc::clone(&cancel));
    }
    let total = plan.moves.len().max(1);
    let start = Instant::now();
    emit_intel(
        &window,
        "organiser",
        "AI Organiser",
        5.0,
        format!("Executing {} verified file move(s)…", plan.moves.len()),
        0,
        false,
    );
    tauri::async_runtime::spawn_blocking(move || {
        watcher_paused.store(true, Ordering::Release);
        let _pause_guard = WatcherPauseGuard(Arc::clone(&watcher_paused));
        let mut done_count = 0usize;
        let res = execute_plan_with_journal(
            &plan,
            &journal_dir,
            &cancel,
            |mid, old_p, new_p, bid| {
                done_count += 1;
                if done_count % 25 == 0 || done_count == total {
                    let pct = 5.0 + (done_count as f64 / total as f64) * 90.0;
                    emit_intel(
                        &window,
                        "organiser",
                        "AI Organiser",
                        pct,
                        format!("Moved {done_count}/{total} file(s)…"),
                        start.elapsed().as_millis() as u64,
                        false,
                    );
                }
                catalogue
                    .lock()
                    .map_err(|e| e.to_string())?
                    .record_single_organise_move(mid, old_p, new_p, bid)
                    .map_err(|e| e.to_string())
            },
            None::<fn(&str, photoagent_organiser::MoveState) -> Result<(), String>>,
        )?;
        if !res.cancelled && res.failed == 0 && res.errors.is_empty() {
            let jpath = Path::new(&res.journal_path);
            let name = jpath.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if name.ends_with(".jsonl") && !name.ends_with(".completed.jsonl") {
                let _ = std::fs::rename(
                    jpath,
                    jpath.with_file_name(name.replace(".jsonl", ".completed.jsonl")),
                );
            }
        }
        emit_intel(
            &window,
            "organiser",
            "AI Organiser",
            100.0,
            if res.cancelled {
                format!("Cancelled ({} completed).", res.completed)
            } else {
                format!(
                    "Completed {} move(s), {} failed.",
                    res.completed, res.failed
                )
            },
            start.elapsed().as_millis() as u64,
            true,
        );
        Ok(res)
    })
    .await
    .map_err(|e| format!("Execute plan failed: {e}"))?
}

#[tauri::command]
async fn recover_organiser_journals_cmd(
    state: State<'_, AppState>,
) -> Result<Vec<JournalExecutionResult>, String> {
    let catalogue = Arc::clone(&state.catalogue);
    let watcher_paused = Arc::clone(&state.watcher_paused);
    let journal_dir = state.app_data_dir.join("organiser_journals");
    tauri::async_runtime::spawn_blocking(move || {
        reconcile_organiser_journals(&journal_dir, &catalogue, &watcher_paused)
    })
    .await
    .map_err(|e| format!("Journal recovery failed: {e}"))?
}

#[tauri::command]
async fn rollback_organiser_journal_cmd(
    batch_id: String,
    state: State<'_, AppState>,
) -> Result<JournalExecutionResult, String> {
    let catalogue = Arc::clone(&state.catalogue);
    let watcher_paused = Arc::clone(&state.watcher_paused);
    let journal_dir = state.app_data_dir.join("organiser_journals");
    tauri::async_runtime::spawn_blocking(move || {
        watcher_paused.store(true, Ordering::Release);
        let _pause_guard = WatcherPauseGuard(Arc::clone(&watcher_paused));
        let completed_path = journal_dir.join(format!("{batch_id}.completed.jsonl"));
        let active_path = journal_dir.join(format!("{batch_id}.jsonl"));
        let jpath = if completed_path.exists() {
            completed_path
        } else {
            active_path
        };
        rollback_journal(&jpath, |mid, from_p, to_p| {
            catalogue
                .lock()
                .map_err(|e| e.to_string())?
                .record_single_organise_rollback(mid, from_p, to_p)
                .map_err(|e| e.to_string())
        })
    })
    .await
    .map_err(|e| format!("Rollback journal failed: {e}"))?
}
#[tauri::command]
fn remove_root(root_id: String, state: State<'_, AppState>) -> Result<(), String> {
    let root_path = {
        let db = state.read_conn().lock().map_err(|e| e.to_string())?;
        db.roots()
            .map_err(|e| e.to_string())?
            .into_iter()
            .find(|r| r.id == root_id)
            .map(|r| PathBuf::from(r.path))
    };
    state
        .catalogue
        .lock()
        .map_err(|e| e.to_string())?
        .remove_root(&root_id)
        .map_err(|e| e.to_string())?;
    if let Some(p) = root_path {
        if let Ok(mut w) = state.watcher.lock() {
            if let Some(ref mut watcher) = *w {
                let _ = watcher.unwatch(&p);
            }
        }
        if let Ok(mut wr) = state.watched_roots.lock() {
            wr.retain(|r| r != &p);
        }
    }
    Ok(())
}

#[tauri::command]
fn set_root_watch_enabled(
    root_id: String,
    enabled: bool,
    state: State<'_, AppState>,
) -> Result<(), String> {
    let root_path = {
        let mut db = state.catalogue.lock().map_err(|e| e.to_string())?;
        db.set_root_watch_enabled(&root_id, enabled)
            .map_err(|e| e.to_string())?;
        db.roots()
            .map_err(|e| e.to_string())?
            .into_iter()
            .find(|r| r.id == root_id)
            .map(|r| PathBuf::from(r.path))
    };
    if let Some(p) = root_path {
        if let Ok(mut wr) = state.watched_roots.lock() {
            if enabled {
                if !wr.contains(&p) {
                    wr.push(p.clone());
                }
            } else {
                wr.retain(|r| r != &p);
            }
        }
        if let Ok(mut w) = state.watcher.lock() {
            if let Some(ref mut watcher) = *w {
                if enabled {
                    let _ = watcher.watch(&p, RecursiveMode::Recursive);
                } else {
                    let _ = watcher.unwatch(&p);
                }
            }
        }
    }
    Ok(())
}

#[tauri::command]
fn relocate_root_cmd(
    root_id: String,
    new_path: String,
    app: tauri::AppHandle,
    state: State<'_, AppState>,
) -> Result<usize, String> {
    let canon = photoagent_filesystem::canonical_root(Path::new(&new_path))
        .map_err(|e| format!("Invalid target folder: {e}"))?;
    if !canon.is_dir() {
        return Err("Target path is not a directory".to_owned());
    }
    state.cancel_scan.store(true, Ordering::Release);
    state.watcher_paused.store(true, Ordering::Release);
    let _pause_guard = WatcherPauseGuard(Arc::clone(&state.watcher_paused));

    let (old_path, watch_enabled, count) = {
        let mut db = state.catalogue.lock().map_err(|e| e.to_string())?;
        let existing = db
            .roots()
            .map_err(|e| e.to_string())?
            .into_iter()
            .find(|r| r.id == root_id)
            .ok_or_else(|| "Root not found".to_owned())?;
        let old = PathBuf::from(&existing.path);
        let moved = db
            .relocate_root(&root_id, &canon)
            .map_err(|e| e.to_string())?;
        (old, existing.watch_enabled, moved)
    };

    let _ = app.asset_protocol_scope().allow_directory(&canon, true);
    if let Ok(mut wr) = state.watched_roots.lock() {
        wr.retain(|r| r != &old_path);
        if watch_enabled && !wr.contains(&canon) {
            wr.push(canon.clone());
        }
    }
    if let Ok(mut w) = state.watcher.lock() {
        if let Some(ref mut watcher) = *w {
            let _ = watcher.unwatch(&old_path);
            if watch_enabled {
                let _ = watcher.watch(&canon, RecursiveMode::Recursive);
            }
        }
    }
    let _ = app.emit("library-updated", count);
    Ok(count)
}
#[tauri::command]
async fn add_and_scan_root(
    path: String,
    app: tauri::AppHandle,
    window: tauri::Window,
    state: State<'_, AppState>,
) -> Result<ScanOutcome, String> {
    let catalogue = Arc::clone(&state.catalogue);
    let cache = state.thumb_cache.clone();
    let app_data_dir = state.app_data_dir.clone();
    let cancel_flag = Arc::clone(&state.cancel_scan);
    let thumb_running = Arc::clone(&state.thumb_running);
    let thumb_priority = Arc::clone(&state.thumb_priority);
    cancel_flag.store(false, Ordering::Relaxed);
    let scan_path = path.clone();
    let outcome = tauri::async_runtime::spawn_blocking(move || {
        scan_on_worker(
            scan_path,
            Arc::clone(&catalogue),
            app_data_dir,
            cancel_flag,
            false,
            Some(window.clone()),
        )
        .map(|res| {
            if !res.cancelled {
                spawn_thumbnail_worker(
                    catalogue,
                    cache,
                    thumb_running,
                    thumb_priority,
                    Some(window),
                );
            }
            res
        })
    })
    .await
    .map_err(|e| format!("Indexing task failed: {e}"))??;
    if !outcome.cancelled {
        if let Ok(canon) = photoagent_filesystem::canonical_root(Path::new(&path)) {
            let _ = app.asset_protocol_scope().allow_directory(&canon, true);
            if let Ok(mut wr) = state.watched_roots.lock() {
                if !wr.contains(&canon) {
                    wr.push(canon.clone());
                }
            }
            if let Ok(mut w) = state.watcher.lock() {
                if let Some(ref mut watcher) = *w {
                    let _ = watcher.watch(&canon, RecursiveMode::Recursive);
                }
            }
        }
    }
    Ok(outcome)
}
#[tauri::command]
async fn rescan_root(
    path: String,
    window: tauri::Window,
    state: State<'_, AppState>,
) -> Result<ScanOutcome, String> {
    let catalogue = Arc::clone(&state.catalogue);
    let cache = state.thumb_cache.clone();
    let app_data_dir = state.app_data_dir.clone();
    let cancel_flag = Arc::clone(&state.cancel_scan);
    let thumb_running = Arc::clone(&state.thumb_running);
    let thumb_priority = Arc::clone(&state.thumb_priority);
    cancel_flag.store(false, Ordering::Relaxed);
    let outcome = tauri::async_runtime::spawn_blocking(move || {
        scan_on_worker(
            path,
            Arc::clone(&catalogue),
            app_data_dir,
            cancel_flag,
            true,
            Some(window.clone()),
        )
        .map(|res| {
            if !res.cancelled {
                spawn_thumbnail_worker(
                    catalogue,
                    cache,
                    thumb_running,
                    thumb_priority,
                    Some(window),
                );
            }
            res
        })
    })
    .await
    .map_err(|e| format!("Rescan task failed: {e}"))??;
    Ok(outcome)
}
#[tauri::command]
async fn generate_missing_thumbnails(
    priority_folder: Option<String>,
    window: tauri::Window,
    state: State<'_, AppState>,
) -> Result<usize, String> {
    let catalogue = Arc::clone(&state.catalogue);
    let cache = state.thumb_cache.clone();
    let thumb_running = Arc::clone(&state.thumb_running);
    let thumb_priority = Arc::clone(&state.thumb_priority);
    let cancel_scan = Arc::clone(&state.cancel_scan);
    let supervisor = Arc::clone(&state.supervisor);
    if thumb_running.swap(true, Ordering::SeqCst) {
        return Ok(0);
    }
    tauri::async_runtime::spawn_blocking(move || {
        let _task_guard = supervisor
            .register("thumbnails", Arc::clone(&cancel_scan))
            .ok();
        let res = repair_thumbnail_cache(
            catalogue,
            cache,
            priority_folder.as_deref(),
            thumb_priority,
            Some(window),
            &cancel_scan,
        );
        thumb_running.store(false, Ordering::SeqCst);
        res
    })
    .await
    .map_err(|e| format!("Thumbnail repair task failed: {e}"))?
}
fn spawn_thumbnail_worker(
    catalogue: Arc<Mutex<Catalogue>>,
    cache: PathBuf,
    thumb_running: Arc<AtomicBool>,
    thumb_priority: Arc<Mutex<std::collections::VecDeque<String>>>,
    window: Option<tauri::Window>,
) {
    if thumb_running.swap(true, Ordering::SeqCst) {
        return;
    }
    tauri::async_runtime::spawn_blocking(move || {
        let dummy_cancel = AtomicBool::new(false);
        let _ = repair_thumbnail_cache(
            catalogue,
            cache,
            None,
            thumb_priority,
            window,
            &dummy_cancel,
        );
        thumb_running.store(false, Ordering::SeqCst);
    });
}
fn scan_on_worker(
    path: String,
    catalogue: Arc<Mutex<Catalogue>>,
    app_data_dir: PathBuf,
    cancel_flag: Arc<AtomicBool>,
    allow_existing: bool,
    window: Option<tauri::Window>,
) -> Result<ScanOutcome, String> {
    let total_start = Instant::now();
    let root =
        photoagent_filesystem::canonical_root(Path::new(&path)).map_err(|e| e.to_string())?;
    let canonical_app_data =
        std::fs::canonicalize(&app_data_dir).unwrap_or_else(|_| app_data_dir.clone());
    if photoagent_filesystem::roots_overlap(&root, &canonical_app_data) {
        return Err("Cannot index PhotoAgent application data or cache directory".into());
    }
    if !allow_existing {
        let db = catalogue.lock().map_err(|e| e.to_string())?;
        if db
            .root_exists(&root.to_string_lossy())
            .map_err(|e| e.to_string())?
        {
            return Err("This folder is already indexed".into());
        }
        for existing in db.roots().map_err(|e| e.to_string())? {
            if photoagent_filesystem::roots_overlap(&root, Path::new(&existing.path)) {
                return Err(format!("Root overlaps indexed folder: {}", existing.path));
            }
        }
    }
    let options =
        photoagent_filesystem::DiscoveryOptions::default().with_excluded_path(&canonical_app_data);
    let session_id = {
        let db = catalogue.lock().map_err(|e| e.to_string())?;
        let rid = db.ensure_root(&root).map_err(|e| e.to_string())?;
        db.start_scan_session(&rid).map_err(|e| e.to_string())?
    };
    let scan_start = Instant::now();
    let mut seen_paths = std::collections::HashSet::new();
    let mut db_ms = 0_u64;
    let mut batch_error = false;
    let (failures, cancelled, files_indexed) = photoagent_scanner::scan_streaming_with_options(
        &root,
        &options,
        2000,
        || !cancel_flag.load(Ordering::Relaxed),
        |count| {
            if let Some(ref w) = window {
                let _ = w.emit("scan-progress", count);
            }
        },
        |batch| {
            for m in &batch {
                seen_paths.insert(m.path.to_string_lossy().into_owned());
            }
            let t_db = Instant::now();
            match catalogue.lock() {
                Ok(mut db) => {
                    if let Err(e) = db.add_scan_batch(&root, &batch) {
                        batch_error = true;
                        tracing::warn!(task = "scan", error = %e, "add_scan_batch failed");
                    }
                }
                Err(_) => {
                    batch_error = true;
                }
            }
            db_ms += t_db.elapsed().as_millis() as u64;
        },
    )
    .map_err(|e| e.to_string())?;
    let scan_ms = scan_start.elapsed().as_millis() as u64;
    if cancelled {
        let elapsed_ms = total_start.elapsed().as_millis() as u64;
        if let Ok(db) = catalogue.lock() {
            let _ = db.finish_scan_session(&session_id, "cancelled");
        }
        tracing::info!(root = %root.display(), elapsed_ms, "scan cancelled");
        return Ok(ScanOutcome {
            files_indexed: 0,
            failures,
            cancelled: true,
            elapsed_ms,
            files_per_sec: 0.0,
        });
    }
    let db_start = Instant::now();
    {
        let mut db = catalogue.lock().map_err(|e| e.to_string())?;
        if failures.is_empty() && !batch_error {
            db.reconcile_root_after_scan(&root, &seen_paths)
                .map_err(|e| e.to_string())?;
            let _ = db.finish_scan_session(&session_id, "completed");
        } else {
            let _ = db.finish_scan_session(&session_id, "error");
        }
    }
    db_ms += db_start.elapsed().as_millis() as u64;
    let total_elapsed = total_start.elapsed();
    let elapsed_ms = total_elapsed.as_millis() as u64;
    let secs = total_elapsed.as_secs_f64();
    let files_per_sec = if secs > 0.0 {
        files_indexed as f64 / secs
    } else {
        0.0
    };
    tracing::info!(
        task = "scan",
        root = %root.display(),
        files = files_indexed,
        failures = failures.len(),
        scan_ms,
        db_ms,
        elapsed_ms,
        files_per_sec = format_args!("{files_per_sec:.1}"),
        "scan completed"
    );
    Ok(ScanOutcome {
        files_indexed,
        failures,
        cancelled: false,
        elapsed_ms,
        files_per_sec,
    })
}
fn repair_thumbnail_cache(
    catalogue: Arc<Mutex<Catalogue>>,
    cache: PathBuf,
    priority_folder: Option<&str>,
    thumb_priority: Arc<Mutex<std::collections::VecDeque<String>>>,
    window: Option<tauri::Window>,
    cancel_flag: &AtomicBool,
) -> Result<usize, String> {
    let ffmpeg_ok = photoagent_thumbnails::is_video_thumbnailer_available();
    let missing: Vec<_> = catalogue
        .lock()
        .map_err(|e| e.to_string())?
        .media_missing_thumbnails_prioritized(priority_folder, ffmpeg_ok)
        .map_err(|e| e.to_string())?;
    if missing.is_empty() {
        return Ok(0);
    }
    let total_start = Instant::now();
    let total_missing = missing.len();
    let is_hdd = photoagent_filesystem::drive_is_hdd(&missing[0].path);
    let cpu_count = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4);
    let max_workers = cpu_count.saturating_sub(2).max(1);
    let decode_workers = max_workers.min(total_missing).max(1);
    let reader_workers = if is_hdd {
        1
    } else {
        max_workers.min(total_missing).max(1)
    };
    let read_queue_cap = (decode_workers * 8).max(16);
    let done_queue_cap = (decode_workers * 16).max(32);
    let batch_size = 200usize;

    enum ReadWork {
        Image {
            media: photoagent_catalogue::ThumbnailWorkItem,
            bytes: Option<Vec<u8>>,
        },
        Ffmpeg(photoagent_catalogue::ThumbnailWorkItem),
    }

    enum DoneItem {
        Ok(ThumbnailRecord, ThumbnailUpdate),
        Failed(String),
    }

    let index_map: HashMap<String, usize> = missing
        .iter()
        .enumerate()
        .map(|(i, m)| (m.id.clone(), i))
        .collect();
    let claimed: Vec<AtomicBool> = (0..total_missing).map(|_| AtomicBool::new(false)).collect();
    let items = Arc::new(missing);
    let index_map = Arc::new(index_map);
    let claimed = Arc::new(claimed);
    let next_idx = Arc::new(AtomicUsize::new(0));
    let total_read_ms = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let total_decode_ms = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let (read_tx, read_rx) = std::sync::mpsc::sync_channel::<ReadWork>(read_queue_cap);
    let read_rx = Arc::new(Mutex::new(read_rx));
    let (done_tx, done_rx) = std::sync::mpsc::sync_channel::<DoneItem>(done_queue_cap);

    std::thread::scope(|scope| {
        for _ in 0..reader_workers {
            let items = Arc::clone(&items);
            let index_map = Arc::clone(&index_map);
            let claimed = Arc::clone(&claimed);
            let thumb_priority = Arc::clone(&thumb_priority);
            let next_idx = Arc::clone(&next_idx);
            let total_read_ms = Arc::clone(&total_read_ms);
            let read_tx = read_tx.clone();
            let done_tx = done_tx.clone();
            let cache = &cache;
            scope.spawn(move || {
                loop {
                    if cancel_flag.load(Ordering::Acquire) {
                        break;
                    }
                    let mut chosen: Option<usize> = None;
                    if let Ok(mut pq) = thumb_priority.lock() {
                        while let Some(pid) = pq.pop_front() {
                            if let Some(&p_idx) = index_map.get(&pid) {
                                if !claimed[p_idx].swap(true, Ordering::AcqRel) {
                                    chosen = Some(p_idx);
                                    break;
                                }
                            }
                        }
                    }
                    let idx = match chosen {
                        Some(i) => i,
                        None => loop {
                            let i = next_idx.fetch_add(1, Ordering::Relaxed);
                            if i >= items.len() {
                                break items.len();
                            }
                            if !claimed[i].swap(true, Ordering::AcqRel) {
                                break i;
                            }
                        },
                    };
                    if idx >= items.len() {
                        break;
                    }
                    let media = &items[idx];
                    let work = if media.mime_type.starts_with("video/") {
                        ReadWork::Ffmpeg(photoagent_catalogue::ThumbnailWorkItem {
                            id: media.id.clone(),
                            path: media.path.clone(),
                            modified_at: media.modified_at,
                            mime_type: media.mime_type.clone(),
                        })
                    } else {
                        let key = photoagent_thumbnails::cache_key(&media.id, media.modified_at);
                        let dest = photoagent_thumbnails::cache_path(cache, &key);
                        let bytes = if dest.exists() {
                            None
                        } else {
                            let t0 = Instant::now();
                            match std::fs::read(&media.path) {
                                Ok(b) => {
                                    total_read_ms.fetch_add(
                                        t0.elapsed().as_millis() as u64,
                                        Ordering::Relaxed,
                                    );
                                    Some(b)
                                }
                                Err(err) => {
                                    tracing::warn!(task = "thumbnails", media_id = %media.id, path = %media.path.display(), error = %err, "failed reading media for thumbnail");
                                    let _ = done_tx.send(DoneItem::Failed(media.id.clone()));
                                    continue;
                                }
                            }
                        };
                        ReadWork::Image {
                            media: photoagent_catalogue::ThumbnailWorkItem {
                                id: media.id.clone(),
                                path: media.path.clone(),
                                modified_at: media.modified_at,
                                mime_type: media.mime_type.clone(),
                            },
                            bytes,
                        }
                    };
                    if read_tx.send(work).is_err() {
                        break;
                    }
                }
            });
        }
        drop(read_tx);

        for _ in 0..decode_workers {
            let read_rx = Arc::clone(&read_rx);
            let total_decode_ms = Arc::clone(&total_decode_ms);
            let done_tx = done_tx.clone();
            let cache = &cache;
            scope.spawn(move || loop {
                if cancel_flag.load(Ordering::Acquire) {
                    break;
                }
                let work = {
                    let Ok(rx) = read_rx.lock() else { break };
                    rx.recv()
                };
                let Ok(item) = work else { break };
                let t0 = Instant::now();
                let (media_id, media_path, panicked_or_res) = match item {
                    ReadWork::Ffmpeg(media) => {
                        let id = media.id.clone();
                        let p = media.path.clone();
                        let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                            photoagent_thumbnails::generate_video(
                                &media.path,
                                cache,
                                &media.id,
                                media.modified_at,
                            )
                        }));
                        (id, p, res)
                    }
                    ReadWork::Image { media, bytes } => {
                        let id = media.id.clone();
                        let p = media.path.clone();
                        let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| match bytes {
                            None => generate_media_thumbnail(
                                &media.path,
                                &media.mime_type,
                                cache,
                                &media.id,
                                media.modified_at,
                            ),
                            Some(raw) => photoagent_thumbnails::generate_from_bytes(
                                &raw,
                                media.mime_type == "image/jpeg",
                                cache,
                                &media.id,
                                media.modified_at,
                            ),
                        }));
                        (id, p, res)
                    }
                };
                total_decode_ms.fetch_add(t0.elapsed().as_millis() as u64, Ordering::Relaxed);
                let msg = match panicked_or_res {
                    Ok(Ok(t)) => {
                        let thumb_path_str = t.path.to_string_lossy().into_owned();
                        DoneItem::Ok(
                            ThumbnailRecord {
                                media_id: media_id.clone(),
                                cache_key: t.cache_key,
                                path: t.path,
                                width: i64::from(t.width),
                                height: i64::from(t.height),
                                source_width: t.source_width.map(i64::from),
                                source_height: t.source_height.map(i64::from),
                                perceptual_hash: t.perceptual_hash.map(|h| format!("{h:016x}")),
                            },
                            ThumbnailUpdate {
                                id: media_id,
                                thumbnail_path: thumb_path_str,
                            },
                        )
                    }
                    Ok(Err(err)) => {
                        tracing::warn!(task = "thumbnails", media_id = %media_id, path = %media_path.display(), error = %err, "thumbnail decode failed");
                        DoneItem::Failed(media_id)
                    }
                    Err(_) => {
                        tracing::warn!(task = "thumbnails", media_id = %media_id, path = %media_path.display(), "thumbnail decode panicked");
                        DoneItem::Failed(media_id)
                    }
                };
                if done_tx.send(msg).is_err() {
                    break;
                }
            });
        }
        drop(done_tx);

        let mut repaired = 0usize;
        let mut failed_ids = Vec::new();
        let mut batch_records = Vec::with_capacity(batch_size);
        let mut batch_updates = Vec::with_capacity(batch_size);
        let mut batch_start = Instant::now();

        let flush_batch = |records: &mut Vec<ThumbnailRecord>,
                           updates: &mut Vec<ThumbnailUpdate>,
                           repaired: &mut usize,
                           batch_start: &mut Instant|
         -> Result<(), String> {
            if records.is_empty() {
                return Ok(());
            }
            let count = records.len();
            {
                let mut db = catalogue.lock().map_err(|e| e.to_string())?;
                db.record_thumbnails_batch(records)
                    .map_err(|e| e.to_string())?;
            }
            *repaired += count;
            let batch_secs = batch_start.elapsed().as_secs_f64();
            let batch_fps = if batch_secs > 0.0 {
                count as f64 / batch_secs
            } else {
                0.0
            };
            tracing::info!(
                task = "thumbnails_batch",
                batch_count = count,
                repaired_total = *repaired,
                remaining = total_missing.saturating_sub(*repaired),
                batch_ms = batch_start.elapsed().as_millis() as u64,
                batch_files_per_sec = format_args!("{batch_fps:.1}"),
                "batch persisted"
            );
            if let Some(ref w) = window {
                let _ = w.emit("thumbnails-updated", std::mem::take(updates));
            } else {
                updates.clear();
            }
            records.clear();
            *batch_start = Instant::now();
            Ok(())
        };

        loop {
            match done_rx.recv_timeout(Duration::from_millis(500)) {
                Ok(DoneItem::Ok(rec, upd)) => {
                    batch_records.push(rec);
                    batch_updates.push(upd);
                    if batch_records.len() >= batch_size
                        || batch_start.elapsed() >= Duration::from_millis(500)
                    {
                        flush_batch(
                            &mut batch_records,
                            &mut batch_updates,
                            &mut repaired,
                            &mut batch_start,
                        )?;
                    }
                }
                Ok(DoneItem::Failed(id)) => failed_ids.push(id),
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                    if !batch_records.is_empty() {
                        flush_batch(
                            &mut batch_records,
                            &mut batch_updates,
                            &mut repaired,
                            &mut batch_start,
                        )?;
                    }
                }
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }
        flush_batch(
            &mut batch_records,
            &mut batch_updates,
            &mut repaired,
            &mut batch_start,
        )?;
        if !failed_ids.is_empty() {
            let mut db = catalogue.lock().map_err(|e| e.to_string())?;
            let _ = db.mark_thumbnail_failed_batch(&failed_ids);
        }

        let total_secs = total_start.elapsed().as_secs_f64();
        let avg_fps = if total_secs > 0.0 {
            repaired as f64 / total_secs
        } else {
            0.0
        };
        tracing::info!(
            task = "thumbnails",
            is_hdd,
            reader_workers,
            decode_workers,
            repaired,
            failed = failed_ids.len(),
            total_missing,
            read_cpu_ms = total_read_ms.load(Ordering::Relaxed),
            decode_write_cpu_ms = total_decode_ms.load(Ordering::Relaxed),
            elapsed_ms = total_start.elapsed().as_millis() as u64,
            avg_files_per_sec = format_args!("{avg_fps:.1}"),
            "thumbnail pass finished"
        );
        Ok(repaired)
    })
}
fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let data = app.path().app_data_dir().expect("app data directory");
            let log_dir = data.join("logs");
            std::fs::create_dir_all(&log_dir).expect("create logs directory");
            let file_appender = tracing_appender::rolling::daily(&log_dir, "photoagent.log");
            let (non_blocking, guard) = tracing_appender::non_blocking(file_appender);
            let file_layer = fmt::layer()
                .with_writer(non_blocking)
                .with_ansi(false)
                .with_target(false);
            let env_filter = EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| EnvFilter::new("info"));
            let _ = tracing_subscriber::registry()
                .with(env_filter)
                .with(file_layer)
                .try_init();
            tracing::info!(task = "startup", log_dir = %log_dir.display(), "PhotoAgent started");

            let db_path = data.join("catalogue.sqlite");
            let catalogue = Catalogue::open(&db_path).expect("open catalogue");
            let read_catalogue =
                Catalogue::open_read_only(&db_path).expect("open read-only catalogue");
            let mut initial_roots = Vec::new();
            if let Ok(roots) = catalogue.roots() {
                let scope = app.asset_protocol_scope();
                let _ = scope.allow_directory(data.join("map_tiles"), true);
                let _ = scope.allow_directory(data.join("edit_previews"), true);
                for root in roots {
                    let _ = scope.allow_directory(&root.path, true);
                    if root.watch_enabled {
                        initial_roots.push(PathBuf::from(root.path));
                    }
                }
            }
            let catalogue_arc = Arc::new(Mutex::new(catalogue));
            let read_catalogue_arc = Arc::new(Mutex::new(read_catalogue));
            let mut read_pool = Vec::with_capacity(3);
            for _ in 0..3 {
                if let Ok(ro) = Catalogue::open_read_only(&db_path) {
                    read_pool.push(Arc::new(Mutex::new(ro)));
                }
            }
            let thumb_cache = data.join("thumbnails");
            let cancel_scan = Arc::new(AtomicBool::new(false));
            let thumb_running = Arc::new(AtomicBool::new(false));

            // Startup LRU cache enforcement (2 GB cap)
            {
                let cat = Arc::clone(&catalogue_arc);
                let cache = thumb_cache.clone();
                std::thread::spawn(move || {
                    const MAX_CACHE_BYTES: u64 = 2 * 1024 * 1024 * 1024;
                    if let Ok((count, freed, deleted)) =
                        photoagent_thumbnails::enforce_cache_limit(&cache, MAX_CACHE_BYTES)
                    {
                        if count > 0 {
                            if let Ok(mut db) = cat.lock() {
                                let _ = db.remove_thumbnails_by_paths(&deleted);
                            }
                            tracing::info!(
                                task = "cache_prune",
                                pruned = count,
                                freed_bytes = freed,
                                "pruned oldest thumbnails"
                            );
                        }
                    }
                });
            }

            // Live folder watcher with 1.5s debounce
            let watched_roots = Arc::new(Mutex::new(initial_roots.clone()));
            let watcher_paused = Arc::new(AtomicBool::new(false));
            // Startup crash recovery for any incomplete organiser journals.
            {
                let cat = Arc::clone(&catalogue_arc);
                let wp = Arc::clone(&watcher_paused);
                let jdir = data.join("organiser_journals");
                if jdir.exists() {
                    std::thread::spawn(move || {
                        match reconcile_organiser_journals(&jdir, &cat, &wp) {
                            Ok(recs) if !recs.is_empty() => {
                                tracing::info!(
                                    task = "organiser_recovery",
                                    batches = recs.len(),
                                    "reconciled incomplete organiser journals on startup"
                                );
                            }
                            Err(e) => {
                                tracing::warn!(task = "organiser_recovery", error = %e, "startup journal recovery failed");
                            }
                            _ => {}
                        }
                    });
                }
            }
            let intel_cancels = Arc::new(Mutex::new(HashMap::new()));
            let thumb_priority = Arc::new(Mutex::new(std::collections::VecDeque::new()));
            let dirty_roots: Arc<Mutex<HashMap<PathBuf, Instant>>> =
                Arc::new(Mutex::new(HashMap::new()));
            let watcher_handle = {
                let wr = Arc::clone(&watched_roots);
                let dr = Arc::clone(&dirty_roots);
                let app_data_cmp =
                    std::fs::canonicalize(&data).unwrap_or_else(|_| data.clone());
                notify::recommended_watcher(move |res: Result<notify::Event, notify::Error>| {
                    let roots_snapshot = wr.lock().map(|g| g.clone()).unwrap_or_default();
                    let mut dirty = match dr.lock() {
                        Ok(g) => g,
                        Err(_) => return,
                    };
                    let event = match res {
                        Ok(ev) => ev,
                        Err(err) => {
                            tracing::warn!(task = "watcher", error = %err, "watcher overflow/error; scheduling full reconciliation");
                            let now = Instant::now();
                            for root in &roots_snapshot {
                                dirty.insert(root.clone(), now);
                            }
                            return;
                        }
                    };
                    if event.need_rescan() {
                        let now = Instant::now();
                        for root in &roots_snapshot {
                            dirty.insert(root.clone(), now);
                        }
                        return;
                    }
                    let relevant = matches!(
                        event.kind,
                        EventKind::Create(_) | EventKind::Remove(_) | EventKind::Modify(_)
                    );
                    if !relevant {
                        return;
                    }
                    for path in event.paths {
                        if path.starts_with(&app_data_cmp) {
                            continue;
                        }
                        for root in &roots_snapshot {
                            if path.starts_with(root) {
                                dirty.insert(root.clone(), Instant::now());
                                break;
                            }
                        }
                    }
                })
                .ok()
            };
            if let Some(mut w) = watcher_handle {
                for r in &initial_roots {
                    let _ = w.watch(r, RecursiveMode::Recursive);
                }
                let watcher_arc = Arc::new(Mutex::new(Some(w)));
                let app_handle = app.handle().clone();
                let cat = Arc::clone(&catalogue_arc);
                let cache = thumb_cache.clone();
                let app_data_dir = data.clone();
                let cancel_flag = Arc::clone(&cancel_scan);
                let thumb_flag = Arc::clone(&thumb_running);
                let tp = Arc::clone(&thumb_priority);
                let wp = Arc::clone(&watcher_paused);
                let wr_loop = Arc::clone(&watched_roots);
                std::thread::spawn(move || loop {
                    std::thread::sleep(Duration::from_millis(500));
                    if wp.load(Ordering::Acquire) {
                        continue;
                    }
                    let ready: Vec<PathBuf> = {
                        let Ok(mut dr) = dirty_roots.lock() else {
                            continue;
                        };
                        let now = Instant::now();
                        let due: Vec<PathBuf> = dr
                            .iter()
                            .filter(|(_, t)| now.duration_since(**t) >= Duration::from_millis(1500))
                            .map(|(p, _)| p.clone())
                            .collect();
                        for p in &due {
                            dr.remove(p);
                        }
                        due
                    };
                    for root_path in ready {
                        let still_watched = wr_loop
                            .lock()
                            .map(|g| g.contains(&root_path))
                            .unwrap_or(false);
                        if !still_watched {
                            continue;
                        }
                        let res = scan_on_worker(
                            root_path.to_string_lossy().into_owned(),
                            Arc::clone(&cat),
                            app_data_dir.clone(),
                            Arc::clone(&cancel_flag),
                            true,
                            None,
                        );
                        if let Ok(outcome) = res {
                            if !outcome.cancelled {
                                let win = app_handle.get_webview_window("main").map(|w| w.as_ref().window());
                                let _ = app_handle.emit("library-updated", outcome.files_indexed);
                                spawn_thumbnail_worker(
                                    Arc::clone(&cat),
                                    cache.clone(),
                                    Arc::clone(&thumb_flag),
                                    Arc::clone(&tp),
                                    win,
                                );
                            }
                        }
                    }
                });

                app.manage(AppState {
                    catalogue: catalogue_arc,
                    read_catalogue: read_catalogue_arc,
                    read_pool,
                    read_pool_rr: AtomicUsize::new(0),
                    thumb_cache,
                    app_data_dir: data,
                    log_dir,
                    cancel_scan,
                    thumb_running,
                    watcher: watcher_arc,
                    watched_roots,
                    watcher_paused,
                    intel_cancels,
                    thumb_priority,
                    thumb_l1: Arc::new(photoagent_thumbnails::ThumbnailCacheL1::new(64 * 1024 * 1024)),
                    backup_control: Arc::new(Mutex::new(None)),
                    coordinator: Arc::new(coordinator::ResourceCoordinator::new()),
                    supervisor: Arc::new(coordinator::BackgroundTaskSupervisor::new()),
                    model_registry: Arc::new(coordinator::ModelSessionRegistry::new()),
                    _log_guard: guard,
                });
            } else {
                app.manage(AppState {
                    catalogue: catalogue_arc,
                    read_catalogue: read_catalogue_arc,
                    read_pool,
                    read_pool_rr: AtomicUsize::new(0),
                    thumb_cache,
                    app_data_dir: data,
                    log_dir,
                    cancel_scan,
                    thumb_running,
                    watcher: Arc::new(Mutex::new(None)),
                    watched_roots,
                    watcher_paused,
                    intel_cancels,
                    thumb_priority,
                    thumb_l1: Arc::new(photoagent_thumbnails::ThumbnailCacheL1::new(64 * 1024 * 1024)),
                    backup_control: Arc::new(Mutex::new(None)),
                    coordinator: Arc::new(coordinator::ResourceCoordinator::new()),
                    supervisor: Arc::new(coordinator::BackgroundTaskSupervisor::new()),
                    model_registry: Arc::new(coordinator::ModelSessionRegistry::new()),
                    _log_guard: guard,
                });
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            list_roots,
            list_folders,
            list_media,
            query_media,
            get_media_details,
            set_favourite,
            set_rating,
            get_favourites_count,
            list_albums,
            create_album,
            rename_album,
            delete_album,
            add_to_album,
            remove_from_album,
            add_selection_to_album,
            remove_selection_from_album,
            open_in_explorer,
            open_with_default_app,
            open_logs_folder,
            plan_backup,
            start_backup,
            pause_backup,
            resume_backup,
            cancel_backup,
            list_backup_runs,
            list_backup_profiles,
            save_backup_profile,
            delete_backup_profile,
            run_duplicate_scan,
            list_duplicate_groups,
            run_intelligence_classification,
            cancel_intelligence_task,
            list_tags,
            list_category_counts,
            get_face_processing_enabled,
            set_face_processing_enabled,
            get_face_detector_model,
            set_face_detector_model,
            get_face_detector_availability,
            run_face_detection,
            list_people,
            list_merge_suggestions,
            resolve_merge_suggestion,
            dismiss_all_merge_suggestions,
            get_unassigned_face_count,
            generate_organise_plan,
            list_organise_plan,
            update_organise_item,
            approve_all_organise_items,
            execute_organise_plan,
            list_organise_batches,
            rollback_organise_batch,
            analyse_library_cmd,
            generate_folder_structure_cmd,
            mutate_folder_tree_cmd,
            get_folder_node_details_cmd,
            preview_organisation_plan_cmd,
            execute_organisation_plan_v2,
            list_organise_journals_cmd,
            recover_organiser_journals_cmd,
            rollback_organiser_journal_cmd,
            rename_person,
            merge_people,
            add_and_scan_root,
            rescan_root,
            remove_root,
            set_root_watch_enabled,
            relocate_root_cmd,
            cancel_scan,
            generate_missing_thumbnails,
            prioritize_thumbnails,
            set_hidden_selection,
            get_hidden_count,
            get_thumbnail_metrics,
            set_thumbnail_fast_scroll,
            list_geotagged_media,
            get_osm_tile,
            get_media_edit,
            save_media_edit,
            reset_media_edit,
            export_edited_copy,
            render_collage_cmd,
            export_html_gallery_cmd,
            import_folder_cmd,
            export_for_share_cmd,
            semantic_search_cmd,
            list_smart_albums_cmd,
            create_smart_album_cmd,
            delete_smart_album_cmd,
            batch_apply_edit,
            list_edit_revisions_cmd,
            undo_media_edit_cmd,
            restore_edit_revision_cmd
        ])
        .build(tauri::generate_context!())
        .expect("build PhotoAgent")
        .run(|app_handle, event| {
            if let tauri::RunEvent::ExitRequested { .. } = event {
                let state = app_handle.state::<AppState>();
                state.cancel_scan.store(true, Ordering::Release);
                if let Ok(guard) = state.backup_control.lock() {
                    if let Some(ctrl) = guard.as_ref() {
                        ctrl.cancelled.store(true, Ordering::Release);
                    }
                }
                let _ = state.supervisor.shutdown_and_wait(Duration::from_millis(2500));
                state.model_registry.unload_all();
            }
        });
}
