import React, { useEffect, useState } from 'react';
import { convertFileSrc, invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { isTauriRuntime } from '../lib/tauri';
import { formatBytes } from '../library';
import type {
  DuplicateGroup,
  FaceDetectionProgress,
  FaceDetectionSummary,
  FaceDetectorAvailability,
  FaceDetectorModel,
  Media,
  MergeSuggestion,
  PersonView,
} from '../types';

export function DuplicatesView({
  kind,
  running = false,
  onCancel,
  onStatus,
  onOpenItem,
}: {
  kind: 'exact' | 'similar';
  running?: boolean;
  onCancel?: () => void;
  onStatus: (msg: string) => void;
  onOpenItem: (items: Media[], idx: number) => void;
}) {
  const [groups, setGroups] = useState<DuplicateGroup[]>([]);
  const [scanning, setScanning] = useState(false);
  const isBusy = scanning || running;

  const load = async () => {
    if (!isTauriRuntime()) return;
    const res = await invoke<DuplicateGroup[]>('list_duplicate_groups', { kind });
    setGroups(res);
  };

  useEffect(() => {
    void load();
  }, [kind]);

  const runScan = async () => {
    setScanning(true);
    try {
      const [exactCount, similarCount] = await invoke<[number, number]>('run_duplicate_scan');
      await load();
      onStatus(
        `Duplicate scan complete: ${exactCount} exact group(s), ${similarCount} visually similar group(s).`,
      );
    } catch (e) {
      onStatus(`Duplicate scan failed: ${String(e)}`);
    } finally {
      setScanning(false);
    }
  };

  return (
    <div className="intel-panel">
      <div className="intel-header">
        <div>
          <strong>{kind === 'exact' ? 'Exact Duplicates (SHA-256)' : 'Visually Similar Photos (dHash)'}</strong>
          <p className="muted">
            Original files are never deleted automatically. Review groups below.
          </p>
        </div>
        <div className="backup-actions">
          <button type="button" disabled={isBusy} onClick={() => void runScan()}>
            {isBusy ? 'Scanning…' : 'Scan for Duplicates'}
          </button>
          {isBusy && onCancel && (
            <button type="button" className="secondary" onClick={onCancel}>
              Cancel
            </button>
          )}
        </div>
      </div>

      {groups.length === 0 ? (
        <div className="empty">No {kind} groups found yet. Click "Scan for Duplicates" to analyze.</div>
      ) : (
        <div className="dup-list">
          {groups.map((g) => (
            <div key={g.id} className="dup-group">
              <div className="dup-group-head">
                <span>{g.items.length} matching files</span>
                <span className="muted">{g.id}</span>
              </div>
              <div className="dup-cards">
                {g.items.map((item, idx) => (
                  <div
                    key={item.id}
                    className="dup-card"
                    onClick={() => onOpenItem(g.items, idx)}
                  >
                    {item.thumbnail_path ? (
                      <img src={convertFileSrc(item.thumbnail_path)} alt={item.filename} />
                    ) : (
                      <div className="no-thumb">{item.mime_type}</div>
                    )}
                    <span title={item.path}>{item.filename}</span>
                    <small className="muted">{formatBytes(item.size_bytes)}</small>
                  </div>
                ))}
              </div>
            </div>
          ))}
        </div>
      )}
    </div>
  );
}

export function PeopleView({
  running = false,
  onCancel,
  onStatus,
  onSelectPerson,
}: {
  running?: boolean;
  onCancel?: () => void;
  onStatus: (msg: string) => void;
  onSelectPerson: (person: PersonView) => void;
}) {
  const [enabled, setEnabled] = useState(false);
  const [detectorModel, setDetectorModel] = useState<FaceDetectorModel>('scrfd_buffalo_l');
  const [availability, setAvailability] = useState<FaceDetectorAvailability>({
    scrfd_buffalo_l: false,
    ultra_light_rfb_320: false,
    pyramidbox_onnx: false,
    windows_native: true,
  });
  const [people, setPeople] = useState<PersonView[]>([]);
  const [suggestions, setSuggestions] = useState<MergeSuggestion[]>([]);
  const [unassignedCount, setUnassignedCount] = useState(0);
  const [busy, setBusy] = useState(false);
  const isBusy = busy || running;
  const [progress, setProgress] = useState<FaceDetectionProgress | null>(null);
  const [stageLogs, setStageLogs] = useState<string[]>([]);
  const [editingId, setEditingId] = useState<string | null>(null);
  const [nameInput, setNameInput] = useState('');
  const [selectedPeople, setSelectedPeople] = useState<string[]>([]);

  const load = async () => {
    if (!isTauriRuntime()) return;
    const [isEnabled, model, avail, list, suggs, unassigned] = await Promise.all([
      invoke<boolean>('get_face_processing_enabled'),
      invoke<FaceDetectorModel>('get_face_detector_model'),
      invoke<FaceDetectorAvailability>('get_face_detector_availability'),
      invoke<PersonView[]>('list_people'),
      invoke<MergeSuggestion[]>('list_merge_suggestions'),
      invoke<number>('get_unassigned_face_count'),
    ]);
    setEnabled(isEnabled);
    setDetectorModel(model);
    setAvailability(avail);
    setPeople(list);
    setSuggestions(suggs);
    setUnassignedCount(unassigned);
  };

  useEffect(() => {
    void load();
    if (!isTauriRuntime()) return;
    const unlistenPromise = listen<FaceDetectionProgress>('face-detection-progress', (ev) => {
      const p = ev.payload;
      setProgress(p);
      if (p.completed) {
        setStageLogs((prev) => (prev.includes(p.message) ? prev : [...prev, p.message]));
      }
      onStatus(p.message);
    });
    return () => {
      void unlistenPromise.then((u) => u());
    };
  }, []);

  const changeDetectorModel = async (next: FaceDetectorModel) => {
    await invoke('set_face_detector_model', { model: next });
    setDetectorModel(next);
    onStatus(`Face detector set to ${next}. Click "Detect Faces" to re-scan.`);
  };

  const toggleConsent = async (next: boolean) => {
    await invoke('set_face_processing_enabled', { enabled: next });
    setEnabled(next);
    onStatus(next ? 'Local face detection enabled.' : 'Face detection disabled.');
  };

  const runDetection = async (forceRescan = false) => {
    setBusy(true);
    setProgress(null);
    setStageLogs([]);
    try {
      const summary = await invoke<FaceDetectionSummary>('run_face_detection', { forceRescan });
      await load();
      if (summary.scanned_images === 0) {
        onStatus('All photos already scanned — 0 new images to process.');
      } else {
        onStatus(
          `Scanned ${summary.scanned_images} photo(s): ${summary.attached_to_existing} matched existing people, ${summary.clusters} new cluster(s), ${summary.unassigned} unassigned, ${summary.non_living_rejected} non-living rejected in ${(summary.elapsed_ms / 1000).toFixed(1)}s [${summary.model_version}].`,
        );
      }
    } catch (e) {
      onStatus(`Face detection failed: ${String(e)}`);
    } finally {
      setBusy(false);
    }
  };

  const resolveSuggestion = async (s: MergeSuggestion, accept: boolean) => {
    await invoke('resolve_merge_suggestion', {
      personA: s.person_a,
      personB: s.person_b,
      accept,
    });
    await load();
    onStatus(accept ? 'Merged suggested person clusters.' : 'Dismissed suggestion.');
  };

  const dismissAllSuggestions = async () => {
    await invoke('dismiss_all_merge_suggestions');
    await load();
    onStatus('Ignored all pending merge suggestions.');
  };

  const saveName = async (personId: string) => {
    setEditingId(null);
    if (!nameInput.trim()) return;
    await invoke('rename_person', { personId, name: nameInput.trim() });
    await load();
  };

  const mergeSelected = async () => {
    if (selectedPeople.length < 2) return;
    const [targetId, ...sourceIds] = selectedPeople;
    await invoke('merge_people', { targetId, sourceIds });
    setSelectedPeople([]);
    await load();
    onStatus(`Merged ${sourceIds.length + 1} face clusters into one person.`);
  };

  return (
    <div className="intel-panel">
      <div className="intel-header">
        <div>
          <strong>People &amp; Face Clustering (Local Only)</strong>
          <p className="muted">
            Disabled by default. Faces are processed strictly on-device and never identified automatically.
          </p>
        </div>
        <div className="backup-actions">
          <button
            type="button"
            className={enabled ? 'secondary' : ''}
            onClick={() => void toggleConsent(!enabled)}
          >
            {enabled ? 'Disable Face Processing' : 'Enable Face Processing'}
          </button>
          {enabled && (
            <>
              <select
                className="detector-select"
                value={detectorModel}
                onChange={(e) => void changeDetectorModel(e.target.value as FaceDetectorModel)}
                title="Choose face detector model"
              >
                <option value="scrfd_buffalo_l">
                  SCRFD + ArcFace (buffalo_l){availability.scrfd_buffalo_l ? '' : ' — missing'}
                </option>
                <option value="ultra_light_rfb_320">
                  Ultra-Light RFB-320 (1MB){availability.ultra_light_rfb_320 ? '' : ' — missing'}
                </option>
                <option value="pyramidbox_onnx">
                  Baidu PyramidBox (ONNX){availability.pyramidbox_onnx ? '' : ' — export required'}
                </option>
                <option value="windows_native">Windows Native (built-in)</option>
              </select>
              <button type="button" disabled={isBusy} onClick={() => void runDetection(false)}>
                {isBusy ? 'Detecting…' : 'Detect Faces'}
              </button>
              <button
                type="button"
                className="secondary"
                disabled={isBusy}
                onClick={() => void runDetection(true)}
                title="Clear existing face clusters and re-scan all photos from scratch"
              >
                Rescan All
              </button>
              {isBusy && onCancel && (
                <button type="button" className="secondary" onClick={onCancel}>
                  Cancel
                </button>
              )}
            </>
          )}
          {selectedPeople.length >= 2 && (
            <button type="button" onClick={() => void mergeSelected()}>
              Merge Selected ({selectedPeople.length})
            </button>
          )}
        </div>
      </div>

      {progress && (
        <div className="face-progress-card">
          <div className="face-progress-head">
            <strong>
              {progress.stage_name} ({Math.round(progress.percent)}%)
            </strong>
            <span className="muted">
              Elapsed: {(progress.elapsed_ms / 1000).toFixed(1)}s
              {progress.eta_seconds !== null && progress.eta_seconds > 0
                ? ` · ETA: ~${progress.eta_seconds}s`
                : ''}
            </span>
          </div>
          <div className="progress-bar">
            <div
              className="progress-fill"
              style={{ width: `${Math.min(100, Math.max(2, progress.percent))}%` }}
            />
          </div>
          <div className="face-progress-msg">{progress.message}</div>
          {stageLogs.length > 0 && (
            <div className="face-stage-log">
              {stageLogs.map((entry, idx) => (
                <div key={idx} className="face-stage-entry">
                  ✓ {entry}
                </div>
              ))}
            </div>
          )}
        </div>
      )}

      {!enabled ? (
        <div className="empty">
          Face processing is turned off for privacy. Click "Enable Face Processing" to opt in.
        </div>
      ) : people.length === 0 ? (
        <div className="empty">No faces detected yet. Click "Detect Faces" to scan locally.</div>
      ) : (
        <>
          {suggestions.length > 0 && (
            <div className="merge-suggestions">
              <div className="merge-suggestions-head">
                <strong>Suggested Matches — Are these the same person?</strong>
                <div className="backup-actions" style={{ marginTop: 0 }}>
                  <span className="muted">{suggestions.length} pending</span>
                  <button
                    type="button"
                    className="mini"
                    onClick={() => void dismissAllSuggestions()}
                    title="Ignore all pending merge suggestions"
                  >
                    Dismiss All
                  </button>
                </div>
              </div>
              <div className="merge-suggestion-list">
                {suggestions.slice(0, 12).map((s) => (
                  <div key={`${s.person_a}_${s.person_b}`} className="merge-suggestion-card">
                    <div className="merge-pair">
                      <div className="merge-side">
                        {s.person_a_avatar ? (
                          <img
                            className="merge-avatar"
                            src={convertFileSrc(s.person_a_avatar)}
                            alt={s.person_a_name || 'Person A'}
                          />
                        ) : (
                          <div className="merge-avatar no-thumb">?</div>
                        )}
                        <small>{s.person_a_name || `Person (${s.person_a_count})`}</small>
                      </div>
                      <span className="merge-sim">{Math.round(s.similarity * 100)}%</span>
                      <div className="merge-side">
                        {s.person_b_avatar ? (
                          <img
                            className="merge-avatar"
                            src={convertFileSrc(s.person_b_avatar)}
                            alt={s.person_b_name || 'Person B'}
                          />
                        ) : (
                          <div className="merge-avatar no-thumb">?</div>
                        )}
                        <small>{s.person_b_name || `Person (${s.person_b_count})`}</small>
                      </div>
                    </div>
                    <div className="merge-actions">
                      <button type="button" onClick={() => void resolveSuggestion(s, true)}>
                        Same Person
                      </button>
                      <button
                        type="button"
                        className="secondary"
                        onClick={() => void resolveSuggestion(s, false)}
                      >
                        Different
                      </button>
                    </div>
                  </div>
                ))}
              </div>
            </div>
          )}
          {unassignedCount > 0 && (
            <div className="muted">
              {unassignedCount} low-quality, tiny, or ambiguous face(s) kept unassigned to avoid
              creating duplicate people.
            </div>
          )}
          <div className="dup-cards">
          {people.map((p) => {
            const isChecked = selectedPeople.includes(p.id);
            return (
              <div
                key={p.id}
                className={`person-card ${isChecked ? 'selected' : ''}`}
                onClick={() => onSelectPerson(p)}
              >
                <input
                  type="checkbox"
                  className="person-check"
                  checked={isChecked}
                  onClick={(e) => e.stopPropagation()}
                  onChange={(e) => {
                    setSelectedPeople((prev) =>
                      e.target.checked ? [...prev, p.id] : prev.filter((id) => id !== p.id),
                    );
                  }}
                  title="Select to merge"
                />
                {p.avatar_path ? (
                  <img
                    className="person-avatar"
                    src={convertFileSrc(p.avatar_path)}
                    alt={p.name || 'Face'}
                  />
                ) : (
                  <div className="person-avatar no-thumb">Face</div>
                )}
              {editingId === p.id ? (
                <input
                  className="album-rename-input"
                  value={nameInput}
                  onClick={(e) => e.stopPropagation()}
                  onChange={(e) => setNameInput(e.target.value)}
                  onBlur={() => void saveName(p.id)}
                  onKeyDown={(e) => {
                    if (e.key === 'Enter') void saveName(p.id);
                    else if (e.key === 'Escape') setEditingId(null);
                  }}
                  autoFocus
                />
              ) : (
                <strong
                  onClick={(e) => {
                    e.stopPropagation();
                    setEditingId(p.id);
                    setNameInput(p.name ?? '');
                  }}
                >
                  {p.name || 'Unnamed Person'} ✎
                </strong>
              )}
              <span className="muted">{p.face_count} photo(s)</span>
            </div>
            );
          })}
          </div>
        </>
      )}
    </div>
  );
}
