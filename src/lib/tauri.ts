import { invoke } from '@tauri-apps/api/core';
import type { SelectionDescriptorPayload } from './pagedWindow';
import type {
  Album,
  CategoryCount,
  CollageOptions,
  HtmlGalleryResult,
  ImportReport,
  SemanticSearchHit,
  SmartAlbum,
  EditParams,
  EditRevisionRecord,
  Folder,
  FolderNodeDetails,
  GeotaggedPoint,
  ImmutableOrganisationPlan,
  JournalExecutionResult,
  LibraryAnalysisReport,
  Media,
  MediaEditView,
  MediaQueryResult,
  OrganiseConfig,
  OrganiserJournalSummary,
  ProposedFolderTree,
  Root,
  ScanOutcome,
  ThumbnailMetrics,
  TreeMutationOp,
} from '../types';

export const isTauriRuntime = (): boolean =>
  typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window;

async function safeInvoke<T>(cmd: string, args: Record<string, unknown> | undefined, fallback: T): Promise<T> {
  if (!isTauriRuntime()) {
    return fallback;
  }
  return invoke<T>(cmd, args);
}

export const tauriApi = {
  listRoots: () => safeInvoke<Root[]>('list_roots', undefined, []),
  listFolders: () => safeInvoke<Folder[]>('list_folders', undefined, []),
  listAlbums: () => safeInvoke<Album[]>('list_albums', undefined, []),
  listTags: () => safeInvoke<CategoryCount[]>('list_tags', undefined, []),
  getFavouritesCount: () => safeInvoke<number>('get_favourites_count', undefined, 0),
  queryMedia: (query: Record<string, unknown>) =>
    safeInvoke<Media[]>('query_media', { query }, []),
  setFavourite: (mediaId: string, isFavourite: boolean) =>
    safeInvoke<void>('set_favourite', { mediaId, isFavourite }, undefined),
  setRating: (mediaId: string, rating: number) =>
    safeInvoke<void>('set_rating', { mediaId, rating }, undefined),
  addAndScanRoot: (path: string) =>
    invoke<ScanOutcome>('add_and_scan_root', { path }),
  rescanRoot: (path: string) =>
    invoke<ScanOutcome>('rescan_root', { path }),
  removeRoot: (rootId: string) =>
    invoke<void>('remove_root', { rootId }),
  cancelScan: () => safeInvoke<void>('cancel_scan', undefined, undefined),
  createAlbum: (name: string) => invoke<Album>('create_album', { name }),
  renameAlbum: (albumId: string, name: string) =>
    invoke<void>('rename_album', { albumId, name }, undefined),
  deleteAlbum: (albumId: string) =>
    invoke<void>('delete_album', { albumId }, undefined),
  addToAlbum: (albumId: string, mediaIds: string[]) =>
    invoke<void>('add_to_album', { albumId, mediaIds }),
  removeFromAlbum: (albumId: string, mediaIds: string[]) =>
    invoke<void>('remove_from_album', { albumId, mediaIds }),
  addSelectionToAlbum: (albumId: string, selection: Record<string, unknown>) =>
    invoke<number>('add_selection_to_album', { albumId, selection }),
  removeSelectionFromAlbum: (albumId: string, selection: Record<string, unknown>) =>
    invoke<number>('remove_selection_from_album', { albumId, selection }),
  openInExplorer: (path: string) =>
    safeInvoke<void>('open_in_explorer', { path }, undefined),
  openLogsFolder: () => safeInvoke<void>('open_logs_folder', undefined, undefined),
  generateMissingThumbnails: (priorityFolder: string | null) =>
    safeInvoke<number>('generate_missing_thumbnails', { priorityFolder }, 0),
  prioritizeThumbnails: (mediaIds: string[]) =>
    safeInvoke<void>('prioritize_thumbnails', { mediaIds }, undefined),
  setHiddenSelection: (selection: Record<string, unknown>, isHidden: boolean) =>
    invoke<number>('set_hidden_selection', { selection, isHidden }),
  getHiddenCount: () => safeInvoke<number>('get_hidden_count', undefined, 0),
  getThumbnailMetrics: () =>
    safeInvoke<ThumbnailMetrics>('get_thumbnail_metrics', undefined, {
      l1_hits: 0,
      l2_hits: 0,
      l3_decodes: 0,
      dedup_skips: 0,
      cancelled_requests: 0,
      fast_scroll_skips: 0,
      l1_bytes: 0,
      l1_entries: 0,
      avg_decode_us: 0,
      hit_rate: 0,
    }),
  setThumbnailFastScroll: (active: boolean) =>
    safeInvoke<void>('set_thumbnail_fast_scroll', { active }, undefined),
  listGeotaggedMedia: (limit = 500) =>
    safeInvoke<GeotaggedPoint[]>('list_geotagged_media', { limit }, []),
  getOsmTile: (z: number, x: number, y: number) =>
    invoke<string>('get_osm_tile', { z, x, y }),
  getMediaEdit: (mediaId: string) =>
    safeInvoke<MediaEditView | null>('get_media_edit', { mediaId }, null),
  saveMediaEdit: (mediaId: string, params: EditParams) =>
    invoke<MediaEditView>('save_media_edit', { mediaId, params }),
  resetMediaEdit: (mediaId: string) =>
    invoke<void>('reset_media_edit', { mediaId }),
  exportEditedCopy: (mediaId: string, destDir: string, params: EditParams) =>
    invoke<string>('export_edited_copy', { mediaId, destDir, params }),
  batchApplyEdit: (selection: Record<string, unknown>, params: EditParams) =>
    invoke<number>('batch_apply_edit', { selection, params }),
  listEditRevisions: (mediaId: string) =>
    safeInvoke<EditRevisionRecord[]>('list_edit_revisions_cmd', { mediaId }, []),
  undoMediaEdit: (mediaId: string) =>
    invoke<MediaEditView | null>('undo_media_edit_cmd', { mediaId }),
  restoreEditRevision: (mediaId: string, revisionId: string) =>
    invoke<MediaEditView | null>('restore_edit_revision_cmd', { mediaId, revisionId }),
  runIntelligenceClassification: (runOcr: boolean) =>
    invoke<MediaQueryResult>('run_intelligence_classification', { runOcr }),
  cancelIntelligenceTask: (task: string) =>
    safeInvoke<void>('cancel_intelligence_task', { task }, undefined),
  analyseLibrary: (rootId: string | null) =>
    invoke<LibraryAnalysisReport>('analyse_library_cmd', { rootId }),
  generateFolderStructure: (
    rootId: string | null,
    config: OrganiseConfig,
    previousTree: ProposedFolderTree | null,
  ) => invoke<ProposedFolderTree>('generate_folder_structure_cmd', { rootId, config, previousTree }),
  mutateFolderTree: (tree: ProposedFolderTree, op: TreeMutationOp) =>
    invoke<ProposedFolderTree>('mutate_folder_tree_cmd', { tree, op }),
  getFolderNodeDetails: (tree: ProposedFolderTree, folderId: string) =>
    invoke<FolderNodeDetails>('get_folder_node_details_cmd', { tree, folderId }),
  previewOrganisationPlan: (tree: ProposedFolderTree, config: OrganiseConfig) =>
    invoke<ImmutableOrganisationPlan>('preview_organisation_plan_cmd', { tree, config }),
  executeOrganisationPlanV2: (plan: ImmutableOrganisationPlan) =>
    invoke<JournalExecutionResult>('execute_organisation_plan_v2', { plan }),
  listOrganiseJournals: () =>
    safeInvoke<OrganiserJournalSummary[]>('list_organise_journals_cmd', undefined, []),
  recoverOrganiserJournals: () =>
    invoke<JournalExecutionResult[]>('recover_organiser_journals_cmd'),
  rollbackOrganiserJournal: (batchId: string) =>
    invoke<JournalExecutionResult>('rollback_organiser_journal_cmd', { batchId }),
  openWithDefaultApp: (path: string) => invoke<void>('open_with_default_app', { path }),
  setRootWatchEnabled: (rootId: string, enabled: boolean) =>
    invoke<void>('set_root_watch_enabled', { rootId, enabled }),
  relocateRoot: (rootId: string, newPath: string) =>
    invoke<number>('relocate_root_cmd', { rootId, newPath }),
  renderCollage: (
    selection: SelectionDescriptorPayload,
    destDir: string | null,
    format: 'jpg' | 'png',
    options: CollageOptions,
  ) => invoke<string>('render_collage_cmd', { selection, destDir, format, options }),
  exportHtmlGallery: (
    selection: SelectionDescriptorPayload,
    destDir: string,
    title: string,
    maxEdge?: number,
  ) => invoke<HtmlGalleryResult>('export_html_gallery_cmd', { selection, destDir, title, maxEdge }),
  importFolder: (sourceDir: string, destDir: string) =>
    invoke<ImportReport>('import_folder_cmd', { sourceDir, destDir }),
  exportForShare: (
    selection: SelectionDescriptorPayload,
    destDir: string,
    maxEdge?: number,
    openFolder?: boolean,
  ) => invoke<string[]>('export_for_share_cmd', { selection, destDir, maxEdge, openFolder }),
  semanticSearch: (query: string, limit?: number) =>
    safeInvoke<SemanticSearchHit[]>('semantic_search_cmd', { query, limit }, []),
  listSmartAlbums: () => safeInvoke<SmartAlbum[]>('list_smart_albums_cmd', undefined, []),
  createSmartAlbum: (name: string, query: Record<string, unknown>) =>
    invoke<SmartAlbum>('create_smart_album_cmd', { name, query }),
  deleteSmartAlbum: (id: string) => invoke<void>('delete_smart_album_cmd', { id }),
};
