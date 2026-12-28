import React, { useEffect, useMemo, useRef, useState } from 'react';
import { convertFileSrc, invoke } from '@tauri-apps/api/core';
import { open } from '@tauri-apps/plugin-dialog';
import { isTauriRuntime, tauriApi } from '../lib/tauri';
import { formatBytes, formatDate } from '../library';
import { LocationMap } from './LocationMap';
import type { Album, EditParams, EditRevisionRecord, Media, MediaDetail } from '../types';

const DEFAULT_EDIT_PARAMS: EditParams = {
  rotate_steps: 0,
  flip_h: false,
  flip_v: false,
  brightness: 0,
  contrast: 0,
  saturation: 0,
  temperature: 0,
  highlights: 0,
  shadows: 0,
  fill_light: 0,
  grayscale: false,
  auto_contrast: false,
  auto_color: false,
};

type ZoomMode = 'fit' | 'fill' | 'one_to_one';

type Props = {
  items: Media[];
  index: number;
  albums: Album[];
  onClose: () => void;
  onNavigate: (nextIndex: number) => void;
  onToggleFavourite: (id: string, nextValue: boolean) => void;
  onSetRating: (id: string, rating: number) => void;
  onToggleAlbumMembership: (albumId: string, mediaId: string, add: boolean) => void;
};

export function PhotoViewer({
  items,
  index,
  albums,
  onClose,
  onNavigate,
  onToggleFavourite,
  onSetRating,
  onToggleAlbumMembership,
}: Props) {
  const item = items[index];
  const stageRef = useRef<HTMLDivElement>(null);
  const [detail, setDetail] = useState<MediaDetail | null>(null);
  const [showInfo, setShowInfo] = useState(true);
  const [inspectorTab, setInspectorTab] = useState<'properties' | 'edit' | 'location'>('properties');
  const [editParams, setEditParams] = useState<EditParams>(DEFAULT_EDIT_PARAMS);
  const [editHistory, setEditHistory] = useState<EditParams[]>([DEFAULT_EDIT_PARAMS]);
  const [editHistIdx, setEditHistIdx] = useState(0);
  const [editPreviewPath, setEditPreviewPath] = useState<string | null>(null);
  const [editRevisions, setEditRevisions] = useState<EditRevisionRecord[]>([]);
  const [editStatus, setEditStatus] = useState('');
  const [editBusy, setEditBusy] = useState(false);
  const [zoomMode, setZoomMode] = useState<ZoomMode>('fit');
  const [zoom, setZoom] = useState(1);
  const [pan, setPan] = useState({ x: 0, y: 0 });
  const [dragging, setDragging] = useState(false);
  const [dragStart, setDragStart] = useState({ x: 0, y: 0 });
  const [slideshow, setSlideshow] = useState(false);
  const [videoError, setVideoError] = useState<string | null>(null);
  const [playbackRate, setPlaybackRate] = useState<number>(1);
  const videoRef = useRef<HTMLVideoElement | null>(null);

  useEffect(() => {
    setZoomMode('fit');
    setZoom(1);
    setPan({ x: 0, y: 0 });
    setVideoError(null);
    setPlaybackRate(1);
    if (!item) return;
    // Preload neighbouring media & prioritize missing thumbnails
    const neighbors = [items[index - 1], items[index + 1]].filter(Boolean);
    const missingIds: string[] = [];
    for (const n of neighbors) {
      if (!n.mime_type.startsWith('video/')) {
        const pre = new Image();
        pre.src = convertFileSrc(n.path);
      }
      if (!n.thumbnail_path) missingIds.push(n.id);
    }
    if (missingIds.length > 0) void tauriApi.prioritizeThumbnails(missingIds);
    if (!isTauriRuntime()) return;
    let active = true;
    void invoke<MediaDetail>('get_media_details', { mediaId: item.id }).then((d) => {
      if (active) setDetail(d);
    });
    setEditStatus('');
    void tauriApi
      .getMediaEdit(item.id)
      .then((ev) => {
        if (!active) return;
        const p = ev?.params ?? DEFAULT_EDIT_PARAMS;
        setEditParams(p);
        setEditHistory([p]);
        setEditHistIdx(0);
        setEditPreviewPath(ev?.preview_path ?? null);
      })
      .catch((e) => {
        if (active) setEditStatus(`Edit disabled: ${String(e)}`);
      });
    void tauriApi.listEditRevisions(item.id).then((revs) => {
      if (active) setEditRevisions(revs);
    });
    return () => {
      active = false;
      const vid = videoRef.current;
      if (vid) {
        vid.pause();
        vid.removeAttribute('src');
        vid.load();
      }
    };
  }, [item?.id]);

  useEffect(() => {
    if (!slideshow || items.length <= 1) return;
    const timer = window.setInterval(() => {
      onNavigate((index + 1) % items.length);
    }, 3500);
    return () => window.clearInterval(timer);
  }, [slideshow, index, items.length, onNavigate]);

  const applyOneToOne = () => {
    const stage = stageRef.current;
    const natW = detail?.width ?? item?.width;
    const natH = detail?.height ?? item?.height;
    setZoomMode('one_to_one');
    setPan({ x: 0, y: 0 });
    if (stage && natW && natH) {
      const fitScale = Math.min(stage.clientWidth / natW, stage.clientHeight / natH);
      setZoom(fitScale > 0 ? Math.min(8, Math.max(1, +(1 / fitScale).toFixed(2))) : 2);
    } else {
      setZoom(2);
    }
  };

  const applyFill = () => {
    const stage = stageRef.current;
    const natW = detail?.width ?? item?.width;
    const natH = detail?.height ?? item?.height;
    setZoomMode('fill');
    setPan({ x: 0, y: 0 });
    if (stage && natW && natH) {
      const fitScale = Math.min(stage.clientWidth / natW, stage.clientHeight / natH);
      const fillScale = Math.max(stage.clientWidth / natW, stage.clientHeight / natH);
      setZoom(fitScale > 0 ? Math.min(6, Math.max(1, +(fillScale / fitScale).toFixed(2))) : 1.5);
    } else {
      setZoom(1.5);
    }
  };

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') onClose();
      else if (e.key === 'ArrowLeft' && index > 0) onNavigate(index - 1);
      else if (e.key === 'ArrowRight' && index < items.length - 1) onNavigate(index + 1);
      else if (e.key === 'f' || e.key === 'F') {
        if (item) onToggleFavourite(item.id, !item.is_favourite);
      } else if (e.key === 'i' || e.key === 'I') {
        setShowInfo((s) => !s);
      } else if (e.key === '1') {
        applyOneToOne();
      } else if (e.key === '0') {
        setZoomMode('fit');
        setZoom(1);
        setPan({ x: 0, y: 0 });
      } else if (e.key === ' ') {
        e.preventDefault();
        setSlideshow((s) => !s);
      } else if (e.key === '+' || e.key === '=') {
        setZoom((z) => Math.min(8, +(z + 0.25).toFixed(2)));
      } else if (e.key === '-') {
        setZoom((z) => {
          const next = Math.max(1, +(z - 0.25).toFixed(2));
          if (next === 1) setPan({ x: 0, y: 0 });
          return next;
        });
      }
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [index, item, items.length, onClose, onNavigate, onToggleFavourite]);

  const filmstripSlice = useMemo(() => {
    const start = Math.max(0, index - 12);
    const end = Math.min(items.length, index + 13);
    return items.slice(start, end).map((m, offset) => ({ media: m, idx: start + offset }));
  }, [items, index]);

  if (!item) return null;
  const isVideo = item.mime_type.startsWith('video/');
  const fullSrc = !isVideo && editPreviewPath ? convertFileSrc(editPreviewPath) : convertFileSrc(item.path);
  const albumSet = new Set(detail?.album_ids ?? []);

  const pushEdit = (next: EditParams) => {
    setEditParams(next);
    setEditHistory((prev) => [...prev.slice(0, editHistIdx + 1), next]);
    setEditHistIdx((i) => i + 1);
  };

  const undoEdit = () => {
    if (editHistIdx <= 0) return;
    const nextIdx = editHistIdx - 1;
    setEditHistIdx(nextIdx);
    setEditParams(editHistory[nextIdx]);
  };

  const redoEdit = () => {
    if (editHistIdx >= editHistory.length - 1) return;
    const nextIdx = editHistIdx + 1;
    setEditHistIdx(nextIdx);
    setEditParams(editHistory[nextIdx]);
  };

  const saveEdit = async () => {
    setEditBusy(true);
    setEditStatus('');
    try {
      const res = await tauriApi.saveMediaEdit(item.id, editParams);
      setEditPreviewPath(res.preview_path);
      setEditRevisions(await tauriApi.listEditRevisions(item.id));
      setEditStatus('Saved non-destructive edit revision.');
    } catch (e) {
      setEditStatus(`Save failed: ${String(e)}`);
    } finally {
      setEditBusy(false);
    }
  };

  const resetEdit = async () => {
    setEditBusy(true);
    try {
      await tauriApi.resetMediaEdit(item.id);
      pushEdit(DEFAULT_EDIT_PARAMS);
      setEditPreviewPath(null);
      setEditStatus('Reset to original.');
    } catch (e) {
      setEditStatus(`Reset failed: ${String(e)}`);
    } finally {
      setEditBusy(false);
    }
  };

  const exportEdit = async () => {
    const dir = await open({ directory: true, title: 'Select Export Folder' });
    if (!dir || Array.isArray(dir)) return;
    setEditBusy(true);
    try {
      const outPath = await tauriApi.exportEditedCopy(item.id, dir, editParams);
      setEditStatus(`Exported copy: ${outPath}`);
    } catch (e) {
      setEditStatus(`Export failed: ${String(e)}`);
    } finally {
      setEditBusy(false);
    }
  };

  return (
    <div className="viewer-backdrop">
      <div className="viewer-topbar">
        <div className="viewer-title">
          <strong>{item.filename}</strong>
          <span>
            {index + 1} / {items.length.toLocaleString()}
          </span>
          {detail?.width && detail?.height && (
            <span>
              {detail.width} × {detail.height}
            </span>
          )}
        </div>
        <div className="viewer-controls">
          <button type="button" className="vbtn" onClick={() => setZoom((z) => Math.max(1, +(z - 0.25).toFixed(2)))}>
            −
          </button>
          <span className="zoom-label">{Math.round(zoom * 100)}%</span>
          <button type="button" className="vbtn" onClick={() => setZoom((z) => Math.min(8, +(z + 0.25).toFixed(2)))}>
            +
          </button>
          {!isVideo ? (
            <>
              <button
                type="button"
                className={`vbtn ${zoomMode === 'fit' ? 'active' : ''}`}
                onClick={() => {
                  setZoomMode('fit');
                  setZoom(1);
                  setPan({ x: 0, y: 0 });
                }}
              >
                Fit
              </button>
              <button
                type="button"
                className={`vbtn ${zoomMode === 'fill' ? 'active' : ''}`}
                onClick={applyFill}
              >
                Fill
              </button>
              <button
                type="button"
                className={`vbtn ${zoomMode === 'one_to_one' ? 'active' : ''}`}
                onClick={applyOneToOne}
                title="1:1 Pixel Zoom (1)"
              >
                1:1
              </button>
            </>
          ) : (
            <>
              <button
                type="button"
                className="vbtn"
                onClick={() => {
                  const rates = [0.5, 1, 1.5, 2];
                  const next = rates[(rates.indexOf(playbackRate) + 1) % rates.length];
                  setPlaybackRate(next);
                  if (videoRef.current) videoRef.current.playbackRate = next;
                }}
                title="Cycle playback speed"
              >
                {playbackRate}x
              </button>
              <button
                type="button"
                className="vbtn"
                onClick={() => void tauriApi.openWithDefaultApp(item.path)}
                title="Open in default system player"
              >
                External Player
              </button>
            </>
          )}
          <button
            type="button"
            className={`vbtn ${slideshow ? 'active' : ''}`}
            onClick={() => setSlideshow((s) => !s)}
          >
            {slideshow ? 'Pause' : 'Slideshow'}
          </button>
          <button
            type="button"
            className={`vbtn ${item.is_favourite ? 'fav' : ''}`}
            onClick={() => onToggleFavourite(item.id, !item.is_favourite)}
            title="Favourite (F)"
          >
            {item.is_favourite ? '★ Favourited' : '☆ Favourite'}
          </button>
          <button
            type="button"
            className={`vbtn ${showInfo ? 'active' : ''}`}
            onClick={() => setShowInfo((s) => !s)}
            title="Metadata (I)"
          >
            Info
          </button>
          <button type="button" className="vbtn" onClick={() => void invoke('open_in_explorer', { path: item.path })}>
            Folder
          </button>
          <button type="button" className="vbtn close" onClick={onClose}>
            ✕
          </button>
        </div>
      </div>

      <div className="viewer-body">
        <div
          ref={stageRef}
          className="viewer-stage"
          onWheel={(e) => {
            if (isVideo) return;
            const rect = e.currentTarget.getBoundingClientRect();
            const cx = e.clientX - rect.left - rect.width / 2;
            const cy = e.clientY - rect.top - rect.height / 2;
            const factor = e.deltaY < 0 ? 1.18 : 1 / 1.18;
            setZoom((prevZoom) => {
              const nextZoom = Math.min(8, Math.max(1, +(prevZoom * factor).toFixed(2)));
              if (nextZoom <= 1) {
                setPan({ x: 0, y: 0 });
                setZoomMode('fit');
                return 1;
              }
              const ratio = nextZoom / prevZoom;
              setPan((p) => ({
                x: cx - (cx - p.x) * ratio,
                y: cy - (cy - p.y) * ratio,
              }));
              return nextZoom;
            });
          }}
          onMouseDown={(e) => {
            if (zoom <= 1) return;
            setDragging(true);
            setDragStart({ x: e.clientX - pan.x, y: e.clientY - pan.y });
          }}
          onMouseMove={(e) => {
            if (!dragging) return;
            setPan({ x: e.clientX - dragStart.x, y: e.clientY - dragStart.y });
          }}
          onMouseUp={() => setDragging(false)}
          onMouseLeave={() => setDragging(false)}
        >
          {index > 0 && (
            <button type="button" className="nav-arrow prev" onClick={() => onNavigate(index - 1)}>
              ‹
            </button>
          )}
          {isVideo ? (
            videoError ? (
              <div className="empty-state" style={{ maxWidth: 420 }}>
                <p style={{ marginBottom: 8 }}>Playback is not supported in the built-in viewer for this video format.</p>
                <p className="muted" style={{ fontSize: 12, marginBottom: 12 }}>{videoError}</p>
                <div style={{ display: 'flex', gap: 8, justifyContent: 'center' }}>
                  <button type="button" className="mini" onClick={() => void tauriApi.openWithDefaultApp(item.path)}>
                    Open in Default Player
                  </button>
                  <button type="button" className="mini secondary" onClick={() => void invoke('open_in_explorer', { path: item.path })}>
                    Show in Folder
                  </button>
                </div>
              </div>
            ) : (
              <video
                ref={videoRef}
                key={item.id}
                src={fullSrc}
                controls
                autoPlay
                playsInline
                preload="metadata"
                className="viewer-media"
                onLoadedMetadata={() => {
                  if (videoRef.current) videoRef.current.playbackRate = playbackRate;
                }}
                onError={() => {
                  setVideoError(detail?.video_codec ? `Codec: ${detail.video_codec}` : item.mime_type);
                }}
              />
            )
          ) : (
            <img
              src={fullSrc}
              alt={item.filename}
              className="viewer-media"
              draggable={false}
              style={{
                transform: `translate(${pan.x}px, ${pan.y}px) scale(${zoom})`,
                cursor: zoom > 1 ? (dragging ? 'grabbing' : 'grab') : 'default',
              }}
            />
          )}
          {index < items.length - 1 && (
            <button type="button" className="nav-arrow next" onClick={() => onNavigate(index + 1)}>
              ›
            </button>
          )}
        </div>

        {showInfo && (
          <aside className="viewer-info">
            <div className="organiser-tabs" style={{ marginBottom: 8 }}>
              <button
                type="button"
                className={`pill${inspectorTab === 'properties' ? ' active' : ''}`}
                onClick={() => setInspectorTab('properties')}
              >
                Properties
              </button>
              {!isVideo && (
                <button
                  type="button"
                  className={`pill${inspectorTab === 'edit' ? ' active' : ''}`}
                  onClick={() => setInspectorTab('edit')}
                >
                  Edit
                </button>
              )}
              <button
                type="button"
                className={`pill${inspectorTab === 'location' ? ' active' : ''}`}
                onClick={() => setInspectorTab('location')}
              >
                Location
              </button>
            </div>

            {inspectorTab === 'edit' && !isVideo ? (
              <div className="edit-studio" style={{ display: 'flex', flexDirection: 'column', gap: 8 }}>
                <div className="backup-actions" style={{ marginTop: 0, flexWrap: 'wrap' }}>
                  <button type="button" className="mini" onClick={() => pushEdit({ ...editParams, rotate_steps: (editParams.rotate_steps + 3) % 4 })}>↺ 90°</button>
                  <button type="button" className="mini" onClick={() => pushEdit({ ...editParams, rotate_steps: (editParams.rotate_steps + 1) % 4 })}>↻ 90°</button>
                  <button type="button" className="mini" onClick={() => pushEdit({ ...editParams, flip_h: !editParams.flip_h })}>Flip H</button>
                  <button type="button" className="mini" onClick={() => pushEdit({ ...editParams, flip_v: !editParams.flip_v })}>Flip V</button>
                </div>
                <div className="backup-actions" style={{ marginTop: 0, flexWrap: 'wrap' }}>
                  <button type="button" className="mini" onClick={() => pushEdit({ ...editParams, auto_contrast: true, auto_color: true, fill_light: 0.12 })}>Auto Enhance</button>
                  <button type="button" className="mini secondary" onClick={() => pushEdit({ ...editParams, auto_contrast: !editParams.auto_contrast })}>Auto Contrast</button>
                  <button type="button" className="mini secondary" onClick={() => pushEdit({ ...editParams, auto_color: !editParams.auto_color })}>Auto Color</button>
                  <button type="button" className="mini secondary" onClick={() => pushEdit({ ...editParams, grayscale: !editParams.grayscale })}>B&amp;W</button>
                </div>
                {(
                  [
                    ['Brightness', 'brightness', -1, 1],
                    ['Contrast', 'contrast', -0.9, 1],
                    ['Saturation', 'saturation', -1, 1],
                    ['Warmth', 'temperature', -1, 1],
                    ['Highlights', 'highlights', -1, 1],
                    ['Shadows', 'shadows', -1, 1],
                    ['Fill Light', 'fill_light', 0, 1],
                  ] as const
                ).map(([label, key, min, max]) => (
                  <label key={key} style={{ display: 'flex', flexDirection: 'column', fontSize: 11.5 }}>
                    <span style={{ display: 'flex', justifyContent: 'space-between' }}>
                      <span>{label}</span>
                      <span className="muted">{editParams[key].toFixed(2)}</span>
                    </span>
                    <input
                      type="range"
                      min={min}
                      max={max}
                      step={0.05}
                      value={editParams[key]}
                      onChange={(e) => pushEdit({ ...editParams, [key]: Number(e.target.value) })}
                    />
                  </label>
                ))}
                <div className="backup-actions" style={{ marginTop: 4, flexWrap: 'wrap' }}>
                  <button type="button" className="mini secondary" disabled={editHistIdx <= 0} onClick={undoEdit}>Undo</button>
                  <button type="button" className="mini secondary" disabled={editHistIdx >= editHistory.length - 1} onClick={redoEdit}>Redo</button>
                  <button type="button" className="mini secondary" disabled={editBusy} onClick={() => void resetEdit()}>Reset</button>
                </div>
                <div className="backup-actions" style={{ marginTop: 4 }}>
                  <button type="button" className="mini" disabled={editBusy} onClick={() => void saveEdit()}>Save &amp; Preview</button>
                  <button type="button" className="mini secondary" disabled={editBusy} onClick={() => void exportEdit()}>Export Copy…</button>
                </div>
                {editRevisions.length > 0 && (
                  <div style={{ marginTop: 6 }}>
                    <span className="muted" style={{ fontSize: 11 }}>Saved Revisions ({editRevisions.length})</span>
                    {editRevisions.slice(0, 5).map((r) => (
                      <div key={r.revision_id} style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', fontSize: 11, marginTop: 3 }}>
                        <span className="muted">{formatDate(r.created_at)}</span>
                        <button
                          type="button"
                          className="mini secondary"
                          disabled={editBusy}
                          onClick={() => {
                            void tauriApi.restoreEditRevision(item.id, r.revision_id).then((res) => {
                              if (res) {
                                pushEdit(res.params);
                                setEditPreviewPath(res.preview_path);
                                setEditStatus('Restored saved revision.');
                              }
                            });
                          }}
                        >
                          Restore
                        </button>
                      </div>
                    ))}
                  </div>
                )}
                {editStatus && <p className="muted" style={{ fontSize: 11.5 }}>{editStatus}</p>}
              </div>
            ) : inspectorTab === 'location' ? (
              detail?.gps_lat != null && detail?.gps_lon != null ? (
                <LocationMap lat={detail.gps_lat} lon={detail.gps_lon} />
              ) : (
                <p className="muted" style={{ fontSize: 12.5 }}>
                  No GPS coordinates recorded for this file.
                </p>
              )
            ) : (
              <>
                <div className="rating-row">
                  {[1, 2, 3, 4, 5].map((star) => (
                    <button
                      key={star}
                      type="button"
                      className={`star-btn ${item.rating >= star ? 'on' : ''}`}
                      onClick={() => onSetRating(item.id, item.rating === star ? 0 : star)}
                    >
                      ★
                    </button>
                  ))}
                </div>
                <dl className="meta-list">
                  <dt>Captured</dt>
                  <dd>{formatDate(detail?.capture_at ?? Number(item.modified_at))}</dd>
                  {detail?.created_at && (
                    <>
                      <dt>Created</dt>
                      <dd>{formatDate(detail.created_at)}</dd>
                    </>
                  )}
                  <dt>Size</dt>
                  <dd>{formatBytes(item.size_bytes)}</dd>
                  <dt>Dimensions</dt>
                  <dd>{detail?.width && detail?.height ? `${detail.width} × ${detail.height}` : 'Unknown'}</dd>
                  <dt>Format</dt>
                  <dd>{item.mime_type}</dd>
                  {detail?.duration_ms != null && (
                    <>
                      <dt>Duration</dt>
                      <dd>{`${Math.floor(detail.duration_ms / 60000)}:${String(Math.floor((detail.duration_ms % 60000) / 1000)).padStart(2, '0')}`}</dd>
                    </>
                  )}
                  {detail?.video_codec && (
                    <>
                      <dt>Video Codec</dt>
                      <dd>{detail.video_codec}{detail.fps ? ` · ${detail.fps} fps` : ''}</dd>
                    </>
                  )}
                  {detail?.audio_codec && (
                    <>
                      <dt>Audio Codec</dt>
                      <dd>{detail.audio_codec}</dd>
                    </>
                  )}
                  {(detail?.camera_make || detail?.camera_model) && (
                    <>
                      <dt>Camera</dt>
                      <dd>{[detail.camera_make, detail.camera_model].filter(Boolean).join(' ')}</dd>
                    </>
                  )}
                  {detail?.lens_model && (
                    <>
                      <dt>Lens</dt>
                      <dd>{detail.lens_model}</dd>
                    </>
                  )}
                  {(detail?.focal_length_mm || detail?.aperture_f || detail?.shutter_speed || detail?.iso) && (
                    <>
                      <dt>Exposure</dt>
                      <dd>
                        {[
                          detail.focal_length_mm ? `${detail.focal_length_mm}mm` : null,
                          detail.aperture_f ? `f/${detail.aperture_f}` : null,
                          detail.shutter_speed,
                          detail.iso ? `ISO ${detail.iso}` : null,
                        ]
                          .filter(Boolean)
                          .join(' · ')}
                      </dd>
                    </>
                  )}
                  {detail?.gps_lat != null && detail?.gps_lon != null && (
                    <>
                      <dt>GPS</dt>
                      <dd>
                        {detail.gps_lat.toFixed(5)}, {detail.gps_lon.toFixed(5)}
                      </dd>
                    </>
                  )}
                  {detail?.people && detail.people.length > 0 && (
                    <>
                      <dt>People</dt>
                      <dd style={{ display: 'flex', flexWrap: 'wrap', gap: 4 }}>
                        {detail.people.map((p) => (
                          <span key={p} className="count-pill" style={{ fontSize: 11, padding: '2px 8px' }}>
                            {p}
                          </span>
                        ))}
                      </dd>
                    </>
                  )}
                  {detail?.tags && detail.tags.length > 0 && (
                    <>
                      <dt>AI Tags</dt>
                      <dd style={{ display: 'flex', flexWrap: 'wrap', gap: 4 }}>
                        {detail.tags.map((t) => (
                          <span key={t} className="count-pill" style={{ fontSize: 11, padding: '2px 8px' }}>
                            {t}
                          </span>
                        ))}
                      </dd>
                    </>
                  )}
                  <dt>Location</dt>
                  <dd className="meta-path" title={item.path}>
                    {item.path}
                  </dd>
                </dl>

                {albums.length > 0 && (
                  <div className="viewer-albums">
                    <h4>Virtual Albums</h4>
                    {albums.map((album) => {
                      const inAlbum = albumSet.has(album.id);
                      return (
                        <label key={album.id} className="album-check">
                          <input
                            type="checkbox"
                            checked={inAlbum}
                            onChange={(e) => {
                              onToggleAlbumMembership(album.id, item.id, e.target.checked);
                              setDetail((prev) =>
                                prev
                                  ? {
                                      ...prev,
                                      album_ids: e.target.checked
                                        ? [...prev.album_ids, album.id]
                                        : prev.album_ids.filter((id) => id !== album.id),
                                    }
                                  : prev,
                              );
                            }}
                          />
                          <span>{album.name}</span>
                        </label>
                      );
                    })}
                  </div>
                )}
              </>
            )}
          </aside>
        )}
      </div>

      {filmstripSlice.length > 1 && (
        <div className="viewer-filmstrip" role="region" aria-label="Filmstrip">
          {filmstripSlice.map(({ media: m, idx }) => (
            <button
              key={m.id}
              type="button"
              className={`filmstrip-item${idx === index ? ' active' : ''}`}
              onClick={() => onNavigate(idx)}
              title={m.filename}
            >
              {m.thumbnail_path ? (
                <img src={convertFileSrc(m.thumbnail_path)} alt={m.filename} />
              ) : (
                <span>{m.filename.slice(0, 6)}</span>
              )}
            </button>
          ))}
        </div>
      )}
    </div>
  );
}
