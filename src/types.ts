export type Media = {
  id: string;
  path: string;
  filename: string;
  mime_type: string;
  size_bytes: number;
  width: number | null;
  height: number | null;
  modified_at: string;
  sort_at: number;
  capture_at: number | null;
  thumbnail_path: string | null;
  is_favourite: boolean;
  rating: number;
  is_hidden?: boolean;
  duration_ms?: number | null;
};

export type ThumbnailMetrics = {
  l1_hits: number;
  l2_hits: number;
  l3_decodes: number;
  dedup_skips: number;
  cancelled_requests: number;
  fast_scroll_skips: number;
  l1_bytes: number;
  l1_entries: number;
  avg_decode_us: number;
  hit_rate: number;
};

export type MediaDetail = {
  id: string;
  path: string;
  filename: string;
  mime_type: string;
  size_bytes: number;
  created_at: number | null;
  modified_at: number;
  width: number | null;
  height: number | null;
  orientation: number | null;
  camera_make: string | null;
  camera_model: string | null;
  capture_at: number | null;
  gps_lat: number | null;
  gps_lon: number | null;
  lens_model: string | null;
  focal_length_mm: number | null;
  aperture_f: number | null;
  shutter_speed: string | null;
  iso: number | null;
  duration_ms: number | null;
  video_codec: string | null;
  audio_codec: string | null;
  fps: number | null;
  thumbnail_path: string | null;
  is_favourite: boolean;
  rating: number;
  album_ids: string[];
  tags: string[];
  people: string[];
};

export type GeotaggedPoint = {
  id: string;
  filename: string;
  gps_lat: number;
  gps_lon: number;
  thumbnail_path: string | null;
};

export type EditParams = {
  rotate_steps: number;
  flip_h: boolean;
  flip_v: boolean;
  brightness: number;
  contrast: number;
  saturation: number;
  temperature: number;
  highlights: number;
  shadows: number;
  fill_light: number;
  grayscale: boolean;
  auto_contrast: boolean;
  auto_color: boolean;
};

export type MediaEditView = {
  params: EditParams;
  preview_path: string | null;
  updated_at: number;
};

export type EditRevisionRecord = {
  revision_id: string;
  media_id: string;
  parent_revision_id: string | null;
  schema_version: number;
  source_fingerprint: string;
  edit_json: string;
  label: string;
  created_at: number;
};

export type Root = {
  id: string;
  path: string;
  file_count: number;
  total_bytes: number;
  watch_enabled?: boolean;
};

export type Folder = {
  id: number;
  root_id: string;
  path: string;
  name: string;
  file_count: number;
  total_bytes: number;
};

export type Album = {
  id: string;
  name: string;
  kind: string;
  item_count: number;
};

export type ScanOutcome = {
  files_indexed: number;
  failures: string[];
  cancelled: boolean;
  elapsed_ms: number;
  files_per_sec: number;
};

export type ThumbnailUpdate = {
  id: string;
  thumbnail_path: string;
};

export type MediaQueryResult = {
  classified: number;
  ocr_processed: number;
};

export type ThemeMode = 'dark' | 'light';

export type CollageOptions = {
  layout: 'grid' | 'mosaic' | 'pile';
  paper: 'letter' | 'a4' | 'square' | 'wide16x9';
  landscape: boolean;
  spacing_px: number;
  border_px: number;
  background_rgb: [number, number, number];
  shadow: boolean;
  preview_only: boolean;
};

export type SmartAlbum = {
  id: string;
  name: string;
  query_json: string;
  created_at: number;
};

export type SemanticSearchHit = {
  media: Media;
  score: number;
};

export type ImportReport = {
  batch_id: string;
  imported_count: number;
  skipped_duplicates: number;
  failed_count: number;
  cancelled: boolean;
};

export type HtmlGalleryResult = {
  index_html: string;
  exported_count: number;
  cancelled: boolean;
};

export type NavView =
  | 'all'
  | 'create'
  | 'timeline'
  | 'recent'
  | 'folders'
  | 'favourites'
  | 'album'
  | 'backup'
  | 'organiser'
  | 'duplicates'
  | 'similar'
  | 'screenshots'
  | 'documents'
  | 'people'
  | 'processes';

export type DuplicateGroup = {
  id: string;
  kind: string;
  items: Media[];
};

export type CategoryCount = {
  category: string;
  count: number;
};

export type PersonView = {
  id: string;
  name: string | null;
  face_count: number;
  avatar_path: string | null;
};

export type MergeSuggestion = {
  person_a: string;
  person_a_name: string | null;
  person_a_avatar: string | null;
  person_a_count: number;
  person_b: string;
  person_b_name: string | null;
  person_b_avatar: string | null;
  person_b_count: number;
  similarity: number;
  status: string;
};

export type FaceDetectionSummary = {
  scanned_images: number;
  detected: number;
  attached_to_existing: number;
  clusters: number;
  unassigned: number;
  non_living_rejected: number;
  suggestions: number;
  model_version: string;
  elapsed_ms: number;
};

export type FaceDetectionProgress = {
  stage: number;
  total_stages: number;
  stage_name: string;
  percent: number;
  completed_items: number;
  total_items: number;
  faces_found: number;
  non_living_rejected: number;
  elapsed_ms: number;
  eta_seconds: number | null;
  current_file: string;
  message: string;
  completed: boolean;
};

export type FaceDetectorModel =
  | 'scrfd_buffalo_l'
  | 'ultra_light_rfb_320'
  | 'pyramidbox_onnx'
  | 'windows_native';

export type FaceDetectorAvailability = {
  scrfd_buffalo_l: boolean;
  ultra_light_rfb_320: boolean;
  pyramidbox_onnx: boolean;
  windows_native: boolean;
};
export type SortBy = 'date_desc' | 'date_asc' | 'name_asc' | 'size_desc' | 'type_asc';
export type FilterPill = 'all' | 'image' | 'video' | 'five_star' | 'last_30' | 'geotagged' | 'hidden';

export type ExportLayout = 'preserve_hierarchy' | 'by_year' | 'by_album' | 'by_category';
export type VerifyMode = 'size' | 'sha256';

export type BackupPlanSummary = {
  total_items: number;
  to_copy: number;
  skipped_unchanged: number;
  missing_source: number;
  bytes_to_copy: number;
};

export type BackupProgress = {
  job_id: string;
  completed_files: number;
  total_files: number;
  copied_bytes: number;
  total_bytes: number;
  failed_files: number;
  mb_per_sec: number;
  eta_seconds: number;
  current_file: string;
  paused: boolean;
};

export type BackupRunResult = {
  job_id: string;
  copied: number;
  skipped: number;
  failed: number;
  cancelled: boolean;
  bytes_copied: number;
  elapsed_ms: number;
  mb_per_sec: number;
};

export type BackupProfile = {
  id: string;
  name: string;
  album_ids: string[];
  dest_path: string;
  layout: string;
  verify_mode: string;
};

export type BackupRun = {
  id: string;
  profile_name: string | null;
  dest_path: string;
  layout: string;
  verify_mode: string;
  status: string;
  copied: number;
  skipped: number;
  failed: number;
  bytes_copied: number;
  started_at: number;
  finished_at: number | null;
};

export type OrganisePlanSummary = {
  scanned: number;
  preserved_custom_folders: number;
  proposed_count: number;
};

export type OrganisePlanItem = {
  id: string;
  media_id: string;
  source_path: string;
  proposed_dest: string;
  reason: string;
  status: string;
  batch_id: string | null;
  thumbnail_path: string | null;
  tags: string[];
};

export type OrganiseBatch = {
  batch_id: string;
  item_count: number;
  executed_at: number;
};

export type ExecuteMovesResult = {
  batch_id: string;
  moved: number;
  failed: number;
  errors: string[];
};

export type IntelligenceProgress = {
  task: string;
  label: string;
  percent: number;
  detail: string;
  elapsed_ms: number;
  done: boolean;
};

export type OrganisationStrategy =
  | 'fully_ai_generated'
  | 'date_first'
  | 'category_first'
  | 'date_and_category'
  | 'event_and_location_first';

export type ConfidenceBand = 'high' | 'medium' | 'low';

export type OrganiseConfig = {
  strategy: OrganisationStrategy;
  max_depth: number;
  min_folder_files: number;
  high_confidence_threshold: number;
  medium_confidence_threshold: number;
  uncertain_folder_name: string;
  gps_radius_km: number;
  event_gap_secs: number;
};

export type FolderIssue = {
  kind: 'root_dump' | 'generic_dump_folder' | 'deep_nesting' | 'duplicate_heavy_folder';
  folder_path: string;
  affected_files: number;
  summary: string;
};

export type EventClusterSummary = {
  label: string;
  file_count: number;
  start_ts: number | null;
  end_ts: number | null;
  has_gps: boolean;
};

export type LibraryAnalysisReport = {
  total_files: number;
  total_bytes: number;
  total_folders: number;
  max_folder_depth: number;
  by_year_month: Record<string, number>;
  by_category: Record<string, number>;
  by_media_kind: Record<string, number>;
  unclassified_count: number;
  duplicate_group_count: number;
  duplicate_extra_files: number;
  event_clusters: EventClusterSummary[];
  issues: FolderIssue[];
};

export type ProposedFolderNode = {
  id: string;
  parent_id: string | null;
  name: string;
  is_protected: boolean;
  is_uncertain_default: boolean;
  rationale: string;
  confidence_avg: number;
  file_ids: string[];
};

export type ProposedFolderTree = {
  plan_id: string;
  root_id: string;
  strategy: OrganisationStrategy;
  nodes: ProposedFolderNode[];
  excluded_media_ids: string[];
};

export type TreeMutationOp =
  | { op: 'create_folder'; parent_id: string | null; name: string }
  | { op: 'rename_folder'; folder_id: string; new_name: string }
  | { op: 'delete_empty_folder'; folder_id: string }
  | { op: 'move_folder'; folder_id: string; new_parent_id: string | null }
  | { op: 'merge_folders'; source_id: string; target_id: string }
  | { op: 'split_folder'; folder_id: string; groups: [string, string[]][] }
  | { op: 'move_files'; media_ids: string[]; target_folder_id: string }
  | { op: 'exclude_files'; media_ids: string[] }
  | { op: 'set_protected'; folder_id: string; protected: boolean }
  | { op: 'set_uncertain_default'; folder_id: string };

export type FolderNodeStats = {
  file_count: number;
  subfolder_count: number;
  file_types: Record<string, number>;
  date_range: [number, number] | null;
  top_tags: string[];
  confidence_avg: number;
  sample_media_ids: string[];
};

export type OrganiseSampleItem = {
  id: string;
  filename: string;
  source_path: string;
  thumbnail_path: string | null;
  category: string | null;
  tags: string[];
};

export type FolderNodeDetails = {
  stats: FolderNodeStats;
  items: OrganiseSampleItem[];
};

export type PlannedFileMove = {
  media_id: string;
  root_id: string;
  source_path: string;
  dest_path: string;
  size_bytes: number;
  expected_sha256: string | null;
  confidence_band: ConfidenceBand;
  reason: string;
  collision_resolved: boolean;
};

export type ImmutableOrganisationPlan = {
  plan_id: string;
  root_id: string;
  root_path: string;
  plan_hash: string;
  moves: PlannedFileMove[];
  new_folders: string[];
  retained_folders: string[];
  removable_empty_folders: string[];
  unmovable_files: [string, string][];
  uncertain_count: number;
  collision_count: number;
  estimated_bytes: number;
  estimated_duration_ms: number;
};

export type MoveRecoveryStatus = {
  media_id: string;
  final_state: string;
  current_path: string;
  sha256: string | null;
  error: string | null;
};

export type JournalExecutionResult = {
  batch_id: string;
  plan_hash: string;
  journal_path: string;
  completed: number;
  failed: number;
  cancelled: boolean;
  statuses: MoveRecoveryStatus[];
  errors: string[];
};

export type OrganiserJournalSummary = {
  batch_id: string;
  started_at: number;
  total_moves: number;
  status: string;
};
