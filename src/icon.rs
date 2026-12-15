//! Icon generation: a game's own icon with a controller badge, and PadPortal's logo.
//! Everything is drawn in code (no bundled artwork).

use std::path::Path;

use tiny_skia::{
    Color, FillRule, FilterQuality, GradientStop, LinearGradient, Mask, Paint, Path as SkPath, PathBuilder, Pixmap,
    PixmapPaint, Point, RadialGradient, Rect, SpreadMode, Transform,
};

use crate::win::Rgba;

fn badge_blue() -> Color {
    Color::from_rgba8(0, 72, 186, 255)
}

fn paint(c: Color) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color(c);
    p.anti_alias = true;
    p
}

fn rounded_rect(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<SkPath> {
    let r = r.min(w / 2.0).min(h / 2.0);
    let mut pb = PathBuilder::new();
    pb.move_to(x + r, y);
    pb.line_to(x + w - r, y);
    pb.quad_to(x + w, y, x + w, y + r);
    pb.line_to(x + w, y + h - r);
    pb.quad_to(x + w, y + h, x + w - r, y + h);
    pb.line_to(x + r, y + h);
    pb.quad_to(x, y + h, x, y + h - r);
    pb.line_to(x, y + r);
    pb.quad_to(x, y, x + r, y);
    pb.close();
    pb.finish()
}

fn circle(cx: f32, cy: f32, r: f32) -> Option<SkPath> {
    PathBuilder::from_circle(cx, cy, r)
}

fn fill(pm: &mut Pixmap, path: Option<SkPath>, p: &Paint) {
    if let Some(path) = path {
        pm.fill_path(&path, p, FillRule::Winding, Transform::identity(), None);
    }
}

/// A gamepad silhouette centred on (cx, cy); `s` = overall width.
/// `body` is the pad colour, `cut` the colour of the d-pad / face buttons.
fn draw_gamepad(pm: &mut Pixmap, cx: f32, cy: f32, s: f32, body: Color, cut: Color) {
    let k = s / 108.0; // designed at 108 units wide
    let b = paint(body);
    fill(pm, rounded_rect(cx - 50.0 * k, cy - 24.0 * k, 100.0 * k, 44.0 * k, 20.0 * k), &b);
    fill(pm, PathBuilder::from_oval(Rect::from_xywh(cx - 54.0 * k, cy - 10.0 * k, 38.0 * k, 46.0 * k).unwrap()), &b);
    fill(pm, PathBuilder::from_oval(Rect::from_xywh(cx + 16.0 * k, cy - 10.0 * k, 38.0 * k, 46.0 * k).unwrap()), &b);

    let c = paint(cut);
    let (dx, dy) = (cx - 29.0 * k, cy - 3.0 * k);
    fill(pm, rounded_rect(dx - 12.0 * k, dy - 4.0 * k, 24.0 * k, 8.0 * k, 1.5 * k), &c);
    fill(pm, rounded_rect(dx - 4.0 * k, dy - 12.0 * k, 8.0 * k, 24.0 * k, 1.5 * k), &c);
    let (bx, by, r, off) = (cx + 29.0 * k, cy - 3.0 * k, 4.6 * k, 9.0 * k);
    for (ox, oy) in [(0.0, -off), (0.0, off), (-off, 0.0), (off, 0.0)] {
        fill(pm, circle(bx + ox, by + oy, r), &c);
    }
}

/// White-ringed blue circle with a white gamepad, bottom-right of a 256 canvas.
fn draw_badge(pm: &mut Pixmap) {
    let (cx, cy, r) = (184.0, 184.0, 66.0);
    // soft shadow
    fill(pm, circle(cx + 2.0, cy + 4.0, r + 9.0), &paint(Color::from_rgba8(0, 0, 0, 60)));
    fill(pm, circle(cx, cy, r + 7.0), &paint(Color::WHITE));
    fill(pm, circle(cx, cy, r), &paint(badge_blue()));
    draw_gamepad(pm, cx, cy + 2.0, 100.0, Color::WHITE, badge_blue());
}

/// Draw `src` (premultiplied) scaled into the given square.
fn draw_scaled(dst: &mut Pixmap, src: &Rgba, x: f32, y: f32, size: f32, mask: Option<&Mask>) {
    let Some(srcmap) = Pixmap::from_vec(src.data.clone(), tiny_skia::IntSize::from_wh(src.width, src.height).unwrap())
    else {
        return;
    };
    let sx = size / src.width as f32;
    let sy = size / src.height as f32;
    let pp = PixmapPaint { quality: FilterQuality::Bicubic, ..Default::default() };
    dst.draw_pixmap(0, 0, srcmap.as_ref(), &pp, Transform::from_row(sx, 0.0, 0.0, sy, x, y), mask);
}

/// Does the image fill its whole square (opaque corners), like a tile?
fn is_full_bleed(img: &Rgba) -> bool {
    let (w, h) = (img.width as usize, img.height as usize);
    if w < 8 || h < 8 {
        return false;
    }
    let a = |x: usize, y: usize| img.data[(y * w + x) * 4 + 3];
    [(2, 2), (w - 3, 2), (2, h - 3), (w - 3, h - 3)].iter().all(|&(x, y)| a(x, y) > 200)
}

/// The game's icon with the controller badge, 256x256.
pub fn badged(base: &Rgba) -> Pixmap {
    let mut pm = Pixmap::new(256, 256).unwrap();
    if is_full_bleed(base) {
        // Square tiles get rounded corners so they sit nicely in the Start menu.
        let mut mask = Mask::new(256, 256).unwrap();
        if let Some(p) = rounded_rect(4.0, 4.0, 248.0, 248.0, 44.0) {
            mask.fill_path(&p, FillRule::Winding, true, Transform::identity());
        }
        draw_scaled(&mut pm, base, 4.0, 4.0, 248.0, Some(&mask));
    } else {
        // Free-standing art: nudge it toward the top-left so the badge hides less of it.
        draw_scaled(&mut pm, base, 0.0, 0.0, 240.0, None);
    }
    draw_badge(&mut pm);
    pm
}

/// PadPortal's own logo: a glowing portal tile with a controller.
pub fn logo(size: u32) -> Pixmap {
    let mut pm = Pixmap::new(256, 256).unwrap();
    // Frame
    let frame = rounded_rect(8.0, 8.0, 240.0, 240.0, 52.0);
    fill(&mut pm, frame, &paint(Color::from_rgba8(28, 18, 48, 255)));
    // Portal glow
    let glow = Paint {
        anti_alias: true,
        shader: RadialGradient::new(
            Point::from_xy(128.0, 120.0),
            0.0,
            Point::from_xy(128.0, 128.0),
            150.0,
            vec![
                GradientStop::new(0.0, Color::from_rgba8(214, 120, 255, 255)),
                GradientStop::new(0.55, Color::from_rgba8(130, 46, 220, 255)),
                GradientStop::new(1.0, Color::from_rgba8(64, 16, 128, 255)),
            ],
            SpreadMode::Pad,
            Transform::identity(),
        )
        .unwrap(),
        ..Default::default()
    };
    fill(&mut pm, rounded_rect(30.0, 30.0, 196.0, 196.0, 36.0), &glow);
    // A few "pixel" sparkles for a blocky, portal-ish feel
    let spark = paint(Color::from_rgba8(240, 200, 255, 170));
    for (x, y, s) in
        [(52.0, 58.0, 12.0), (186.0, 48.0, 10.0), (60.0, 186.0, 9.0), (196.0, 176.0, 12.0), (110.0, 44.0, 7.0)]
    {
        if let Some(r) = Rect::from_xywh(x, y, s, s) {
            pm.fill_rect(r, &spark, Transform::identity(), None);
        }
    }
    // Sheen
    let sheen = Paint {
        anti_alias: true,
        shader: LinearGradient::new(
            Point::from_xy(0.0, 30.0),
            Point::from_xy(0.0, 140.0),
            vec![
                GradientStop::new(0.0, Color::from_rgba8(255, 255, 255, 60)),
                GradientStop::new(1.0, Color::from_rgba8(255, 255, 255, 0)),
            ],
            SpreadMode::Pad,
            Transform::identity(),
        )
        .unwrap(),
        ..Default::default()
    };
    fill(&mut pm, rounded_rect(30.0, 30.0, 196.0, 110.0, 36.0), &sheen);
    // Controller
    draw_gamepad(&mut pm, 129.0, 140.0, 172.0, Color::from_rgba8(30, 10, 60, 90), Color::TRANSPARENT);
    draw_gamepad(&mut pm, 128.0, 134.0, 172.0, Color::WHITE, Color::from_rgba8(110, 36, 200, 255));
    if size == 256 { pm } else { resize(&pm, size) }
}

/// Good-quality downscale (progressive halving, then a final bicubic step).
pub fn resize(src: &Pixmap, size: u32) -> Pixmap {
    let mut cur = src.clone();
    while cur.width() / 2 >= size && cur.width() / 2 > 0 {
        let half = cur.width() / 2;
        cur = scale_to(&cur, half);
    }
    if cur.width() != size { scale_to(&cur, size) } else { cur }
}

fn scale_to(src: &Pixmap, size: u32) -> Pixmap {
    let mut out = Pixmap::new(size, size).unwrap();
    let s = size as f32 / src.width() as f32;
    let pp = PixmapPaint { quality: FilterQuality::Bicubic, ..Default::default() };
    out.draw_pixmap(0, 0, src.as_ref(), &pp, Transform::from_scale(s, s), None);
    out
}

/// Straight (non-premultiplied) RGBA, as ICO / egui-from-unmultiplied want.
pub fn straight_rgba(pm: &Pixmap) -> Vec<u8> {
    let mut out = Vec::with_capacity(pm.data().len());
    for px in pm.pixels() {
        let c = px.demultiply();
        out.extend_from_slice(&[c.red(), c.green(), c.blue(), c.alpha()]);
    }
    out
}

/// Write a multi-resolution .ico.
pub fn write_ico(master: &Pixmap, path: &Path) -> std::io::Result<()> {
    let mut dir = ico::IconDir::new(ico::ResourceType::Icon);
    for size in [256u32, 64, 48, 32, 24, 16] {
        let pm = if size == master.width() { master.clone() } else { resize(master, size) };
        let img = ico::IconImage::from_rgba_data(size, size, straight_rgba(&pm));
        dir.add_entry(ico::IconDirEntry::encode(&img)?);
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut f = std::fs::File::create(path)?;
    dir.write(&mut f)
}

/// Read the entry closest to (but not smaller than) `want` px from an .ico: (size, straight RGBA).
pub fn read_ico(path: &Path, want: u32) -> Option<(u32, Vec<u8>)> {
    let f = std::fs::File::open(path).ok()?;
    let dir = ico::IconDir::read(f).ok()?;
    let entry = dir
        .entries()
        .iter()
        .filter(|e| e.width() >= want)
        .min_by_key(|e| e.width())
        .or_else(|| dir.entries().iter().max_by_key(|e| e.width()))?;
    let img = entry.decode().ok()?;
    (img.width() == img.height()).then(|| (img.width(), img.rgba_data().to_vec()))
}

/// A plain fallback when a game has no usable icon.
pub fn fallback_base() -> Rgba {
    let mut pm = Pixmap::new(256, 256).unwrap();
    fill(&mut pm, rounded_rect(16.0, 16.0, 224.0, 224.0, 44.0), &paint(Color::from_rgba8(70, 74, 86, 255)));
    Rgba { width: 256, height: 256, data: pm.data().to_vec() }
}
