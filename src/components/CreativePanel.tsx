import React, { useState } from 'react';
import { convertFileSrc } from '@tauri-apps/api/core';
import { open } from '@tauri-apps/plugin-dialog';
import { isTauriRuntime, tauriApi } from '../lib/tauri';
import type { SelectionDescriptorPayload } from '../lib/pagedWindow';
import type { CollageOptions } from '../types';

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
    <section
      className="panel-card"
      style={{ padding: 16, display: 'flex', flexDirection: 'column', gap: 16, overflowY: 'auto', flex: 1, minHeight: 0 }}
    >
      <div>
        <h3 style={{ margin: '0 0 6px' }}>Collage Maker ({selectionLabel || '0 selected'})</h3>
        <div className="toolbar" style={{ flexWrap: 'wrap', gap: 8 }}>
          <select value={layout} onChange={(e) => setLayout(e.target.value as CollageOptions['layout'])}>
            <option value="grid">Grid</option>
            <option value="mosaic">Mosaic</option>
            <option value="pile">Picture Pile</option>
          </select>
          <select value={paper} onChange={(e) => setPaper(e.target.value as CollageOptions['paper'])}>
            <option value="letter">Letter</option>
            <option value="a4">A4</option>
            <option value="square">Square</option>
            <option value="wide16x9">16:9 Widescreen</option>
          </select>
          <label style={{ display: 'flex', alignItems: 'center', gap: 4 }}>
            <input type="checkbox" checked={landscape} onChange={(e) => setLandscape(e.target.checked)} />
            Landscape
          </label>
          <label style={{ display: 'flex', alignItems: 'center', gap: 4 }}>
            <input type="checkbox" checked={shadow} onChange={(e) => setShadow(e.target.checked)} />
            Shadow
          </label>
          <label>
            Spacing {spacing}px
            <input type="range" min={0} max={40} value={spacing} onChange={(e) => setSpacing(Number(e.target.value))} />
          </label>
          <label>
            Border {border}px
            <input type="range" min={0} max={24} value={border} onChange={(e) => setBorder(Number(e.target.value))} />
          </label>
        </div>
        <div style={{ display: 'flex', gap: 8, marginTop: 10 }}>
          <button type="button" className="mini" disabled={busy} onClick={() => void previewCollage()}>
            Render Preview
          </button>
          <button type="button" className="mini" disabled={busy} onClick={() => void exportCollage('jpg')}>
            Export JPEG
          </button>
          <button type="button" className="mini secondary" disabled={busy} onClick={() => void exportCollage('png')}>
            Export PNG
          </button>
        </div>
        {previewPath && (
          <div style={{ marginTop: 12 }}>
            <img
              src={convertFileSrc(previewPath.split('?')[0]) + '?' + previewPath.split('?')[1]}
              alt="Collage preview"
              style={{ maxWidth: '100%', maxHeight: 420, borderRadius: 8, border: '1px solid var(--border)' }}
            />
          </div>
        )}
      </div>

      <hr style={{ border: 'none', borderTop: '1px solid var(--border)' }} />

      <div>
        <h3 style={{ margin: '0 0 6px' }}>Standalone HTML Gallery Exporter</h3>
        <div style={{ display: 'flex', gap: 8, alignItems: 'center', flexWrap: 'wrap' }}>
          <input
            type="text"
            className="search-input"
            value={galleryTitle}
            onChange={(e) => setGalleryTitle(e.target.value)}
            placeholder="Gallery title"
          />
          <button type="button" className="mini" disabled={busy} onClick={() => void exportHtml()}>
            Export HTML Gallery…
          </button>
          {busy && (
            <button
              type="button"
              className="mini danger"
              onClick={() => void tauriApi.cancelIntelligenceTask('creative_export')}
            >
              Cancel Export
            </button>
          )}
        </div>
      </div>

      <hr style={{ border: 'none', borderTop: '1px solid var(--border)' }} />

      <div>
        <h3 style={{ margin: '0 0 6px' }}>OS Share &amp; Email Draft</h3>
        <p className="muted" style={{ margin: '0 0 8px', fontSize: 12 }}>
          Resizes selected photos to 1600px JPEG copies in a folder and optionally opens a mail draft (never auto-sends).
        </p>
        <div style={{ display: 'flex', gap: 8, flexWrap: 'wrap' }}>
          <button type="button" className="mini" disabled={busy} onClick={() => void exportShare(false)}>
            Export Resized for Share…
          </button>
          <button type="button" className="mini secondary" disabled={busy} onClick={() => void exportShare(true)}>
            Export + Email Draft…
          </button>
        </div>
      </div>
    </section>
  );
}
