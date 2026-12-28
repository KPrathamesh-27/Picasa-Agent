import React, { useState } from 'react';
import { convertFileSrc } from '@tauri-apps/api/core';
import { open } from '@tauri-apps/plugin-dialog';
import { isTauriRuntime, tauriApi } from '../lib/tauri';
import type { SelectionDescriptorPayload } from '../lib/pagedWindow';
import type { CollageOptions } from '../types';
import { EmptyState } from './EmptyState';

export function CreativePanel({
  selection,
  hasSelection,
  selectionLabel,
  onNotice,
}: {
  selection: SelectionDescriptorPayload;
  hasSelection: boolean;
  selectionLabel: string;
  onNotice: (msg: string) => void;
}) {
  const [layout, setLayout] = useState<CollageOptions['layout']>('grid');
  const [paper, setPaper] = useState<CollageOptions['paper']>('letter');
  const [landscape, setLandscape] = useState(true);
  const [spacing, setSpacing] = useState(16);
  const [border, setBorder] = useState(6);
  const [shadow, setShadow] = useState(true);
  const [previewPath, setPreviewPath] = useState<string | null>(null);
  const [galleryTitle, setGalleryTitle] = useState('PhotoAgent Gallery');
  const [busy, setBusy] = useState(false);

  const buildOpts = (previewOnly: boolean): CollageOptions => ({
    layout,
    paper,
    landscape,
    spacing_px: spacing,
    border_px: border,
    background_rgb: [24, 26, 30],
    shadow,
    preview_only: previewOnly,
  });

  const previewCollage = async () => {
    if (!hasSelection) return onNotice('Select 1 to 16 photos first.');
    setBusy(true);
    try {
      const path = await tauriApi.renderCollage(selection, null, 'jpg', buildOpts(true));
      setPreviewPath(`${path}?t=${Date.now()}`);
    } catch (e) {
      onNotice(`Preview failed: ${String(e)}`);
    } finally {
      setBusy(false);
    }
  };

  const exportCollage = async (format: 'jpg' | 'png') => {
    if (!hasSelection) return onNotice('Select 1 to 16 photos first.');
    if (!isTauriRuntime()) return;
    const dest = await open({ directory: true, multiple: false, title: 'Select Collage Export Folder' });
    if (!dest || typeof dest !== 'string') return;
    setBusy(true);
    try {
      const out = await tauriApi.renderCollage(selection, dest, format, buildOpts(false));
      onNotice(`Exported collage to ${out}`);
    } catch (e) {
      onNotice(`Export failed: ${String(e)}`);
    } finally {
      setBusy(false);
    }
  };

  const exportHtml = async () => {
    if (!hasSelection) return onNotice('Select photos to export first.');
    if (!isTauriRuntime()) return;
    const dest = await open({ directory: true, multiple: false, title: 'Select HTML Gallery Folder' });
    if (!dest || typeof dest !== 'string') return;
    setBusy(true);
    try {
      const res = await tauriApi.exportHtmlGallery(selection, dest, galleryTitle, 1600);
      onNotice(`Exported ${res.exported_count} photos to ${res.index_html}`);
    } catch (e) {
      onNotice(`HTML export failed: ${String(e)}`);
    } finally {
      setBusy(false);
    }
  };

  const exportShare = async (openMailDraft: boolean) => {
    if (!hasSelection) return onNotice('Select photos to share first.');
    if (!isTauriRuntime()) return;
    const dest = await open({ directory: true, multiple: false, title: 'Select Share Export Folder' });
    if (!dest || typeof dest !== 'string') return;
    setBusy(true);
    try {
      const files = await tauriApi.exportForShare(selection, dest, 1600, true);
      onNotice(`Prepared ${files.length} resized photo(s) in ${dest}`);
      if (openMailDraft && files.length > 0) {
        const subject = encodeURIComponent('Shared Photos');
        const body = encodeURIComponent(`Sharing ${files.length} photo(s) prepared in:\n${dest}\n\nAttach files from the opened folder.`);
        window.open(`mailto:?subject=${subject}&body=${body}`, '_self');
      }
    } catch (e) {
      onNotice(`Share export failed: ${String(e)}`);
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="v25-creative-studio">
      <div className="v25-creative-controls">
        <section className="v25-panel-section">
          <div className="v25-section-title">Collage Builder</div>
          <div className="v25-section-sub tabular-nums">
            {hasSelection ? selectionLabel : 'No photos selected (select 1–16 in gallery)'}
          </div>

          <div className="v25-field-row">
            <label htmlFor="collage-layout">Layout</label>
            <select
              id="collage-layout"
              value={layout}
              onChange={(e) => setLayout(e.target.value as CollageOptions['layout'])}
            >
              <option value="grid">Grid</option>
              <option value="mosaic">Mosaic</option>
              <option value="pile">Picture Pile</option>
            </select>
          </div>

          <div className="v25-field-row">
            <label htmlFor="collage-paper">Paper</label>
            <select
              id="collage-paper"
              value={paper}
              onChange={(e) => setPaper(e.target.value as CollageOptions['paper'])}
            >
              <option value="letter">Letter (1800×1400)</option>
              <option value="a4">A4 (1860×1315)</option>
              <option value="square">Square (1600×1600)</option>
              <option value="wide16x9">16:9 (1920×1080)</option>
            </select>
          </div>

          <div className="v25-check-row">
            <label>
              <input type="checkbox" checked={landscape} onChange={(e) => setLandscape(e.target.checked)} />
              Landscape
            </label>
            <label>
              <input type="checkbox" checked={shadow} onChange={(e) => setShadow(e.target.checked)} />
              Drop shadow
            </label>
          </div>

          <div className="v25-slider-row">
            <span>Spacing</span>
            <span className="tabular-nums">{spacing}px</span>
          </div>
          <input type="range" min={0} max={40} value={spacing} onChange={(e) => setSpacing(Number(e.target.value))} />

          <div className="v25-slider-row">
            <span>Border</span>
            <span className="tabular-nums">{border}px</span>
          </div>
          <input type="range" min={0} max={24} value={border} onChange={(e) => setBorder(Number(e.target.value))} />

          <div className="v25-btn-row">
            <button type="button" className="mini" disabled={busy} onClick={() => void previewCollage()}>
              {busy ? 'Rendering…' : 'Render Preview'}
            </button>
            <button type="button" className="mini secondary" disabled={busy} onClick={() => void exportCollage('jpg')}>
              Export JPEG
            </button>
            <button type="button" className="mini secondary" disabled={busy} onClick={() => void exportCollage('png')}>
              Export PNG
            </button>
          </div>
        </section>

        <section className="v25-panel-section">
          <div className="v25-section-title">HTML Gallery</div>
          <div className="v25-section-sub">Offline self-contained webpage with resized copies.</div>
          <input
            type="text"
            className="search-input"
            style={{ width: '100%' }}
            value={galleryTitle}
            onChange={(e) => setGalleryTitle(e.target.value)}
            placeholder="Gallery title"
          />
          <div className="v25-btn-row">
            <button type="button" className="mini" disabled={busy} onClick={() => void exportHtml()}>
              Export HTML Gallery…
            </button>
            {busy && (
              <button
                type="button"
                className="mini danger"
                onClick={() => void tauriApi.cancelIntelligenceTask('creative_export')}
              >
                Cancel
              </button>
            )}
          </div>
        </section>

        <section className="v25-panel-section">
          <div className="v25-section-title">Share &amp; Email Draft</div>
          <div className="v25-section-sub">Exports 1600px JPEG copies and opens a draft (never auto-sends).</div>
          <div className="v25-btn-row">
            <button type="button" className="mini" disabled={busy} onClick={() => void exportShare(false)}>
              Export Resized…
            </button>
            <button type="button" className="mini secondary" disabled={busy} onClick={() => void exportShare(true)}>
              + Email Draft…
            </button>
          </div>
        </section>
      </div>

      <div className="v25-creative-canvas">
        {previewPath ? (
          <img
            src={convertFileSrc(previewPath.split('?')[0]) + '?' + previewPath.split('?')[1]}
            alt="Collage preview"
            className="v25-preview-img"
          />
        ) : (
          <EmptyState
            title="Live Collage Preview"
            description="Select 1 to 16 photos in the gallery, choose a layout, and click Render Preview."
            actionLabel={hasSelection ? 'Render Preview' : undefined}
            onAction={hasSelection ? () => void previewCollage() : undefined}
          />
        )}
      </div>
    </div>
  );
}
