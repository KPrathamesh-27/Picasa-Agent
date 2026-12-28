use crate::{apply_exif_orientation, simd_resize_rgb8, ThumbnailError};
use image::{codecs::jpeg::JpegEncoder, DynamicImage, Rgb, RgbImage};
use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::io::BufWriter;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CollageLayout {
    Grid,
    Mosaic,
    Pile,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CollagePaper {
    Letter,
    A4,
    Square,
    Wide16x9,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CollageOptions {
    pub layout: CollageLayout,
    pub paper: CollagePaper,
    pub landscape: bool,
    pub spacing_px: u32,
    pub border_px: u32,
    pub background_rgb: [u8; 3],
    pub shadow: bool,
    pub preview_only: bool,
}

impl Default for CollageOptions {
    fn default() -> Self {
        Self {
            layout: CollageLayout::Grid,
            paper: CollagePaper::Letter,
            landscape: true,
            spacing_px: 16,
            border_px: 6,
            background_rgb: [24, 26, 30],
            shadow: true,
            preview_only: false,
        }
    }
}

fn canvas_size(paper: CollagePaper, landscape: bool, preview: bool) -> (u32, u32) {
    let (w, h) = match paper {
        CollagePaper::Letter => (1800, 1400),
        CollagePaper::A4 => (1860, 1315),
        CollagePaper::Square => (1600, 1600),
        CollagePaper::Wide16x9 => (1920, 1080),
    };
    let (w, h) = if landscape || w == h { (w, h) } else { (h, w) };
    if preview {
        (w / 2, h / 2)
    } else {
        (w, h)
    }
}

fn collision_safe_path(dir: &Path, stem: &str, ext: &str) -> PathBuf {
    let mut candidate = dir.join(format!("{stem}.{ext}"));
    let mut n = 1usize;
    while candidate.exists() {
        candidate = dir.join(format!("{stem}_{n}.{ext}"));
        n += 1;
    }
    candidate
}

fn load_oriented_rgb(path: &Path) -> Result<RgbImage, ThumbnailError> {
    let bytes = fs::read(path)?;
    let img = image::load_from_memory(&bytes)?;
    Ok(apply_exif_orientation(img.into_rgb8(), &bytes))
}

fn center_crop_fill(src: &RgbImage, target_w: u32, target_h: u32) -> RgbImage {
    let (sw, sh) = src.dimensions();
    if sw == 0 || sh == 0 || target_w == 0 || target_h == 0 {
        return RgbImage::new(target_w.max(1), target_h.max(1));
    }
    let scale = (target_w as f64 / sw as f64).max(target_h as f64 / sh as f64);
    let rw = ((sw as f64) * scale).ceil().max(target_w as f64) as u32;
    let rh = ((sh as f64) * scale).ceil().max(target_h as f64) as u32;
    let resized = image::imageops::resize(src, rw, rh, image::imageops::FilterType::Triangle);
    let crop_x = rw.saturating_sub(target_w) / 2;
    let crop_y = rh.saturating_sub(target_h) / 2;
    let mut out = RgbImage::new(target_w, target_h);
    for y in 0..target_h {
        for x in 0..target_w {
            out.put_pixel(x, y, *resized.get_pixel(crop_x + x, crop_y + y));
        }
    }
    out
}

fn paste_framed(
    canvas: &mut RgbImage,
    tile: &RgbImage,
    x: i32,
    y: i32,
    border_px: u32,
    shadow: bool,
) {
    let (cw, ch) = canvas.dimensions();
    let (tw, th) = tile.dimensions();
    let b = border_px as i32;
    if shadow {
        let sx0 = (x - b + 5).max(0) as u32;
        let sy0 = (y - b + 6).max(0) as u32;
        let sx1 = (x + tw as i32 + b + 5).min(cw as i32).max(0) as u32;
        let sy1 = (y + th as i32 + b + 6).min(ch as i32).max(0) as u32;
        for py in sy0..sy1 {
            for px in sx0..sx1 {
                let p = canvas.get_pixel_mut(px, py);
                p.0[0] = (u16::from(p.0[0]) * 60 / 100) as u8;
                p.0[1] = (u16::from(p.0[1]) * 60 / 100) as u8;
                p.0[2] = (u16::from(p.0[2]) * 60 / 100) as u8;
            }
        }
    }
    if border_px > 0 {
        let bx0 = (x - b).max(0) as u32;
        let by0 = (y - b).max(0) as u32;
        let bx1 = (x + tw as i32 + b).min(cw as i32).max(0) as u32;
        let by1 = (y + th as i32 + b).min(ch as i32).max(0) as u32;
        for py in by0..by1 {
            for px in bx0..bx1 {
                canvas.put_pixel(px, py, Rgb([248, 248, 248]));
            }
        }
    }
    for py in 0..th {
        let dy = y + py as i32;
        if dy < 0 || dy >= ch as i32 {
            continue;
        }
        for px in 0..tw {
            let dx = x + px as i32;
            if dx < 0 || dx >= cw as i32 {
                continue;
            }
            canvas.put_pixel(dx as u32, dy as u32, *tile.get_pixel(px, py));
        }
    }
}

/// Render a collage from `image_paths` (up to 16 images) and write to a collision-safe file in `out_dir`.
pub fn render_collage(
    image_paths: &[PathBuf],
    out_dir: &Path,
    stem: &str,
    format_ext: &str,
    opts: &CollageOptions,
) -> Result<PathBuf, ThumbnailError> {
    if image_paths.is_empty() {
        return Err(ThumbnailError::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "At least one image is required for a collage",
        )));
    }
    fs::create_dir_all(out_dir)?;
    let (cw, ch) = canvas_size(opts.paper, opts.landscape, opts.preview_only);
    let mut canvas = RgbImage::from_pixel(cw, ch, Rgb(opts.background_rgb));
    let scale = if opts.preview_only { 2 } else { 1 };
    let sp = (opts.spacing_px / scale).max(2);
    let border = opts.border_px / scale;

    let imgs: Vec<RgbImage> = image_paths
        .iter()
        .take(16)
        .filter_map(|p| load_oriented_rgb(p).ok())
        .collect();
    if imgs.is_empty() {
        return Err(ThumbnailError::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "No readable images provided for collage",
        )));
    }

    let n = imgs.len();
    match opts.layout {
        CollageLayout::Grid => {
            let cols = (n as f64).sqrt().ceil() as u32;
            let rows = ((n as u32) + cols - 1) / cols;
            let cell_w = (cw.saturating_sub(sp * (cols + 1)) / cols).max(16);
            let cell_h = (ch.saturating_sub(sp * (rows + 1)) / rows).max(16);
            for (idx, img) in imgs.iter().enumerate() {
                let c = (idx as u32) % cols;
                let r = (idx as u32) / cols;
                let x = sp + c * (cell_w + sp);
                let y = sp + r * (cell_h + sp);
                let tile = center_crop_fill(
                    img,
                    cell_w.saturating_sub(border * 2),
                    cell_h.saturating_sub(border * 2),
                );
                paste_framed(
                    &mut canvas,
                    &tile,
                    (x + border) as i32,
                    (y + border) as i32,
                    border,
                    opts.shadow,
                );
            }
        }
        CollageLayout::Mosaic => {
            // Hero left tile + stacked right tiles
            if n == 1 {
                let tile = center_crop_fill(
                    &imgs[0],
                    cw.saturating_sub(sp * 2),
                    ch.saturating_sub(sp * 2),
                );
                paste_framed(
                    &mut canvas,
                    &tile,
                    sp as i32,
                    sp as i32,
                    border,
                    opts.shadow,
                );
            } else {
                let left_w = ((cw as f32) * 0.56) as u32;
                let right_w = cw.saturating_sub(left_w + sp * 3);
                let hero = center_crop_fill(
                    &imgs[0],
                    left_w.saturating_sub(border * 2),
                    ch.saturating_sub(sp * 2 + border * 2),
                );
                paste_framed(
                    &mut canvas,
                    &hero,
                    (sp + border) as i32,
                    (sp + border) as i32,
                    border,
                    opts.shadow,
                );

                let rest = &imgs[1..];
                let rows = rest.len() as u32;
                let cell_h = (ch.saturating_sub(sp * (rows + 1)) / rows).max(16);
                for (i, img) in rest.iter().enumerate() {
                    let y = sp + (i as u32) * (cell_h + sp);
                    let tile = center_crop_fill(
                        img,
                        right_w.saturating_sub(border * 2),
                        cell_h.saturating_sub(border * 2),
                    );
                    paste_framed(
                        &mut canvas,
                        &tile,
                        (left_w + sp * 2 + border) as i32,
                        (y + border) as i32,
                        border,
                        opts.shadow,
                    );
                }
            }
        }
        CollageLayout::Pile => {
            // Deterministic staggered photo pile
            let tile_w = (cw * 46 / 100).max(64);
            let tile_h = (ch * 46 / 100).max(64);
            for (i, img) in imgs.iter().enumerate() {
                let fx = ((i * 37) % 100) as u32;
                let fy = ((i * 53 + 17) % 100) as u32;
                let max_x = cw.saturating_sub(tile_w + sp * 2).max(1);
                let max_y = ch.saturating_sub(tile_h + sp * 2).max(1);
                let x = sp + (max_x * fx / 100);
                let y = sp + (max_y * fy / 100);
                let tile = center_crop_fill(img, tile_w, tile_h);
                paste_framed(
                    &mut canvas,
                    &tile,
                    x as i32,
                    y as i32,
                    border.max(4 / scale),
                    opts.shadow,
                );
            }
        }
    }

    let ext = if format_ext.eq_ignore_ascii_case("png") {
        "png"
    } else {
        "jpg"
    };
    let dest = if opts.preview_only {
        out_dir.join(format!("{stem}.{ext}"))
    } else {
        collision_safe_path(out_dir, stem, ext)
    };
    let tmp = dest.with_extension(format!("tmp.{ext}"));
    if ext == "png" {
        canvas.save_with_format(&tmp, image::ImageFormat::Png)?;
    } else {
        let f = File::create(&tmp)?;
        let mut w = BufWriter::new(f);
        JpegEncoder::new_with_quality(&mut w, 92).encode_image(&canvas)?;
    }
    fs::rename(&tmp, &dest)?;
    Ok(dest)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HtmlGalleryItem {
    pub path: PathBuf,
    pub caption: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct HtmlGalleryResult {
    pub index_html: PathBuf,
    pub exported_count: usize,
    pub cancelled: bool,
}

fn escape_html(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Export a self-contained static HTML gallery (no external CDN, resized JPEGs + thumbnails).
pub fn export_html_gallery(
    items: &[HtmlGalleryItem],
    dest_dir: &Path,
    title: &str,
    max_edge: u32,
    should_continue: impl Fn() -> bool,
    mut on_progress: impl FnMut(usize, usize),
) -> Result<HtmlGalleryResult, ThumbnailError> {
    let media_dir = dest_dir.join("media");
    let thumb_dir = dest_dir.join("thumbs");
    fs::create_dir_all(&media_dir)?;
    fs::create_dir_all(&thumb_dir)?;

    let mut cards_html = String::new();
    let total = items.len();
    let mut exported = 0usize;

    for (idx, item) in items.iter().enumerate() {
        if !should_continue() {
            return Ok(HtmlGalleryResult {
                index_html: dest_dir.join("index.html"),
                exported_count: exported,
                cancelled: true,
            });
        }
        let Ok(rgb) = load_oriented_rgb(&item.path) else {
            continue;
        };
        let full = simd_resize_rgb8(DynamicImage::ImageRgb8(rgb.clone()), max_edge.max(640));
        let thumb = simd_resize_rgb8(DynamicImage::ImageRgb8(rgb), 320);

        let fname = format!("photo_{:04}.jpg", idx + 1);
        {
            let mut w = BufWriter::new(File::create(media_dir.join(&fname))?);
            JpegEncoder::new_with_quality(&mut w, 88).encode_image(&full)?;
        }
        {
            let mut w = BufWriter::new(File::create(thumb_dir.join(&fname))?);
            JpegEncoder::new_with_quality(&mut w, 80).encode_image(&thumb)?;
        }

        let cap = escape_html(&item.caption);
        cards_html.push_str(&format!(
            "<figure class=\"card\" onclick=\"openBox('media/{fname}','{cap}')\"><img loading=\"lazy\" src=\"thumbs/{fname}\" alt=\"{cap}\"><figcaption>{cap}</figcaption></figure>\n"
        ));
        exported += 1;
        on_progress(idx + 1, total);
    }

    let safe_title = escape_html(title);
    let html = format!(
        r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>{safe_title}</title>
<style>
body{{margin:0;font-family:system-ui,-apple-system,sans-serif;background:#111317;color:#eceef2;padding:24px}}
header{{max-width:1280px;margin:0 auto 20px;display:flex;justify-content:space-between;align-items:baseline}}
.grid{{max-width:1280px;margin:0 auto;display:grid;grid-template-columns:repeat(auto-fill,minmax(200px,1fr));gap:12px}}
.card{{margin:0;background:#1b1f26;border-radius:8px;overflow:hidden;cursor:pointer;border:1px solid #2a303b}}
.card img{{width:100%;height:180px;object-fit:cover;display:block}}
.card figcaption{{padding:8px 10px;font-size:12px;color:#b8c0cc;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}}
#box{{position:fixed;inset:0;background:rgba(0,0,0,.92);display:none;align-items:center;justify-content:center;flex-direction:column;padding:20px}}
#box.open{{display:flex}}
#box img{{max-width:94vw;max-height:84vh;border-radius:6px}}
#box p{{margin-top:10px;color:#d0d6e0}}
</style>
</head>
<body>
<header><h1>{safe_title}</h1><span>{exported} photos</span></header>
<main class="grid">{cards_html}</main>
<div id="box" onclick="this.classList.remove('open')"><img id="box-img" alt=""><p id="box-cap"></p></div>
<script>
function openBox(src,cap){{document.getElementById('box-img').src=src;document.getElementById('box-cap').textContent=cap;document.getElementById('box').classList.add('open');}}
document.addEventListener('keydown',e=>{{if(e.key==='Escape')document.getElementById('box').classList.remove('open');}});
</script>
</body>
</html>"#
    );
    let index_html = dest_dir.join("index.html");
    fs::write(&index_html, html)?;
    Ok(HtmlGalleryResult {
        index_html,
        exported_count: exported,
        cancelled: false,
    })
}

/// Resize selected images for OS sharing / email draft attachment (never overwrites originals).
pub fn prepare_share_export(
    paths: &[PathBuf],
    dest_dir: &Path,
    max_edge: u32,
) -> Result<Vec<PathBuf>, ThumbnailError> {
    fs::create_dir_all(dest_dir)?;
    let mut exported = Vec::new();
    for p in paths {
        let Ok(rgb) = load_oriented_rgb(p) else {
            continue;
        };
        let resized = simd_resize_rgb8(DynamicImage::ImageRgb8(rgb), max_edge.max(640));
        let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("photo");
        let dest = collision_safe_path(dest_dir, stem, "jpg");
        let mut w = BufWriter::new(File::create(&dest)?);
        JpegEncoder::new_with_quality(&mut w, 86).encode_image(&resized)?;
        exported.push(dest);
    }
    Ok(exported)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_collage_layouts_and_avoids_overwrite() {
        let dir = tempfile::tempdir().unwrap();
        let mut paths = Vec::new();
        for (i, c) in [(220, 40, 40), (40, 200, 80), (40, 100, 220)]
            .into_iter()
            .enumerate()
        {
            let p = dir.path().join(format!("src_{i}.png"));
            RgbImage::from_pixel(120, 90, Rgb([c.0, c.1, c.2]))
                .save(&p)
                .unwrap();
            paths.push(p);
        }
        let p_tiny = dir.path().join("tiny.png");
        RgbImage::from_pixel(40, 30, Rgb([200, 100, 50]))
            .save(&p_tiny)
            .unwrap();
        let filled = center_crop_fill(&image::open(&p_tiny).unwrap().into_rgb8(), 400, 300);
        assert_eq!(filled.dimensions(), (400, 300));
        assert_ne!(filled.get_pixel(399, 299).0, [0, 0, 0]);

        let out_dir = dir.path().join("out");
        for layout in [
            CollageLayout::Grid,
            CollageLayout::Mosaic,
            CollageLayout::Pile,
        ] {
            let opts = CollageOptions {
                layout,
                preview_only: false,
                ..Default::default()
            };
            let p1 = render_collage(&paths, &out_dir, "collage", "jpg", &opts).unwrap();
            let p2 = render_collage(&paths, &out_dir, "collage", "jpg", &opts).unwrap();
            assert_ne!(p1, p2);
            assert!(p1.exists() && p2.exists());
        }
    }

    #[test]
    fn exports_standalone_html_gallery_and_supports_cancel() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("p.png");
        RgbImage::from_pixel(160, 120, Rgb([90, 150, 210]))
            .save(&src)
            .unwrap();

        let items = vec![HtmlGalleryItem {
            path: src,
            caption: "Goa <Sunset>".to_owned(),
        }];
        let out = dir.path().join("gallery");
        let res =
            export_html_gallery(&items, &out, "Trip & Photos", 1280, || true, |_, _| {}).unwrap();
        assert!(!res.cancelled);
        assert_eq!(res.exported_count, 1);
        let html = fs::read_to_string(&res.index_html).unwrap();
        assert!(html.contains("Trip &amp; Photos"));
        assert!(html.contains("Goa &lt;Sunset&gt;"));
        assert!(out.join("media/photo_0001.jpg").exists());
        assert!(out.join("thumbs/photo_0001.jpg").exists());

        let cancelled = export_html_gallery(
            &items,
            &dir.path().join("g2"),
            "X",
            1280,
            || false,
            |_, _| {},
        )
        .unwrap();
        assert!(cancelled.cancelled);
        assert_eq!(cancelled.exported_count, 0);
    }
}
