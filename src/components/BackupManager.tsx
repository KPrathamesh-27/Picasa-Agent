import React, { useEffect, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { isTauriRuntime } from '../lib/tauri';
import { open } from '@tauri-apps/plugin-dialog';
import { formatBytes, formatDate } from '../library';
import type {
  Album,
  BackupPlanSummary,
  BackupProfile,
  BackupProgress,
  BackupRun,
  BackupRunResult,
  ExportLayout,
  VerifyMode,
} from '../types';

export function BackupManager({
  albums,
  onStatus,
}: {
  albums: Album[];
  onStatus: (msg: string) => void;
}) {
  const [selectedAlbumIds, setSelectedAlbumIds] = useState<string[]>([]);
  const [destPath, setDestPath] = useState('');
  const [layout, setLayout] = useState<ExportLayout>('by_album');
  const [verifyMode, setVerifyMode] = useState<VerifyMode>('size');
  const [profileName, setProfileName] = useState('');
  const [profiles, setProfiles] = useState<BackupProfile[]>([]);
  const [runs, setRuns] = useState<BackupRun[]>([]);

  const [plan, setPlan] = useState<BackupPlanSummary | null>(null);
  const [running, setRunning] = useState(false);
  const [paused, setPaused] = useState(false);
  const [progress, setProgress] = useState<BackupProgress | null>(null);

  const loadHistory = async () => {
    if (!isTauriRuntime()) return;
    const [p, r] = await Promise.all([
      invoke<BackupProfile[]>('list_backup_profiles'),
      invoke<BackupRun[]>('list_backup_runs'),
    ]);
    setProfiles(p);
    setRuns(r);
  };

  useEffect(() => {
    void loadHistory();
  }, []);

  useEffect(() => {
    if (!isTauriRuntime()) return;
    const unlisten = listen<BackupProgress>('backup-progress', (event) => {
      setProgress(event.payload);
      setPaused(event.payload.paused);
    });
    return () => {
      void unlisten.then((u) => u());
    };
  }, []);

  const chooseDest = async () => {
    const dir = await open({ directory: true, multiple: false, title: 'Choose backup destination' });
    if (typeof dir === 'string') {
      setDestPath(dir);
      setPlan(null);
    }
  };

  const runDryPlan = async () => {
    if (!destPath.trim()) {
      onStatus('Select a backup destination folder first.');
      return;
    }
    try {
      const summary = await invoke<BackupPlanSummary>('plan_backup', {
        albumIds: selectedAlbumIds,
        destPath,
        layout,
      });
      setPlan(summary);
      onStatus(
        `Dry run: ${summary.to_copy.toLocaleString()} to copy (${formatBytes(summary.bytes_to_copy)}), ${summary.skipped_unchanged.toLocaleString()} unchanged.`,
      );
    } catch (e) {
      onStatus(`Plan failed: ${String(e)}`);
    }
  };

  const runBackup = async () => {
    if (!destPath.trim()) {
      onStatus('Select a backup destination folder first.');
      return;
    }
    setRunning(true);
    setPaused(false);
    setProgress(null);
    try {
      const res = await invoke<BackupRunResult>('start_backup', {
        albumIds: selectedAlbumIds,
        destPath,
        layout,
        verifyMode,
        profileName: profileName.trim() || null,
      });
      onStatus(
        res.cancelled
          ? `Backup cancelled (${res.copied} copied, ${res.skipped} skipped).`
          : `Backup complete: ${res.copied.toLocaleString()} copied (${formatBytes(res.bytes_copied)}) at ${res.mb_per_sec.toFixed(1)} MB/s, ${res.skipped.toLocaleString()} skipped, ${res.failed} failed.`,
      );
      setPlan(null);
      await loadHistory();
    } catch (e) {
      onStatus(`Backup failed: ${String(e)}`);
    } finally {
      setRunning(false);
      setPaused(false);
    }
  };

  const handleSaveProfile = async () => {
    const name = profileName.trim();
    if (!name || !destPath.trim()) {
      onStatus('Enter a profile name and destination path.');
      return;
    }
    await invoke('save_backup_profile', {
      name,
      albumIds: selectedAlbumIds,
      destPath,
      layout,
      verifyMode,
    });
    setProfileName('');
    await loadHistory();
    onStatus(`Saved backup profile "${name}".`);
  };

  const applyProfile = (p: BackupProfile) => {
    setSelectedAlbumIds(p.album_ids);
    setDestPath(p.dest_path);
    setLayout(p.layout as ExportLayout);
    setVerifyMode(p.verify_mode as VerifyMode);
    setPlan(null);
  };

  return (
    <div className="backup-panel">
      <div className="backup-grid">
        <section className="backup-card">
          <h3>1. Source Selection</h3>
          <p className="muted">Leave unchecked to back up the Complete Library, or select specific Virtual Albums.</p>
          <div className="album-picker">
            {albums.length === 0 ? (
              <span className="muted">No virtual albums created yet (Complete Library will be used).</span>
            ) : (
              albums.map((a) => {
                const checked = selectedAlbumIds.includes(a.id);
                return (
                  <label key={a.id} className="album-check">
                    <input
                      type="checkbox"
                      checked={checked}
                      onChange={(e) => {
                        setPlan(null);
                        setSelectedAlbumIds((prev) =>
                          e.target.checked ? [...prev, a.id] : prev.filter((id) => id !== a.id),
                        );
                      }}
                    />
                    <span>
                      {a.name} ({a.item_count})
                    </span>
                  </label>
                );
              })
            )}
          </div>
        </section>

        <section className="backup-card">
          <h3>2. Destination &amp; Layout</h3>
          <div className="dest-row">
            <input
              type="text"
              value={destPath}
              onChange={(e) => {
                setDestPath(e.target.value);
                setPlan(null);
              }}
              placeholder="F:\Backups\PhotoAgent"
            />
            <button type="button" className="secondary" onClick={() => void chooseDest()}>
              Browse…
            </button>
          </div>

          <div className="field-row">
            <label>
              Export Layout
              <select value={layout} onChange={(e) => { setLayout(e.target.value as ExportLayout); setPlan(null); }}>
                <option value="by_album">Organise by Album / Year</option>
                <option value="by_year">Organise by Capture Year</option>
                <option value="preserve_hierarchy">Preserve Original Folder Hierarchy</option>
                <option value="by_category">Organise by Category</option>
              </select>
            </label>
            <label>
              Integrity Verification
              <select value={verifyMode} onChange={(e) => setVerifyMode(e.target.value as VerifyMode)}>
                <option value="size">Fast Size Check</option>
                <option value="sha256">Full SHA-256 Verification</option>
              </select>
            </label>
          </div>

          <div className="backup-actions">
            <button type="button" className="secondary" disabled={running} onClick={() => void runDryPlan()}>
              Dry-Run Preview
            </button>
            <button type="button" disabled={running} onClick={() => void runBackup()}>
              {running ? 'Backing up…' : 'Start Backup'}
            </button>
            {running && (
              <>
                <button
                  type="button"
                  className="secondary"
                  onClick={() => void invoke(paused ? 'resume_backup' : 'pause_backup')}
                >
                  {paused ? 'Resume' : 'Pause'}
                </button>
                <button
                  type="button"
                  className="mini danger"
                  onClick={() => void invoke('cancel_backup')}
                >
                  Cancel
                </button>
              </>
            )}
          </div>
        </section>
      </div>

      {plan && (
        <section className="backup-card">
          <h3>Dry-Run Plan</h3>
          <div className="plan-stats">
            <span>Total matched: <strong>{plan.total_items.toLocaleString()}</strong></span>
            <span>To copy: <strong>{plan.to_copy.toLocaleString()}</strong> ({formatBytes(plan.bytes_to_copy)})</span>
            <span>Skipped unchanged: <strong>{plan.skipped_unchanged.toLocaleString()}</strong></span>
            <span>Missing source: <strong>{plan.missing_source.toLocaleString()}</strong></span>
          </div>
        </section>
      )}

      {running && progress && (
        <section className="backup-card">
          <h3>Backup Progress</h3>
          <div className="progress-bar">
            <div
              className="progress-fill"
              style={{
                width: `${progress.total_files ? Math.round((progress.completed_files / progress.total_files) * 100) : 0}%`,
              }}
            />
          </div>
          <div className="plan-stats">
            <span>{progress.completed_files} / {progress.total_files} files</span>
            <span>{formatBytes(progress.copied_bytes)} / {formatBytes(progress.total_bytes)}</span>
            <span>{progress.mb_per_sec.toFixed(1)} MB/s</span>
            <span>ETA: {progress.eta_seconds}s</span>
            <span>Current: {progress.current_file}</span>
          </div>
        </section>
      )}

      <div className="backup-grid">
        <section className="backup-card">
          <h3>Saved Profiles</h3>
          <div className="dest-row">
            <input
              type="text"
              value={profileName}
              onChange={(e) => setProfileName(e.target.value)}
              placeholder="Profile name (e.g. Family Archive)"
            />
            <button type="button" className="secondary" onClick={() => void handleSaveProfile()}>
              Save Profile
            </button>
          </div>
          <div className="profile-list">
            {profiles.map((p) => (
              <div key={p.id} className="profile-row">
                <button type="button" className="album-name" onClick={() => applyProfile(p)}>
                  <span>{p.name}</span>
                  <em>{p.dest_path}</em>
                </button>
                <button
                  type="button"
                  className="mini danger"
                  onClick={() => void invoke('delete_backup_profile', { profileId: p.id }).then(loadHistory)}
                >
                  ×
                </button>
              </div>
            ))}
          </div>
        </section>

        <section className="backup-card">
          <h3>Recent Backup Runs</h3>
          <div className="profile-list">
            {runs.map((r) => (
              <div key={r.id} className="run-row">
                <div>
                  <strong>{r.profile_name || r.layout}</strong> → <span className="muted">{r.dest_path}</span>
                </div>
                <small className="muted">
                  {formatDate(r.started_at)} · {r.status} · {r.copied} copied, {r.skipped} skipped, {r.failed} failed ({formatBytes(r.bytes_copied)})
                </small>
              </div>
            ))}
          </div>
        </section>
      </div>
    </div>
  );
}
