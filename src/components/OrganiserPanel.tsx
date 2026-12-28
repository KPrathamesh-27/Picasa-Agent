import React, { useCallback, useEffect, useMemo, useState } from 'react';
import { convertFileSrc } from '@tauri-apps/api/core';
import { isTauriRuntime, tauriApi } from '../lib/tauri';
import { flattenProposedTree, nextTreeKeyAction } from '../lib/organiserTree';
import { formatBytes, formatDate } from '../library';
import type {
  Folder,
  FolderNodeDetails,
  ImmutableOrganisationPlan,
  JournalExecutionResult,
  LibraryAnalysisReport,
  OrganiseConfig,
  OrganisationStrategy,
  OrganiserJournalSummary,
  ProposedFolderTree,
  Root,
  TreeMutationOp,
} from '../types';

const DEFAULT_CONFIG: OrganiseConfig = {
  strategy: 'fully_ai_generated',
  max_depth: 4,
  min_folder_files: 3,
  high_confidence_threshold: 0.72,
  medium_confidence_threshold: 0.45,
  uncertain_folder_name: 'Unsorted',
  gps_radius_km: 15,
  event_gap_secs: 86_400,
};

const STRATEGY_LABELS: Record<OrganisationStrategy, string> = {
  fully_ai_generated: 'Fully AI-Generated (Recommended)',
  date_first: 'Date First (Year / Month)',
  category_first: 'Category First',
  date_and_category: 'Date + Category',
  event_and_location_first: 'Event & Location First',
};

export function OrganiserPanel({
  roots,
  running = false,
  onCancel,
  onStatus,
  onExecuted,
}: {
  roots: Root[];
  running?: boolean;
  onCancel?: () => void;
  onStatus: (msg: string) => void;
  onExecuted: () => void;
}) {
  const [rootId, setRootId] = useState<string>('');
  const [config, setConfig] = useState<OrganiseConfig>(DEFAULT_CONFIG);
  const [currentFolders, setCurrentFolders] = useState<Folder[]>([]);
  const [analysis, setAnalysis] = useState<LibraryAnalysisReport | null>(null);
  const [tree, setTree] = useState<ProposedFolderTree | null>(null);
  const [hasUserEdits, setHasUserEdits] = useState(false);
  const [confirmRegen, setConfirmRegen] = useState(false);
  const [expanded, setExpanded] = useState<Set<string>>(() => new Set());
  const [selectedFolderId, setSelectedFolderId] = useState<string | null>(null);
  const [nodeDetails, setNodeDetails] = useState<FolderNodeDetails | null>(null);
  const [selectedMediaIds, setSelectedMediaIds] = useState<Set<string>>(() => new Set());
  const [centreFilter, setCentreFilter] = useState('');
  const [centreTab, setCentreTab] = useState<'folder' | 'preview' | 'analysis'>('analysis');
  const [preview, setPreview] = useState<ImmutableOrganisationPlan | null>(null);
  const [executeConfirmed, setExecuteConfirmed] = useState(false);
  const [lastResult, setLastResult] = useState<JournalExecutionResult | null>(null);
  const [journals, setJournals] = useState<OrganiserJournalSummary[]>([]);
  const [dragFolderId, setDragFolderId] = useState<string | null>(null);
  const [renameDraft, setRenameDraft] = useState('');
  const [newSubfolderName, setNewSubfolderName] = useState('');
  const [mergeTargetId, setMergeTargetId] = useState('');
  const [moveTargetId, setMoveTargetId] = useState('');
  const [busy, setBusy] = useState(false);

  const isBusy = busy || running;

  const refreshMetadata = useCallback(async () => {
    if (!isTauriRuntime()) return;
    const [f, j] = await Promise.all([tauriApi.listFolders(), tauriApi.listOrganiseJournals()]);
    setCurrentFolders(f);
    setJournals(j);
  }, []);

  useEffect(() => {
    void refreshMetadata();
  }, [refreshMetadata]);

  const flatRows = useMemo(
    () => (tree ? flattenProposedTree(tree.nodes, expanded) : []),
    [tree, expanded],
  );

  const selectedNode = useMemo(
    () => tree?.nodes.find((n) => n.id === selectedFolderId) ?? null,
    [tree, selectedFolderId],
  );

  useEffect(() => {
    if (!tree || !selectedFolderId || !isTauriRuntime()) {
      setNodeDetails(null);
      return;
    }
    let cancelled = false;
    void tauriApi
      .getFolderNodeDetails(tree, selectedFolderId)
      .then((d) => {
        if (!cancelled) setNodeDetails(d);
      })
      .catch(() => {
        if (!cancelled) setNodeDetails(null);
      });
    return () => {
      cancelled = true;
    };
  }, [tree, selectedFolderId]);

  useEffect(() => {
    if (selectedNode) setRenameDraft(selectedNode.name);
    setSelectedMediaIds(new Set());
  }, [selectedNode]);

  const runAnalyse = async () => {
    setBusy(true);
    try {
      const rep = await tauriApi.analyseLibrary(rootId || null);
      setAnalysis(rep);
      setCentreTab('analysis');
      onStatus(`Analysed ${rep.total_files.toLocaleString()} files across ${rep.total_folders} folders.`);
    } catch (e) {
      onStatus(`Analyse failed: ${String(e)}`);
    } finally {
      setBusy(false);
    }
  };

  const runGenerate = async (force = false) => {
    if (tree && hasUserEdits && !force) {
      setConfirmRegen(true);
      return;
    }
    setConfirmRegen(false);
    setBusy(true);
    try {
      const next = await tauriApi.generateFolderStructure(rootId || null, config, tree);
      setTree(next);
      setPreview(null);
      setExecuteConfirmed(false);
      setHasUserEdits(false);
      const topIds = new Set(next.nodes.filter((n) => !n.parent_id).map((n) => n.id));
      setExpanded(topIds);
      const firstId = next.nodes[0]?.id ?? null;
      setSelectedFolderId(firstId);
      setCentreTab('folder');
      onStatus(`Generated ${next.nodes.length} proposed folders (${STRATEGY_LABELS[config.strategy]}).`);
    } catch (e) {
      onStatus(`Generate failed: ${String(e)}`);
    } finally {
      setBusy(false);
    }
  };

  const applyMutation = async (op: TreeMutationOp, notice?: string) => {
    if (!tree) return;
    setBusy(true);
    try {
      const next = await tauriApi.mutateFolderTree(tree, op);
      setTree(next);
      setPreview(null);
      setExecuteConfirmed(false);
      setHasUserEdits(true);
      if (notice) onStatus(notice);
    } catch (e) {
      onStatus(`Edit rejected: ${String(e)}`);
    } finally {
      setBusy(false);
    }
  };

  const runPreview = async () => {
    if (!tree) return;
    setBusy(true);
    try {
      const p = await tauriApi.previewOrganisationPlan(tree, config);
      setPreview(p);
      setExecuteConfirmed(false);
      setCentreTab('preview');
      onStatus(`Preview ready: ${p.moves.length.toLocaleString()} move(s), ${p.collision_count} collision(s) resolved.`);
    } catch (e) {
      onStatus(`Preview failed: ${String(e)}`);
    } finally {
      setBusy(false);
    }
  };

  const runExecute = async () => {
    if (!preview || !executeConfirmed) return;
    setBusy(true);
    try {
      const res = await tauriApi.executeOrganisationPlanV2(preview);
      setLastResult(res);
      setPreview(null);
      setExecuteConfirmed(false);
      await refreshMetadata();
      onExecuted();
      onStatus(
        res.cancelled
          ? `Execution cancelled (${res.completed} completed).`
          : `Executed ${res.completed} verified move(s), ${res.failed} failed.`,
      );
    } catch (e) {
      onStatus(`Execute rejected: ${String(e)}`);
    } finally {
      setBusy(false);
    }
  };

  const runUndoJournal = async (batchId: string) => {
    setBusy(true);
    try {
      const res = await tauriApi.rollbackOrganiserJournal(batchId);
      setLastResult(res);
      await refreshMetadata();
      onExecuted();
      onStatus(`Rolled back ${res.completed} move(s) from journal ${batchId.slice(0, 8)}.`);
    } catch (e) {
      onStatus(`Rollback failed: ${String(e)}`);
    } finally {
      setBusy(false);
    }
  };

  const filteredNodeItems = useMemo(() => {
    const list = nodeDetails?.items ?? [];
    const q = centreFilter.trim().toLowerCase();
    return q ? list.filter((it) => it.filename.toLowerCase().includes(q)) : list;
  }, [nodeDetails, centreFilter]);

  const filteredPreviewMoves = useMemo(() => {
    const list = preview?.moves ?? [];
    const q = centreFilter.trim().toLowerCase();
    return q
      ? list.filter(
          (m) =>
            m.source_path.toLowerCase().includes(q) || m.dest_path.toLowerCase().includes(q),
        )
      : list;
  }, [preview, centreFilter]);

  const handleTreeKeyDown = (e: React.KeyboardEvent<HTMLDivElement>) => {
    const act = nextTreeKeyAction(e.key, flatRows, selectedFolderId, expanded);
    if (!act.selectId && !act.toggleExpandId) return;
    e.preventDefault();
    if (act.selectId) setSelectedFolderId(act.selectId);
    if (act.toggleExpandId) {
      setExpanded((prev) => {
        const next = new Set(prev);
        if (next.has(act.toggleExpandId!)) next.delete(act.toggleExpandId!);
        else next.add(act.toggleExpandId!);
        return next;
      });
    }
  };

  const visibleCurrentFolders = useMemo(
    () => (rootId ? currentFolders.filter((f) => f.root_id === rootId) : currentFolders),
    [currentFolders, rootId],
  );

  return (
    <div className="organiser-designer">
      <div className="organiser-topbar">
        <div className="organiser-controls">
          <select
            aria-label="Library root"
            className="detector-select"
            value={rootId}
            onChange={(e) => setRootId(e.target.value)}
          >
            <option value="">All Indexed Roots</option>
            {roots.map((r) => (
              <option key={r.id} value={r.id}>
                {r.path.replace(/^\\\\\?\\/, '')}
              </option>
            ))}
          </select>
          <select
            aria-label="Organisation strategy"
            className="detector-select"
            value={config.strategy}
            onChange={(e) =>
              setConfig((c) => ({ ...c, strategy: e.target.value as OrganisationStrategy }))
            }
          >
            {Object.entries(STRATEGY_LABELS).map(([k, label]) => (
              <option key={k} value={k}>
                {label}
              </option>
            ))}
          </select>
          <button type="button" className="secondary" disabled={isBusy} onClick={() => void runAnalyse()}>
            Analyse Library
          </button>
          <button type="button" className="secondary" disabled={isBusy} onClick={() => void runGenerate(false)}>
            {tree ? 'Regenerate' : 'Generate Structure'}
          </button>
          <button type="button" className="secondary" disabled={isBusy || !tree} onClick={() => void runPreview()}>
            Preview Changes
          </button>
          <button
            type="button"
            disabled={isBusy || !preview || !executeConfirmed}
            onClick={() => void runExecute()}
          >
            Execute Organisation
          </button>
          {isBusy && onCancel && (
            <button type="button" className="secondary" onClick={onCancel}>
              Cancel
            </button>
          )}
          {journals[0] && (
            <button
              type="button"
              className="secondary"
              disabled={isBusy}
              onClick={() => void runUndoJournal(journals[0].batch_id)}
            >
              Undo Last Batch
            </button>
          )}
        </div>
        {confirmRegen && (
          <div className="organiser-warning" role="alert">
            <span>Regenerating keeps protected folders and exclusions, but will rebuild non-protected folders.</span>
            <div className="backup-actions">
              <button type="button" className="mini" onClick={() => void runGenerate(true)}>
                Confirm Regenerate
              </button>
              <button type="button" className="mini secondary" onClick={() => setConfirmRegen(false)}>
                Keep Current
              </button>
            </div>
          </div>
        )}
      </div>

      <div className="organiser-panes">
        {/* Left Panel: Current vs Proposed Tree */}
        <aside className="organiser-pane organiser-left">
          <h3>Proposed Folder Tree</h3>
          {!tree ? (
            <p className="muted">Run "Generate Structure" to design a hierarchy from your library.</p>
          ) : (
            <div
              className="organiser-tree"
              role="tree"
              aria-label="Proposed folder hierarchy"
              tabIndex={0}
              onKeyDown={handleTreeKeyDown}
            >
              {flatRows.map(({ node, depth, hasChildren }) => {
                const isSelected = node.id === selectedFolderId;
                const isExpanded = expanded.has(node.id);
                return (
                  <div
                    key={node.id}
                    role="treeitem"
                    aria-selected={isSelected}
                    aria-expanded={hasChildren ? isExpanded : undefined}
                    draggable={!node.is_protected}
                    onDragStart={() => setDragFolderId(node.id)}
                    onDragOver={(e) => e.preventDefault()}
                    onDrop={() => {
                      if (dragFolderId && dragFolderId !== node.id) {
                        void applyMutation(
                          { op: 'move_folder', folder_id: dragFolderId, new_parent_id: node.id },
                          'Moved folder.',
                        );
                      }
                      setDragFolderId(null);
                    }}
                    className={`organiser-tree-row${isSelected ? ' selected' : ''}`}
                    style={{ paddingLeft: 8 + depth * 14 }}
                    onClick={() => {
                      setSelectedFolderId(node.id);
                      setCentreTab('folder');
                    }}
                  >
                    {hasChildren ? (
                      <button
                        type="button"
                        className="tree-chevron"
                        aria-label={isExpanded ? 'Collapse' : 'Expand'}
                        onClick={(e) => {
                          e.stopPropagation();
                          setExpanded((prev) => {
                            const next = new Set(prev);
                            if (next.has(node.id)) next.delete(node.id);
                            else next.add(node.id);
                            return next;
                          });
                        }}
                      >
                        {isExpanded ? '▾' : '▸'}
                      </button>
                    ) : (
                      <span className="tree-chevron-spacer" />
                    )}
                    <span className="tree-label">{node.name}</span>
                    <span className="count-pill">{node.file_ids.length}</span>
                    {node.is_protected && <span className="badge-protected">Protected</span>}
                    {node.is_uncertain_default && <span className="badge-uncertain">Uncertain</span>}
                  </div>
                );
              })}
            </div>
          )}

          <h3 style={{ marginTop: 14 }}>Current Folders ({visibleCurrentFolders.length})</h3>
          <div className="organiser-current-list">
            {visibleCurrentFolders.slice(0, 60).map((f) => (
              <div key={f.id} className="muted" style={{ fontSize: 12, padding: '2px 0' }}>
                {f.name} ({f.file_count})
              </div>
            ))}
          </div>
        </aside>

        {/* Centre Panel: Analysis / Folder Contents / Before-After Preview */}
        <section className="organiser-pane organiser-centre">
          <div className="organiser-tabs">
            <button
              type="button"
              className={`pill${centreTab === 'analysis' ? ' active' : ''}`}
              onClick={() => setCentreTab('analysis')}
            >
              Analysis
            </button>
            <button
              type="button"
              className={`pill${centreTab === 'folder' ? ' active' : ''}`}
              onClick={() => setCentreTab('folder')}
            >
              Folder Contents
            </button>
            <button
              type="button"
              className={`pill${centreTab === 'preview' ? ' active' : ''}`}
              onClick={() => setCentreTab('preview')}
            >
              Before & After ({preview?.moves.length ?? 0})
            </button>
            <input
              type="search"
              className="search-input"
              placeholder="Filter filenames or paths…"
              value={centreFilter}
              onChange={(e) => setCentreFilter(e.target.value)}
            />
          </div>

          {centreTab === 'analysis' && (
            <div className="organiser-section">
              {!analysis ? (
                <div className="empty">Click "Analyse Library" to inspect folders, duplicates, and categories.</div>
              ) : (
                <>
                  <div className="organiser-metrics">
                    <div className="metric-card"><strong>{analysis.total_files.toLocaleString()}</strong><span>Files</span></div>
                    <div className="metric-card"><strong>{formatBytes(analysis.total_bytes)}</strong><span>Total Size</span></div>
                    <div className="metric-card"><strong>{analysis.total_folders}</strong><span>Folders (max depth {analysis.max_folder_depth})</span></div>
                    <div className="metric-card"><strong>{analysis.unclassified_count}</strong><span>Unclassified</span></div>
                    <div className="metric-card"><strong>{analysis.duplicate_group_count}</strong><span>Duplicate Groups</span></div>
                    <div className="metric-card"><strong>{analysis.event_clusters.length}</strong><span>Event Clusters</span></div>
                  </div>
                  {analysis.issues.length > 0 && (
                    <div className="backup-card" style={{ marginTop: 12 }}>
                      <h4>Organisation Issues</h4>
                      {analysis.issues.map((iss, i) => (
                        <div key={i} className="muted" style={{ fontSize: 12.5, padding: '3px 0' }}>
                          • {iss.summary}
                        </div>
                      ))}
                    </div>
                  )}
                </>
              )}
            </div>
          )}

          {centreTab === 'folder' && (
            <div className="organiser-section">
              {!selectedNode ? (
                <div className="empty">Select a proposed folder on the left to inspect its files.</div>
              ) : (
                <>
                  {selectedMediaIds.size > 0 && tree && (
                    <div className="selection-bar" style={{ marginBottom: 10 }}>
                      <span>{selectedMediaIds.size} selected</span>
                      <select
                        className="detector-select"
                        value={moveTargetId}
                        onChange={(e) => setMoveTargetId(e.target.value)}
                      >
                        <option value="">Move to folder…</option>
                        {tree.nodes
                          .filter((n) => n.id !== selectedNode.id)
                          .map((n) => (
                            <option key={n.id} value={n.id}>
                              {n.name}
                            </option>
                          ))}
                      </select>
                      <button
                        type="button"
                        className="mini"
                        disabled={!moveTargetId}
                        onClick={() =>
                          void applyMutation(
                            {
                              op: 'move_files',
                              media_ids: Array.from(selectedMediaIds),
                              target_folder_id: moveTargetId,
                            },
                            'Moved selected files.',
                          )
                        }
                      >
                        Move Files
                      </button>
                      <button
                        type="button"
                        className="mini secondary"
                        onClick={() =>
                          void applyMutation(
                            { op: 'exclude_files', media_ids: Array.from(selectedMediaIds) },
                            'Excluded files from organisation.',
                          )
                        }
                      >
                        Exclude Files
                      </button>
                    </div>
                  )}
                  <div className="dup-cards">
                    {filteredNodeItems.map((item) => {
                      const checked = selectedMediaIds.has(item.id);
                      return (
                        <label key={item.id} className="dup-card" title={item.source_path}>
                          <input
                            type="checkbox"
                            checked={checked}
                            onChange={() =>
                              setSelectedMediaIds((prev) => {
                                const next = new Set(prev);
                                if (next.has(item.id)) next.delete(item.id);
                                else next.add(item.id);
                                return next;
                              })
                            }
                          />
                          {item.thumbnail_path ? (
                            <img src={convertFileSrc(item.thumbnail_path)} alt={item.filename} />
                          ) : (
                            <div className="no-thumb">No thumb</div>
                          )}
                          <span>{item.filename}</span>
                        </label>
                      );
                    })}
                  </div>
                </>
              )}
            </div>
          )}

          {centreTab === 'preview' && (
            <div className="organiser-section">
              {!preview ? (
                <div className="empty">Click "Preview Changes" to generate an immutable before-and-after plan.</div>
              ) : (
                <>
                  <div className="organiser-metrics" style={{ marginBottom: 10 }}>
                    <div className="metric-card"><strong>{preview.moves.length}</strong><span>Files to Move</span></div>
                    <div className="metric-card"><strong>{preview.new_folders.length}</strong><span>New Folders</span></div>
                    <div className="metric-card"><strong>{preview.uncertain_count}</strong><span>Uncertain</span></div>
                    <div className="metric-card"><strong>{preview.collision_count}</strong><span>Collisions Resolved</span></div>
                    <div className="metric-card"><strong>{preview.unmovable_files.length}</strong><span>Unmovable</span></div>
                    <div className="metric-card"><strong>{formatBytes(preview.estimated_bytes)}</strong><span>~{(preview.estimated_duration_ms / 1000).toFixed(1)}s est.</span></div>
                  </div>
                  <label style={{ display: 'flex', alignItems: 'center', gap: 8, marginBottom: 10, fontSize: 13 }}>
                    <input
                      type="checkbox"
                      checked={executeConfirmed}
                      onChange={(e) => setExecuteConfirmed(e.target.checked)}
                    />
                    I have reviewed the before-and-after paths and approve moving files on disk.
                  </label>
                  <div className="organiser-diff-list">
                    {filteredPreviewMoves.slice(0, 200).map((m) => (
                      <div key={m.media_id} className="organiser-diff-row">
                        <div className="muted">{m.source_path}</div>
                        <div>→ {m.dest_path}</div>
                        <div className="backup-actions" style={{ marginTop: 2 }}>
                          <span className="count-pill">{m.confidence_band}</span>
                          {m.collision_resolved && <span className="badge-uncertain">Renamed (collision)</span>}
                        </div>
                      </div>
                    ))}
                  </div>
                </>
              )}
            </div>
          )}

          {lastResult && (
            <div className="backup-card" style={{ marginTop: 12 }}>
              <h4>Execution / Recovery Status ({lastResult.batch_id.slice(0, 8)})</h4>
              <p className="muted">
                Completed: {lastResult.completed} · Failed: {lastResult.failed} · Cancelled: {String(lastResult.cancelled)}
              </p>
              {lastResult.errors.slice(0, 5).map((err, i) => (
                <div key={i} style={{ color: 'var(--md-error)', fontSize: 12 }}>
                  {err}
                </div>
              ))}
            </div>
          )}
        </section>

        {/* Right Panel: Folder Inspector & Stage C Actions */}
        <aside className="organiser-pane organiser-right">
          <h3>Folder Inspector</h3>
          {!selectedNode ? (
            <p className="muted">Select a proposed folder to view rationale, confidence, and edit controls.</p>
          ) : (
            <div className="organiser-inspector">
              <p><strong>{selectedNode.name}</strong></p>
              <p className="muted" style={{ fontSize: 12.5 }}>{selectedNode.rationale}</p>
              <p style={{ fontSize: 12.5 }}>
                Confidence: <strong>{(selectedNode.confidence_avg * 100).toFixed(0)}%</strong> · Files: <strong>{nodeDetails?.stats.file_count ?? selectedNode.file_ids.length}</strong> · Subfolders: <strong>{nodeDetails?.stats.subfolder_count ?? 0}</strong>
              </p>
              {nodeDetails?.stats.date_range && (
                <p className="muted" style={{ fontSize: 12 }}>
                  Dates: {formatDate(nodeDetails.stats.date_range[0])} – {formatDate(nodeDetails.stats.date_range[1])}
                </p>
              )}
              {nodeDetails && nodeDetails.stats.top_tags.length > 0 && (
                <div style={{ display: 'flex', flexWrap: 'wrap', gap: 4, margin: '6px 0' }}>
                  {nodeDetails.stats.top_tags.map((t) => (
                    <span key={t} className="count-pill">{t}</span>
                  ))}
                </div>
              )}

              <div className="organiser-edit-group">
                <input
                  type="text"
                  aria-label="Rename folder"
                  value={renameDraft}
                  onChange={(e) => setRenameDraft(e.target.value)}
                />
                <button
                  type="button"
                  className="mini"
                  disabled={isBusy || selectedNode.is_protected}
                  onClick={() =>
                    void applyMutation(
                      { op: 'rename_folder', folder_id: selectedNode.id, new_name: renameDraft },
                      'Renamed folder.',
                    )
                  }
                >
                  Rename
                </button>
              </div>

              <div className="organiser-edit-group">
                <input
                  type="text"
                  aria-label="New subfolder name"
                  placeholder="New subfolder…"
                  value={newSubfolderName}
                  onChange={(e) => setNewSubfolderName(e.target.value)}
                />
                <button
                  type="button"
                  className="mini"
                  disabled={isBusy || !newSubfolderName.trim()}
                  onClick={() => {
                    void applyMutation(
                      { op: 'create_folder', parent_id: selectedNode.id, name: newSubfolderName },
                      'Created subfolder.',
                    );
                    setNewSubfolderName('');
                  }}
                >
                  Add Subfolder
                </button>
              </div>

              {tree && (
                <div className="organiser-edit-group">
                  <select
                    aria-label="Merge into folder"
                    className="detector-select"
                    value={mergeTargetId}
                    onChange={(e) => setMergeTargetId(e.target.value)}
                  >
                    <option value="">Merge into…</option>
                    {tree.nodes
                      .filter((n) => n.id !== selectedNode.id)
                      .map((n) => (
                        <option key={n.id} value={n.id}>
                          {n.name}
                        </option>
                      ))}
                  </select>
                  <button
                    type="button"
                    className="mini"
                    disabled={isBusy || !mergeTargetId || selectedNode.is_protected}
                    onClick={() =>
                      void applyMutation(
                        { op: 'merge_folders', source_id: selectedNode.id, target_id: mergeTargetId },
                        'Merged folders.',
                      )
                    }
                  >
                    Merge
                  </button>
                </div>
              )}

              <div className="backup-actions" style={{ marginTop: 8, flexWrap: 'wrap' }}>
                <button
                  type="button"
                  className="mini secondary"
                  disabled={isBusy}
                  onClick={() =>
                    void applyMutation({
                      op: 'set_protected',
                      folder_id: selectedNode.id,
                      protected: !selectedNode.is_protected,
                    })
                  }
                >
                  {selectedNode.is_protected ? 'Unprotect' : 'Protect Folder'}
                </button>
                <button
                  type="button"
                  className="mini secondary"
                  disabled={isBusy}
                  onClick={() =>
                    void applyMutation({
                      op: 'set_uncertain_default',
                      folder_id: selectedNode.id,
                    })
                  }
                >
                  Set Uncertain Default
                </button>
                <button
                  type="button"
                  className="mini secondary"
                  disabled={isBusy || selectedNode.is_protected || selectedNode.file_ids.length > 0}
                  onClick={() =>
                    void applyMutation(
                      { op: 'delete_empty_folder', folder_id: selectedNode.id },
                      'Deleted empty folder.',
                    )
                  }
                >
                  Delete Empty
                </button>
              </div>
            </div>
          )}

          {journals.length > 0 && (
            <div style={{ marginTop: 16 }}>
              <h4>Execution Journals</h4>
              {journals.slice(0, 6).map((j) => (
                <div key={j.batch_id} className="profile-row" style={{ justifyContent: 'space-between', marginTop: 4 }}>
                  <span className="muted" style={{ fontSize: 12 }}>
                    {formatDate(j.started_at)} · {j.total_moves} ({j.status})
                  </span>
                  <button
                    type="button"
                    className="mini"
                    disabled={isBusy}
                    onClick={() => void runUndoJournal(j.batch_id)}
                  >
                    Undo
                  </button>
                </div>
              ))}
            </div>
          )}
        </aside>
      </div>
    </div>
  );
}
