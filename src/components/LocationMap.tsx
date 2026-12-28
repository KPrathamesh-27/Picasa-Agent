import React, { useEffect, useMemo, useState } from 'react';
import { convertFileSrc } from '@tauri-apps/api/core';
import { isTauriRuntime, tauriApi } from '../lib/tauri';
import type { GeotaggedPoint } from '../types';

function latLonToTile(lat: number, lon: number, z: number) {
  const n = 2 ** z;
  const xFloat = ((lon + 180) / 360) * n;
  const latRad = (lat * Math.PI) / 180;
  const yFloat =
    ((1 - Math.log(Math.tan(latRad) + 1 / Math.cos(latRad)) / Math.PI) / 2) * n;
  return { x: Math.floor(xFloat), y: Math.floor(yFloat), fx: xFloat % 1, fy: yFloat % 1 };
}

export function LocationMap({ lat, lon }: { lat: number; lon: number }) {
  const [zoom, setZoom] = useState(13);
  const [tiles, setTiles] = useState<Record<string, string>>({});
  const [nearby, setNearby] = useState<GeotaggedPoint[]>([]);

  const center = useMemo(() => latLonToTile(lat, lon, zoom), [lat, lon, zoom]);

  useEffect(() => {
    if (!isTauriRuntime()) return;
    void tauriApi.listGeotaggedMedia(300).then(setNearby).catch(() => setNearby([]));
  }, []);

  useEffect(() => {
    if (!isTauriRuntime()) return;
    let active = true;
    const maxTile = 2 ** zoom;
    for (let dy = -1; dy <= 1; dy += 1) {
      for (let dx = -1; dx <= 1; dx += 1) {
        const tx = ((center.x + dx) % maxTile + maxTile) % maxTile;
        const ty = center.y + dy;
        if (ty < 0 || ty >= maxTile) continue;
        const key = `${zoom}/${tx}/${ty}`;
        void tauriApi
          .getOsmTile(zoom, tx, ty)
          .then((path) => {
            if (active) setTiles((prev) => ({ ...prev, [key]: convertFileSrc(path) }));
          })
          .catch(() => {});
      }
    }
    return () => {
      active = false;
    };
  }, [zoom, center.x, center.y]);

  const nearbyCount = useMemo(
    () =>
      nearby.filter(
        (p) => Math.abs(p.gps_lat - lat) < 0.05 && Math.abs(p.gps_lon - lon) < 0.05,
      ).length,
    [nearby, lat, lon],
  );

  return (
    <div className="location-map">
      <div className="location-map-head">
        <span className="muted" style={{ fontSize: 12 }}>
          {lat.toFixed(5)}, {lon.toFixed(5)} · {nearbyCount} nearby
        </span>
        <div className="backup-actions" style={{ marginTop: 0 }}>
          <button type="button" className="mini" onClick={() => setZoom((z) => Math.max(3, z - 1))}>
            −
          </button>
          <span className="muted" style={{ fontSize: 11 }}>z{zoom}</span>
          <button type="button" className="mini" onClick={() => setZoom((z) => Math.min(17, z + 1))}>
            +
          </button>
        </div>
      </div>
      <div className="osm-grid" aria-label="Cached OpenStreetMap view">
        {[-1, 0, 1].map((dy) =>
          [-1, 0, 1].map((dx) => {
            const maxTile = 2 ** zoom;
            const tx = ((center.x + dx) % maxTile + maxTile) % maxTile;
            const ty = center.y + dy;
            const key = `${zoom}/${tx}/${ty}`;
            const src = tiles[key];
            return (
              <div key={`${dx},${dy}`} className="osm-tile">
                {src ? <img src={src} alt="" /> : <div className="osm-placeholder" />}
              </div>
            );
          }),
        )}
        <div
          className="osm-pin"
          style={{
            left: `${((1 + center.fx) / 3) * 100}%`,
            top: `${((1 + center.fy) / 3) * 100}%`,
          }}
          title={`${lat.toFixed(5)}, ${lon.toFixed(5)}`}
        />
      </div>
    </div>
  );
}
