import React, { useEffect, useState } from 'react';
import { convertFileSrc, invoke } from '@tauri-apps/api/core';
import { isTauriRuntime } from '../lib/tauri';
import { formatBytes, formatDate } from '../library';
import type { Album, Media, MediaDetail } from '../types';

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
  const [detail, setDetail] = useState<MediaDetail | null>(null);
  const [showInfo, setShowInfo] = useState(true);
  const [zoom, setZoom] = useState(1);
  const [pan, setPan] = useState({ x: 0, y: 0 });
  const [dragging, setDragging] = useState(false);
  const [dragStart, setDragStart] = useState({ x: 0, y: 0 });
  const [slideshow, setSlideshow] = useState(false);

  useEffect(() => {
    setZoom(1);
    setPan({ x: 0, y: 0 });
    if (!item || !isTauriRuntime()) return;
    let active = true;
    void invoke<MediaDetail>('get_media_details', { mediaId: item.id }).then((d) => {
      if (active) setDetail(d);
    });
    return () => {
      active = false;
    };
  }, [item?.id]);

  useEffect(() => {
    if (!slideshow || items.length <= 1) return;
    const timer = window.setInterval(() => {
      onNavigate((index + 1) % items.length);
    }, 3500);
    return () => window.clearInterval(timer);
  }, [slideshow, index, items.length, onNavigate]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') onClose();
      else if (e.key === 'ArrowLeft' && index > 0) onNavigate(index - 1);
      else if (e.key === 'ArrowRight' && index < items.length - 1) onNavigate(index + 1);
      else if (e.key === 'f' || e.key === 'F') {
        if (item) onToggleFavourite(item.id, !item.is_favourite);
      } else if (e.key === 'i' || e.key === 'I') {
        setShowInfo((s) => !s);
      } else if (e.key === ' ') {
        e.preventDefault();
        setSlideshow((s) => !s);
      } else if (e.key === '+' || e.key === '=') {
        setZoom((z) => Math.min(5, +(z + 0.25).toFixed(2)));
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

  if (!item) return null;
  const isVideo = item.mime_type.startsWith('video/');
  const fullSrc = convertFileSrc(item.path);
  const albumSet = new Set(detail?.album_ids ?? []);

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
          <button type="button" className="vbtn" onClick={() => setZoom((z) => Math.min(5, +(z + 0.25).toFixed(2)))}>
            +
          </button>
          <button
            type="button"
            className="vbtn"
            onClick={() => {
              setZoom(1);
              setPan({ x: 0, y: 0 });
            }}
          >
            Fit
          </button>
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
          className="viewer-stage"
          onWheel={(e) => {
            const delta = e.deltaY < 0 ? 0.2 : -0.2;
            setZoom((z) => {
              const next = Math.min(5, Math.max(1, +(z + delta).toFixed(2)));
              if (next === 1) setPan({ x: 0, y: 0 });
              return next;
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
            <video src={fullSrc} controls autoPlay className="viewer-media" />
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
            <h3>Details</h3>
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
              <dt>Size</dt>
              <dd>{formatBytes(item.size_bytes)}</dd>
              <dt>Dimensions</dt>
              <dd>{detail?.width && detail?.height ? `${detail.width} × ${detail.height}` : 'Unknown'}</dd>
              <dt>Type</dt>
              <dd>{item.mime_type}</dd>
              {(detail?.camera_make || detail?.camera_model) && (
                <>
                  <dt>Camera</dt>
                  <dd>{[detail.camera_make, detail.camera_model].filter(Boolean).join(' ')}</dd>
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
          </aside>
        )}
      </div>
    </div>
  );
}
