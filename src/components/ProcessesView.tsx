import { useEffect, useState } from 'react';
import { IntelligenceProgress, NavView } from '../types';

type Props = {
  tasks: IntelligenceProgress[];
  onCancel: (task: string) => void;
  onDismiss: (task: string) => void;
  onClearDone: () => void;
  onCancelAll: () => void;
  onNavigate: (view: NavView) => void;
};

export function formatDurationMs(ms: number): string {
  const totalSec = Math.max(0, Math.floor(ms / 1000));
  const hrs = Math.floor(totalSec / 3600);
  const mins = Math.floor((totalSec % 3600) / 60);
  const secs = totalSec % 60;
  if (hrs > 0) return `${hrs}h ${String(mins).padStart(2, '0')}m`;
  if (mins > 0) return `${mins}m ${String(secs).padStart(2, '0')}s`;
  return `${secs}s`;
}

export function computeEtaLabel(
  percent: number,
  elapsedMs: number,
  done: boolean,
  cancelled = false,
): string {
  if (cancelled) return 'Cancelled';
  if (done) return 'Completed';
  if (percent < 1.5 || elapsedMs < 1500) return 'Calculating ETA…';
  const remainingMs = (elapsedMs / percent) * Math.max(0, 100 - percent);
  return `ETA ~${formatDurationMs(remainingMs)}`;
}

function targetViewForTask(task: string): { view: NavView; label: string } | null {
  switch (task) {
    case 'faces':
      return { view: 'people', label: 'Open People' };
    case 'duplicates':
      return { view: 'duplicates', label: 'Open Duplicates' };
    case 'classify':
      return { view: 'screenshots', label: 'Open Categories' };
    case 'organiser':
      return { view: 'organiser', label: 'Open AI Organiser' };
    default:
      return null;
  }
}

export function ProcessesView({
  tasks,
  onCancel,
  onDismiss,
  onClearDone,
  onCancelAll,
  onNavigate,
}: Props) {
  const activeCount = tasks.filter((t) => !t.done).length;
  const doneCount = tasks.length - activeCount;

  // Tick every 1s while any task is active so elapsed & ETA stay live between backend emits.
  const [tickNow, setTickNow] = useState(() => Date.now());
  const [lastSeenAt, setLastSeenAt] = useState<Record<string, number>>({});

  useEffect(() => {
    const now = Date.now();
    setLastSeenAt((prev) => {
      const next = { ...prev };
      for (const t of tasks) {
        next[t.task] = now;
      }
      return next;
    });
  }, [tasks]);

  useEffect(() => {
    if (activeCount === 0) return;
    const id = window.setInterval(() => setTickNow(Date.now()), 1000);
    return () => window.clearInterval(id);
  }, [activeCount]);

  return (
    <div className="intel-panel processes-panel">
      <div className="intel-header">
        <div>
          <h2>Background Processes</h2>
          <p className="muted">
            {activeCount > 0
              ? `${activeCount} running · ${doneCount} completed`
              : tasks.length > 0
                ? `${doneCount} completed`
                : 'No background processes active.'}
          </p>
        </div>
        <div className="processes-actions">
          {activeCount > 0 && (
            <button type="button" className="mini danger" onClick={onCancelAll}>
              Cancel All ({activeCount})
            </button>
          )}
          {doneCount > 0 && (
            <button type="button" className="mini" onClick={onClearDone}>
              Clear Completed
            </button>
          )}
        </div>
      </div>

      {tasks.length === 0 ? (
        <div className="processes-empty">
          <p className="muted">
            All background scans, GPU classification, face detection, and duplicate jobs appear here with live ETA and throughput.
          </p>
          <div className="processes-quick-links">
            <button type="button" className="mini" onClick={() => onNavigate('people')}>
              Go to People
            </button>
            <button type="button" className="mini" onClick={() => onNavigate('duplicates')}>
              Go to Duplicates
            </button>
            <button type="button" className="mini" onClick={() => onNavigate('organiser')}>
              Go to AI Organiser
            </button>
          </div>
        </div>
      ) : (
        <div className="processes-list">
          {tasks.map((job) => {
            const extraMs = job.done ? 0 : Math.max(0, tickNow - (lastSeenAt[job.task] ?? tickNow));
            const liveElapsedMs = job.elapsed_ms + extraMs;
            const isCancelled = job.done && job.detail.startsWith('Cancelled');
            const pct = job.done ? (isCancelled ? 0 : 100) : Math.min(99.9, Math.max(0, job.percent));
            const navTarget = targetViewForTask(job.task);
            return (
              <div className={`process-card ${job.done ? 'is-done' : 'is-running'}`} key={job.task}>
                <div className="process-card-top">
                  <div className="process-title-wrap">
                    <span
                      className={`process-dot ${isCancelled ? 'cancelled' : job.done ? 'done' : 'running'}`}
                      aria-hidden="true"
                    />
                    <strong>{job.label}</strong>
                    <span className="process-pct tabular-nums">
                      {isCancelled ? 'Cancelled' : job.done ? '100%' : `${pct.toFixed(pct < 10 ? 1 : 0)}%`}
                    </span>
                  </div>
                  <div className="process-card-controls">
                    {navTarget && (
                      <button type="button" className="mini" onClick={() => onNavigate(navTarget.view)}>
                        {navTarget.label}
                      </button>
                    )}
                    {!job.done ? (
                      <button type="button" className="mini danger" onClick={() => onCancel(job.task)}>
                        Cancel
                      </button>
                    ) : (
                      <button
                        type="button"
                        className="mini"
                        aria-label={`Dismiss ${job.label}`}
                        onClick={() => onDismiss(job.task)}
                      >
                        Dismiss
                      </button>
                    )}
                  </div>
                </div>

                <div
                  className="progress-bar process-progress-bar"
                  role="progressbar"
                  aria-valuenow={Math.round(pct)}
                  aria-valuemin={0}
                  aria-valuemax={100}
                >
                  <div
                    className={`progress-fill ${!job.done ? 'is-active' : ''}`}
                    style={{ width: `${pct}%` }}
                  />
                </div>

                <div className="process-meta-row">
                  <span className="process-detail">{job.detail}</span>
                  <span className="process-timing tabular-nums">
                    Elapsed {formatDurationMs(liveElapsedMs)} ·{' '}
                    {computeEtaLabel(pct, liveElapsedMs, job.done, isCancelled)}
                  </span>
                </div>
              </div>
            );
          })}
        </div>
      )}
    </div>
  );
}
