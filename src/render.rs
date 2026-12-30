//! One renderer for preview, PNG export and print. The result is 1 bit
//! (black or white), exactly what the thermal head will do.

use crate::model::{media, Align, ImageMode, Kind, Label, LineStyle, Object, Orientation, Shape, VAlign, PX_PER_PT};
use cosmic_text::{Attrs, Buffer, Color, Family, FontSystem, Metrics, Shaping, Stretch, Style, SwashCache, Weight, Wrap};
use std::path::{Path, PathBuf};
use tiny_skia::{FillRule, Paint, PathBuilder, Pixmap, PixmapPaint, PremultipliedColorU8, Rect, Stroke, Transform};

const BROTHER_FONTS: &str =
    "/Applications/P-touch Editor.app/Contents/Frameworks/BRLBXWrapperMac.framework/Versions/A/Resources/fonts.bundle";
/// Auto-sized text on endless tape stops here, or a short word gets very long.
const MAX_TAPE_FONT: f32 = 64.0;
const LINE_HEIGHT: f32 = 1.18;
/// Corner radius and inner margins (sides, top and bottom) of inverted text boxes, in points.
const INVERT_RADIUS: f32 = 3.0;
const INVERT_PAD: (f32, f32) = (5.0, 3.0);

/// Black/white bitmap, row by row, 0 = black, 255 = white.
pub struct Bitmap {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

impl Bitmap {
    pub fn png(&self) -> anyhow::Result<Vec<u8>> {
        let img = image::GrayImage::from_raw(self.width, self.height, self.pixels.clone())
            .ok_or_else(|| anyhow::anyhow!("Bitmap hat falsche Größe"))?;
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png)?;
        Ok(out.into_inner())
    }
}

pub struct Renderer {
    fonts: FontSystem,
    cache: SwashCache,
    image_dir: PathBuf,
}

struct TextSpec<'a> {
    text: &'a str,
    font: &'a str,
    bold: bool,
    italic: bool,
    /// Line height factor.
    line: f32,
    /// Extra space after each letter, in the unit of the size it is used with (pixels).
    track: f32,
}

impl<'a> TextSpec<'a> {
    fn plain(text: &'a str, font: &'a str, bold: bool, italic: bool) -> Self {
        TextSpec { text, font, bold, italic, line: 1.0, track: 0.0 }
    }
}

impl Renderer {
    pub fn new(image_dir: impl Into<PathBuf>) -> Self {
        let mut fonts = FontSystem::new();
        // Brother installs its symbol fonts as .dfont, which fontdb cannot read.
        for sfnt in dfont_fonts() {
            fonts.db_mut().load_font_data(sfnt);
        }
        // Clip art of old templates uses fonts shipped inside P-touch Editor.
        for font in ["PtcDingbats2.otf", "PtcDingbats3.otf"] {
            let _ = fonts.db_mut().load_font_file(Path::new(BROTHER_FONTS).join(font));
        }
        Renderer { fonts, cache: SwashCache::new(), image_dir: image_dir.into() }
    }

    /// Family name for a family or PostScript name, as old templates use both.
    pub fn family(&self, name: &str) -> Option<String> {
        let by_family = self.fonts.db().faces().find(|f| f.families.iter().any(|(n, _)| n == name));
        let face = by_family.or_else(|| self.fonts.db().faces().find(|f| f.post_script_name == name))?;
        Some(if face.families.iter().any(|(n, _)| n == name) { name.to_string() } else { face.families.first()?.0.clone() })
    }

    /// Installed font family names, sorted.
    pub fn families(&self) -> Vec<String> {
        let mut names: Vec<String> = self
            .fonts
            .db()
            .faces()
            .filter_map(|f| f.families.first().map(|(n, _)| n.clone()))
            // Hidden system fonts, and a bitmap font the glyph cache cannot hold.
            .filter(|n| !n.starts_with('.') && n != "GB18030 Bitmap")
            .collect();
        names.sort();
        names.dedup();
        names
    }

    /// The cut of a family that comes closest to regular or bold, upright or italic. The text
    /// engine takes a family only on an exact match of weight, style and width and silently
    /// falls back to the system font otherwise: Futura has no regular (only medium), DIN
    /// Alternate only bold, DIN Condensed only a condensed cut.
    fn face(&self, family: &str, bold: bool, italic: bool) -> (Weight, Style, Stretch) {
        let want = if bold { 700 } else { 400 };
        self.fonts
            .db()
            .faces()
            .filter(|f| f.families.iter().any(|(n, _)| n == family))
            .min_by_key(|f| {
                let style = u32::from((f.style != Style::Normal) != italic);
                let width = (f.stretch.to_number() as i32 - Stretch::Normal.to_number() as i32).unsigned_abs();
                (style, width, (i32::from(f.weight.0) - want).unsigned_abs())
            })
            .map_or((Weight(want as u16), if italic { Style::Italic } else { Style::Normal }, Stretch::Normal), |f| (f.weight, f.style, f.stretch))
    }

    pub fn has_font(&self, name: &str) -> bool {
        self.family(name).is_some()
    }

    fn layout(&mut self, spec: &TextSpec, size: f32) -> Buffer {
        let family = self.family(spec.font).unwrap_or_else(|| "Helvetica".into());
        let (weight, style, stretch) = self.face(&family, spec.bold, spec.italic);
        let attrs = Attrs::new().family(Family::Name(&family)).weight(weight).style(style).stretch(stretch);
        let mut buffer = Buffer::new(&mut self.fonts, Metrics::new(size, size * LINE_HEIGHT * spec.line));
        buffer.set_wrap(Wrap::None);
        buffer.set_size(None, None);
        buffer.set_text(spec.text, &attrs, Shaping::Advanced, None);
        buffer.shape_until_scroll(&mut self.fonts, false);
        buffer
    }

    /// Width and height of the unwrapped text at `size`, in the same unit as `size`.
    fn measure(&mut self, spec: &TextSpec, size: f32) -> (f32, f32) {
        let buffer = self.layout(spec, size);
        buffer
            .layout_runs()
            .fold((0.0f32, 0.0f32), |(w, h), run| (w.max(run.line_w + spec.track * run.glyphs.len().saturating_sub(1) as f32), h.max(run.line_top + run.line_height)))
    }

    /// Largest size at which the text fits into `w` × `h` pixels.
    fn fit(&mut self, spec: &TextSpec, w: f32, h: f32) -> f32 {
        if spec.track != 0.0 {
            // Letter spacing does not scale with the size, so search for the size.
            let (mut lo, mut hi) = (4.0f32, 400.0f32);
            for _ in 0..16 {
                let mid = (lo + hi) / 2.0;
                let (tw, th) = self.measure(spec, mid);
                if tw <= w + 0.5 && th <= h + 0.5 { lo = mid } else { hi = mid }
            }
            return lo;
        }
        // Text scales almost linearly, so one measurement gets close.
        let (tw, th) = self.measure(spec, 100.0);
        if tw <= 0.0 || th <= 0.0 {
            return 100.0;
        }
        let mut size = 100.0 * (w / tw).min(h / th);
        for _ in 0..20 {
            let (tw, th) = self.measure(spec, size);
            if tw <= w + 0.5 && th <= h + 0.5 {
                break;
            }
            size *= 0.97;
        }
        size.max(4.0)
    }

    /// Printable canvas in points: (width, height) as the label is read.
    pub fn canvas_pt(&mut self, label: &Label) -> anyhow::Result<(f32, f32)> {
        let m = media(&label.media)?;
        let cross = crate::model::Format::of(label).cross(m);
        let long = match (m.long(), label.length) {
            (Some(fixed), _) => fixed,
            (None, Some(len)) => len.max(crate::model::MIN_TAPE_PT),
            (None, None) => self.auto_length(label, cross),
        };
        Ok(match label.orientation {
            Orientation::Landscape => (long, cross),
            Orientation::Portrait => (cross, long),
        })
    }

    /// Length of continuous tape needed for the content.
    fn auto_length(&mut self, label: &Label, cross: f32) -> f32 {
        let mut end = 0.0f32;
        for o in &label.objects {
            let needed = match (&o.kind, label.orientation) {
                (Kind::Text { text, font, bold, italic, size, auto_fit, invert, line_spacing, spacing, .. }, Orientation::Landscape) => {
                    let spec = TextSpec { text, font, bold: *bold, italic: *italic, line: *line_spacing, track: spacing * PX_PER_PT };
                    let (padx, pady) = if *invert { INVERT_PAD } else { (0.0, 0.0) };
                    let size = if *auto_fit {
                        let (_, th) = self.measure(&spec, 100.0);
                        if th > 0.0 { (100.0 * (o.h.min(cross) - 2.0 * pady) / th).min(MAX_TAPE_FONT) } else { 24.0 }
                    } else {
                        *size
                    };
                    o.x + self.measure(&spec, size).0 + 6.0 + 2.0 * padx
                }
                (_, Orientation::Landscape) => o.x + o.w,
                (_, Orientation::Portrait) => o.y + o.h,
            };
            end = end.max(needed);
        }
        // The QL-700 cannot cut pieces shorter than about 12.7 mm.
        end.ceil().clamp(36.0, 2800.0)
    }

    /// The name of a family set in the family itself, `height` pixels high, for pickers.
    pub fn font_sample(&mut self, family: &str, height: u32) -> Bitmap {
        let spec = TextSpec::plain(family, family, false, false);
        let size = height as f32 * 0.6;
        let width = (self.measure(&spec, size).0.ceil() as u32 + 4).clamp(8, 1200);
        let mut layer = Pixmap::new(width, height.max(1)).unwrap_or_else(|| unreachable!("non-zero size"));
        self.draw_text(&mut layer, &spec, size, Align::Left, VAlign::Middle, true, false);
        let pixels = layer.pixels().iter().map(|p| if p.alpha() > 127 { 0 } else { 255 }).collect();
        Bitmap { width, height: height.max(1), pixels }
    }

    /// A square picture of one symbol, for pickers.
    pub fn symbol(&mut self, font: &str, code: u32, size_pt: f32) -> anyhow::Result<Bitmap> {
        let kind = Kind::Symbol { font: font.into(), code };
        let layer = self.object(&Object { x: 0.0, y: 0.0, w: size_pt, h: size_pt, rotation: 0.0, kind })?;
        // The layer is transparent where there is no ink.
        let pixels = layer.pixels().iter().map(|p| if p.alpha() > 127 { 0 } else { 255 }).collect();
        Ok(Bitmap { width: layer.width(), height: layer.height(), pixels })
    }

    pub fn render(&mut self, label: &Label) -> anyhow::Result<Bitmap> {
        label.validate()?;
        let (cw, ch) = self.canvas_pt(label)?;
        let (pw, ph) = ((cw * PX_PER_PT).round() as u32, (ch * PX_PER_PT).round() as u32);
        let mut canvas = Pixmap::new(pw, ph).ok_or_else(|| anyhow::anyhow!("Etikett zu groß"))?;
        canvas.fill(tiny_skia::Color::WHITE);

        let auto_long = media(&label.media)?.page_length.is_none() && label.length.is_none();
        for o in &label.objects {
            let mut o = o.clone();
            // On auto-length tape a text box follows the tape length.
            if auto_long && matches!(o.kind, Kind::Text { .. }) && o.rotation == 0.0 {
                if label.orientation == Orientation::Landscape {
                    o.w = (cw - o.x).max(1.0);
                }
            }
            let layer = self.object(&o)?;
            let (x, y) = (o.x * PX_PER_PT, o.y * PX_PER_PT);
            let (cx, cy) = (x + layer.width() as f32 / 2.0, y + layer.height() as f32 / 2.0);
            canvas.draw_pixmap(
                0,
                0,
                layer.as_ref(),
                &PixmapPaint::default(),
                Transform::from_translate(x, y).post_rotate_at(o.rotation, cx, cy),
                None,
            );
        }
        let pixels = canvas.pixels().iter().map(|p| if luma(p.red(), p.green(), p.blue()) < 128.0 { 0 } else { 255 }).collect();
        Ok(Bitmap { width: pw, height: ph, pixels })
    }

    /// What goes to the printer: the label, or for a flag both halves with the wrap between them.
    /// Halves side by side fold like a book and both read upright; halves one above the other
    /// fold like a tent card, so the second is printed upside down.
    pub fn render_print(&mut self, label: &Label) -> anyhow::Result<Bitmap> {
        let half = self.render(label)?;
        let Some(gap) = label.flag_gap() else { return Ok(half) };
        let gap = (gap * PX_PER_PT).round() as u32;
        let (w, h) = (half.width as usize, half.height as usize);
        let along = label.fold == crate::model::Fold::Vertical;
        let (width, height) = if along { (2 * half.width + gap, half.height) } else { (half.width, 2 * half.height + gap) };
        let long = if label.orientation == Orientation::Landscape { half.width } else { half.height };
        anyhow::ensure!(label.printed_long(long as f32 / PX_PER_PT) <= 2800.0, "Fahne zu lang: beide Hälften und der Stab brauchen mehr als 988 mm");
        let mut pixels = vec![255u8; width as usize * height as usize];
        let stride = width as usize;
        for y in 0..h {
            let row = &half.pixels[y * w..(y + 1) * w];
            pixels[y * stride..y * stride + w].copy_from_slice(row);
            if along {
                let x0 = w + gap as usize;
                pixels[y * stride + x0..y * stride + x0 + w].copy_from_slice(row);
            } else {
                // Turned by 180°: last row first, each row backwards.
                let to = height as usize - 1 - y;
                for (x, p) in row.iter().enumerate() {
                    pixels[to * stride + w - 1 - x] = *p;
                }
            }
        }
        Ok(Bitmap { width, height, pixels })
    }

    fn object(&mut self, o: &Object) -> anyhow::Result<Pixmap> {
        let (w, h) = (((o.w * PX_PER_PT).round() as u32).max(1), ((o.h * PX_PER_PT).round() as u32).max(1));
        let mut layer = Pixmap::new(w, h).ok_or_else(|| anyhow::anyhow!("Objekt zu groß"))?;
        match &o.kind {
            Kind::Text { text, font, bold, italic, size, auto_fit, align, invert, underline, valign, line_spacing, spacing } => {
                let spec = TextSpec { text, font, bold: *bold, italic: *italic, line: *line_spacing, track: spacing * PX_PER_PT };
                if *invert {
                    let padx = (INVERT_PAD.0 * PX_PER_PT).min(w as f32 / 6.0).round() as u32;
                    let pady = (INVERT_PAD.1 * PX_PER_PT).min(h as f32 / 6.0).round() as u32;
                    fill_rounded(&mut layer, INVERT_RADIUS * PX_PER_PT);
                    let (iw, ih) = (w.saturating_sub(2 * padx).max(1), h.saturating_sub(2 * pady).max(1));
                    if let Some(mut inner) = Pixmap::new(iw, ih) {
                        let px = if *auto_fit { self.fit(&spec, iw as f32, ih as f32) } else { size * PX_PER_PT };
                        self.draw_text(&mut inner, &spec, px, *align, *valign, false, *underline);
                        layer.draw_pixmap(padx as i32, pady as i32, inner.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
                    }
                } else {
                    let px = if *auto_fit { self.fit(&spec, w as f32, h as f32) } else { size * PX_PER_PT };
                    self.draw_text(&mut layer, &spec, px, *align, *valign, true, *underline);
                }
            }
            Kind::Symbol { font, code } => {
                let ch = char::from_u32(*code).unwrap_or('?').to_string();
                // Brother's symbol fonts; a missing one shows as an empty box.
                if self.has_font(font) {
                    let spec = TextSpec::plain(&ch, font, false, false);
                    let px = self.fit(&spec, w as f32, h as f32);
                    self.draw_text(&mut layer, &spec, px, Align::Center, VAlign::Middle, true, false);
                } else {
                    stroke_rect(&mut layer, 2.0 * PX_PER_PT, 0.0, LineStyle::Solid);
                }
            }
            Kind::Rect { stroke, radius, style, fill, shape } => match (shape, fill) {
                (Shape::Rect, true) => fill_rounded(&mut layer, radius * PX_PER_PT),
                (Shape::Rect, false) => stroke_rect(&mut layer, stroke * PX_PER_PT, radius * PX_PER_PT, *style),
                (Shape::Ellipse, true) => fill_ellipse(&mut layer),
                (Shape::Ellipse, false) => stroke_ellipse(&mut layer, stroke * PX_PER_PT, *style),
            },
            Kind::Line { stroke, style } => draw_line(&mut layer, stroke * PX_PER_PT, *style),
            Kind::Code { data, symbology } => crate::code::draw(&mut layer, data, *symbology)?,
            Kind::Image { file, mode, invert } => {
                let path = self.image_path(file)?;
                let img = image::open(&path).map_err(|e| anyhow::anyhow!("Bild {}: {e}", path.display()))?;
                draw_image(&mut layer, &img, *mode, *invert);
            }
        }
        Ok(layer)
    }

    /// Labels may only name pictures in the library, never other files.
    fn image_path(&self, file: &str) -> anyhow::Result<PathBuf> {
        anyhow::ensure!(crate::library::is_plain_name(file), "Bild „{file}“ liegt nicht in der Bibliothek");
        Ok(self.image_dir.join(file))
    }

    fn draw_text(&mut self, layer: &mut Pixmap, spec: &TextSpec, size: f32, align: Align, valign: VAlign, black: bool, underline: bool) {
        let buffer = self.layout(spec, size);
        let runs: Vec<_> = buffer.layout_runs().collect();
        let total = runs.iter().fold(0.0f32, |h, r| h.max(r.line_top + r.line_height));
        let (w, h) = (layer.width() as i32, layer.height() as i32);
        let top = match valign {
            VAlign::Top => 0.0,
            VAlign::Middle => (h as f32 - total) / 2.0,
            VAlign::Bottom => h as f32 - total,
        }
        .round() as i32;
        let ink = if black { PremultipliedColorU8::from_rgba(0, 0, 0, 255) } else { PremultipliedColorU8::from_rgba(255, 255, 255, 255) };
        for run in &runs {
            let line_w = run.line_w + spec.track * run.glyphs.len().saturating_sub(1) as f32;
            let left = match align {
                Align::Left => 0.0,
                Align::Center => (w as f32 - line_w) / 2.0,
                Align::Right => w as f32 - line_w,
            }
            .round() as i32;
            for (n, glyph) in run.glyphs.iter().enumerate() {
                let physical = glyph.physical((spec.track * n as f32, 0.0), 1.0);
                let pixels = layer.pixels_mut();
                self.cache.with_pixels(&mut self.fonts, physical.cache_key, Color::rgb(0, 0, 0), |x, y, color| {
                    let px = left + physical.x + x;
                    let py = top + run.line_y.round() as i32 + physical.y + y;
                    if color.a() >= 128 && px >= 0 && py >= 0 && px < w && py < h {
                        if let Some(ink) = ink {
                            pixels[(py * w + px) as usize] = ink;
                        }
                    }
                });
            }
            if underline && line_w > 0.0 {
                let thick = (size * 0.07).round().max(1.0) as i32;
                let y = top + run.line_y.round() as i32 + (size * 0.12).round() as i32;
                for py in y.max(0)..(y + thick).min(h) {
                    for px in left.max(0)..(left + line_w.round() as i32).min(w) {
                        if let Some(ink) = ink {
                            layer.pixels_mut()[(py * w + px) as usize] = ink;
                        }
                    }
                }
            }
        }
    }
}

fn dfont_fonts() -> Vec<Vec<u8>> {
    let dirs = [Some(PathBuf::from("/Library/Fonts")), dirs::font_dir()];
    dirs.into_iter()
        .flatten()
        .filter_map(|d| std::fs::read_dir(d).ok())
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "dfont"))
        .filter_map(|p| std::fs::read(p).ok())
        .flat_map(|data| dfont_sfnts(&data).unwrap_or_default())
        .collect()
}

/// The `sfnt` resources of a data-fork resource file.
fn dfont_sfnts(data: &[u8]) -> Option<Vec<Vec<u8>>> {
    let be = |at: usize, n: usize| -> Option<usize> {
        data.get(at..at.checked_add(n)?).map(|b| b.iter().fold(0, |v, x| v << 8 | *x as usize))
    };
    let (data_start, map) = (be(0, 4)?, be(4, 4)?);
    let types = map + be(map + 24, 2)?;
    let count = (be(types, 2)? + 1) & 0xffff;
    let mut out = Vec::new();
    for i in 0..count {
        let entry = types + 2 + i * 8;
        if data.get(entry..entry + 4)? != b"sfnt" {
            continue;
        }
        let refs = types + be(entry + 6, 2)?;
        for r in 0..=be(entry + 4, 2)? {
            let at = data_start + be(refs + r * 12 + 5, 3)?;
            let len = be(at, 4)?;
            out.push(data.get(at + 4..(at + 4).checked_add(len)?)?.to_vec());
        }
    }
    Some(out)
}

fn luma(r: u8, g: u8, b: u8) -> f32 {
    0.299 * r as f32 + 0.587 * g as f32 + 0.114 * b as f32
}

fn black() -> Paint<'static> {
    let mut paint = Paint::default();
    paint.set_color(tiny_skia::Color::BLACK);
    paint
}

/// Rounded rectangle path with its edges at `l, t, r, b`.
fn rounded(l: f32, t: f32, r: f32, b: f32, rad: f32) -> Option<tiny_skia::Path> {
    if r <= l || b <= t {
        return None;
    }
    let rad = rad.min((r - l) / 2.0).min((b - t) / 2.0).max(0.0);
    let mut pb = PathBuilder::new();
    pb.move_to(l + rad, t);
    pb.line_to(r - rad, t);
    pb.quad_to(r, t, r, t + rad);
    pb.line_to(r, b - rad);
    pb.quad_to(r, b, r - rad, b);
    pb.line_to(l + rad, b);
    pb.quad_to(l, b, l, b - rad);
    pb.line_to(l, t + rad);
    pb.quad_to(l, t, l + rad, t);
    pb.close();
    pb.finish()
}

fn fill_rounded(layer: &mut Pixmap, radius: f32) {
    let (w, h) = (layer.width() as f32, layer.height() as f32);
    if let Some(path) = rounded(0.0, 0.0, w, h, radius) {
        layer.fill_path(&path, &black(), FillRule::Winding, Transform::identity(), None);
    }
}

/// Solid black box with pixel-exact edges.
fn fill_box(layer: &mut Pixmap, x0: f32, y0: f32, x1: f32, y1: f32) {
    let (x0, y0, x1, y1) = (x0.round(), y0.round(), x1.round().max(x0.round() + 1.0), y1.round().max(y0.round() + 1.0));
    if let Some(r) = Rect::from_ltrb(x0, y0, x1, y1) {
        layer.fill_rect(r, &black(), Transform::identity(), None);
    }
}

/// Dashes along `len` that start and end with a dash: (offset, length) pairs, dash 4×, gap 2× stroke.
fn dashes(len: f32, stroke: f32) -> Vec<(f32, f32)> {
    let (d, g) = (4.0 * stroke, 2.0 * stroke);
    let n = ((len + g) / (d + g)).round().max(1.0);
    let k = (len + g) / (n * (d + g));
    (0..n as usize).map(|i| (i as f32 * (d + g) * k, d * k)).collect()
}

/// Round dots along polylines with gaps about one stroke wide, evenly spread per piece.
/// `closed` pieces leave out their last point, which starts the next piece.
fn dots(layer: &mut Pixmap, pieces: &[Vec<(f32, f32)>], stroke: f32, closed: bool) {
    for piece in pieces {
        let lens: Vec<f32> = piece.windows(2).map(|p| ((p[1].0 - p[0].0).powi(2) + (p[1].1 - p[0].1).powi(2)).sqrt()).collect();
        let total: f32 = lens.iter().sum();
        if total < 0.01 {
            continue;
        }
        let n = (total / (2.0 * stroke)).round().max(1.0) as usize;
        for i in 0..=n {
            if closed && i == n {
                break;
            }
            let mut at = total * i as f32 / n as f32;
            for (seg, len) in lens.iter().enumerate() {
                if at <= *len + 1e-3 || seg == lens.len() - 1 {
                    let f = if *len > 0.0 { (at / len).min(1.0) } else { 0.0 };
                    let (a, b) = (piece[seg], piece[seg + 1]);
                    if let Some(c) = PathBuilder::from_circle(a.0 + (b.0 - a.0) * f, a.1 + (b.1 - a.1) * f, stroke / 2.0) {
                        layer.fill_path(&c, &black(), FillRule::Winding, Transform::identity(), None);
                    }
                    break;
                }
                at -= len;
            }
        }
    }
}

fn stroke_rect(layer: &mut Pixmap, stroke: f32, radius: f32, style: LineStyle) {
    let (w, h) = (layer.width() as f32, layer.height() as f32);
    let inset = stroke / 2.0;
    let (l, t, r, b) = (inset, inset, w - inset, h - inset);
    if r <= l || b <= t {
        return;
    }
    let rad = radius.min((r - l) / 2.0).min((b - t) / 2.0).max(0.0);
    let ring = |layer: &mut Pixmap, l, t, r, b, rad| {
        if let Some(path) = rounded(l, t, r, b, rad) {
            layer.stroke_path(&path, &black(), &Stroke { width: stroke, ..Stroke::default() }, Transform::identity(), None);
        }
    };
    match style {
        LineStyle::Solid => ring(layer, l, t, r, b, rad),
        LineStyle::Double => {
            ring(layer, l, t, r, b, rad);
            let gap = 2.0 * stroke;
            ring(layer, l + gap, t + gap, r - gap, b - gap, (rad - gap).max(0.0));
        }
        LineStyle::Dashed => {
            let s = stroke.round().max(1.0);
            // Without rounded corners the dashes of two sides meet in the corner square.
            let ext = if rad < 0.5 { s / 2.0 } else { 0.0 };
            let (xa, xb, ya, yb) = (l + rad - ext, r - rad + ext, t + rad - ext, b - rad + ext);
            for (off, len) in dashes(xb - xa, s) {
                fill_box(layer, xa + off, 0.0, xa + off + len, s);
                fill_box(layer, xa + off, h - s, xa + off + len, h);
            }
            for (off, len) in dashes(yb - ya, s) {
                fill_box(layer, 0.0, ya + off, s, ya + off + len);
                fill_box(layer, w - s, ya + off, w, ya + off + len);
            }
            if rad >= 0.5 {
                // Solid corner arcs hold the dashed sides together.
                let mut pb = PathBuilder::new();
                for (c, from, to) in [
                    ((r, t), (r - rad, t), (r, t + rad)),
                    ((r, b), (r, b - rad), (r - rad, b)),
                    ((l, b), (l + rad, b), (l, b - rad)),
                    ((l, t), (l, t + rad), (l + rad, t)),
                ] {
                    pb.move_to(from.0, from.1);
                    pb.quad_to(c.0, c.1, to.0, to.1);
                }
                if let Some(path) = pb.finish() {
                    layer.stroke_path(&path, &black(), &Stroke { width: s, ..Stroke::default() }, Transform::identity(), None);
                }
            }
        }
        LineStyle::Dotted => {
            let arc = |c: (f32, f32), a: (f32, f32), b: (f32, f32)| -> Vec<(f32, f32)> {
                (0..=12)
                    .map(|i| {
                        let u = i as f32 / 12.0;
                        let (p, q, v) = ((1.0 - u).powi(2), 2.0 * u * (1.0 - u), u * u);
                        (p * a.0 + q * c.0 + v * b.0, p * a.1 + q * c.1 + v * b.1)
                    })
                    .collect()
            };
            let pieces = vec![
                vec![(l + rad, t), (r - rad, t)],
                arc((r, t), (r - rad, t), (r, t + rad)),
                vec![(r, t + rad), (r, b - rad)],
                arc((r, b), (r, b - rad), (r - rad, b)),
                vec![(r - rad, b), (l + rad, b)],
                arc((l, b), (l + rad, b), (l, b - rad)),
                vec![(l, b - rad), (l, t + rad)],
                arc((l, t), (l, t + rad), (l + rad, t)),
            ];
            dots(layer, &pieces, stroke, true);
        }
    }
}

fn fill_ellipse(layer: &mut Pixmap) {
    let (w, h) = (layer.width() as f32, layer.height() as f32);
    if let Some(path) = Rect::from_ltrb(0.0, 0.0, w, h).and_then(PathBuilder::from_oval) {
        layer.fill_path(&path, &black(), FillRule::Winding, Transform::identity(), None);
    }
}

/// An elliptic outline inside the layer. Solid and double are plain strokes; dashes are spread
/// evenly around the circumference, dots too.
fn stroke_ellipse(layer: &mut Pixmap, stroke: f32, style: LineStyle) {
    let (w, h) = (layer.width() as f32, layer.height() as f32);
    let inset = stroke / 2.0;
    let (l, t, r, b) = (inset, inset, w - inset, h - inset);
    if r <= l || b <= t {
        return;
    }
    let ring = |layer: &mut Pixmap, l: f32, t: f32, r: f32, b: f32, width: f32, dash: Option<(f32, f32)>| {
        let Some(path) = Rect::from_ltrb(l, t, r, b).and_then(PathBuilder::from_oval) else { return };
        let dash = dash.and_then(|(on, off)| tiny_skia::StrokeDash::new(vec![on, off], 0.0));
        layer.stroke_path(&path, &black(), &Stroke { width, dash, ..Stroke::default() }, Transform::identity(), None);
    };
    // Ramanujan's approximation of the circumference.
    let (a, c) = ((r - l) / 2.0, (b - t) / 2.0);
    let perimeter = std::f32::consts::PI * (3.0 * (a + c) - ((3.0 * a + c) * (a + 3.0 * c)).sqrt());
    match style {
        LineStyle::Solid => ring(layer, l, t, r, b, stroke, None),
        LineStyle::Double => {
            ring(layer, l, t, r, b, stroke, None);
            let gap = 2.0 * stroke;
            ring(layer, l + gap, t + gap, r - gap, b - gap, stroke, None);
        }
        LineStyle::Dashed => {
            let s = stroke.round().max(1.0);
            let (d, g) = (4.0 * s, 2.0 * s);
            let n = (perimeter / (d + g)).round().max(1.0);
            let k = perimeter / (n * (d + g));
            ring(layer, l, t, r, b, s, Some((d * k, g * k)));
        }
        LineStyle::Dotted => {
            let n = 360;
            let points: Vec<(f32, f32)> = (0..=n)
                .map(|i| {
                    let u = std::f32::consts::TAU * i as f32 / n as f32;
                    ((l + r) / 2.0 + a * u.cos(), (t + b) / 2.0 + c * u.sin())
                })
                .collect();
            dots(layer, &[points], stroke, true);
        }
    }
}

fn draw_line(layer: &mut Pixmap, stroke: f32, style: LineStyle) {
    let (w, h) = (layer.width() as f32, layer.height() as f32);
    let horizontal = w >= h;
    let (long, cross) = if horizontal { (w, h) } else { (h, w) };
    let s = stroke.round().max(1.0);
    // Along the line, then across it.
    let bar = |layer: &mut Pixmap, a: f32, b: f32, c0: f32, c1: f32| {
        if horizontal { fill_box(layer, a, c0, b, c1) } else { fill_box(layer, c0, a, c1, b) }
    };
    let mid = cross / 2.0;
    match style {
        LineStyle::Solid => bar(layer, 0.0, long, mid - s / 2.0, mid + s / 2.0),
        LineStyle::Double => {
            bar(layer, 0.0, long, mid - 1.5 * s, mid - 0.5 * s);
            bar(layer, 0.0, long, mid + 0.5 * s, mid + 1.5 * s);
        }
        LineStyle::Dashed => {
            for (off, len) in dashes(long, s) {
                bar(layer, off, off + len, mid - s / 2.0, mid + s / 2.0);
            }
        }
        LineStyle::Dotted => {
            let (a, b) = if horizontal { ((s / 2.0, mid), (long - s / 2.0, mid)) } else { ((mid, s / 2.0), (mid, long - s / 2.0)) };
            dots(layer, &[vec![a, b]], s, false);
        }
    }
}

/// Fit the picture into the box keeping its aspect, then reduce it to 1 bit: a threshold
/// for line art, dithering for photos; `Auto` decides by the picture.
fn draw_image(layer: &mut Pixmap, img: &image::DynamicImage, mode: ImageMode, invert: bool) {
    let (w, h) = (layer.width(), layer.height());
    let scaled = img.resize(w, h, image::imageops::FilterType::CatmullRom).to_rgba8();
    let (sw, sh) = scaled.dimensions();
    let mut gray: Vec<f32> = scaled
        .pixels()
        .map(|p| {
            let a = p[3] as f32 / 255.0;
            luma(p[0], p[1], p[2]) * a + 255.0 * (1.0 - a)
        })
        .collect();
    // Line art (stamps, codes, text) has few mid-greys, only on smoothed edges. Dithering
    // would fray those edges, so it gets a clean threshold; photos are dithered.
    let mid = gray.iter().filter(|g| (64.0..192.0).contains(*g)).count();
    let line_art = match mode {
        ImageMode::Auto => mid * 8 < gray.len(),
        ImageMode::Line => true,
        ImageMode::Photo => false,
    };
    if invert {
        gray.iter_mut().for_each(|g| *g = 255.0 - *g);
    }
    let (x0, y0) = ((w - sw) / 2, (h - sh) / 2);
    let pixels = layer.pixels_mut();
    for y in 0..sh {
        for x in 0..sw {
            let i = (y * sw + x) as usize;
            let new = if gray[i] < 128.0 { 0.0 } else { 255.0 };
            let err = if line_art { 0.0 } else { gray[i] - new };
            for (dx, dy, f) in [(1i64, 0i64, 7.0), (-1, 1, 3.0), (0, 1, 5.0), (1, 1, 1.0)] {
                let (nx, ny) = (x as i64 + dx, y as i64 + dy);
                if nx >= 0 && nx < sw as i64 && ny < sh as i64 {
                    gray[(ny as u32 * sw + nx as u32) as usize] += err * f / 16.0;
                }
            }
            if new == 0.0 {
                if let Some(black) = PremultipliedColorU8::from_rgba(0, 0, 0, 255) {
                    pixels[((y + y0) * w + x + x0) as usize] = black;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Symbology;

    fn renderer() -> Renderer {
        Renderer::new(std::env::temp_dir())
    }

    fn black_bounds(b: &Bitmap) -> (u32, u32, u32, u32) {
        let (mut l, mut t, mut r, mut btm) = (b.width, b.height, 0, 0);
        for (i, p) in b.pixels.iter().enumerate() {
            if *p == 0 {
                let (x, y) = (i as u32 % b.width, i as u32 / b.width);
                (l, t, r, btm) = (l.min(x), t.min(y), r.max(x), btm.max(y));
            }
        }
        (l, t, r, btm)
    }

    #[test]
    fn die_cut_has_printer_dot_size_and_centred_ink() {
        let b = renderer().render(&Label::text("29x90", "Apfelmus").unwrap()).unwrap();
        assert_eq!((b.width, b.height), (991, 306));
        let (l, t, r, btm) = black_bounds(&b);
        assert!(r - l > 700, "auto-fit should fill the width, got {}", r - l);
        assert!(btm - t > 120);
        let off = (l as i32) - (b.width as i32 - 1 - r as i32);
        assert!(off.abs() < 40, "not centred: {off}");
    }

    #[test]
    fn continuous_tape_grows_with_text() {
        let mut r = renderer();
        let band = crate::model::Format { orientation: Orientation::Landscape, length: None, flag: None, fold: Default::default() };
        let short = r.render(&Label::text_in("62", band, "Ab").unwrap()).unwrap();
        let long = r.render(&Label::text_in("62", band, "Ein sehr viel längerer Text").unwrap()).unwrap();
        assert!(long.width > 2 * short.width);
        assert_eq!(short.height, long.height);
    }

    #[test]
    fn broken_dfont_is_ignored() {
        assert!(dfont_sfnts(&[0xff; 64]).is_none());
        assert!(dfont_sfnts(b"x").is_none());
    }

    #[test]
    fn short_word_on_wide_tape_stays_short() {
        let b = renderer().render(&Label::text("62", "Apfelmus").unwrap()).unwrap();
        assert!(b.width < 1500, "{} dots", b.width);
    }

    #[test]
    fn labels_cannot_read_files_outside_the_library() {
        for file in ["/etc/hosts", "../secret.png", "a/../../b.png", ".."] {
            let mut label = Label::text("29x90", "x").unwrap();
            label.objects[0].kind = Kind::image(file.into());
            let error = renderer().render(&label).err().expect(file);
            assert!(error.to_string().contains("nicht in der Bibliothek"), "{file}: {error}");
        }
    }

    #[test]
    fn line_art_gets_clean_edges_and_photos_are_dithered() {
        let ink = |img: image::GrayImage| {
            let mut layer = Pixmap::new(40, 40).unwrap();
            draw_image(&mut layer, &image::DynamicImage::ImageLuma8(img), ImageMode::Auto, false);
            layer.pixels().iter().filter(|p| p.alpha() > 0).count()
        };
        // Black left half with one column of smoothed edge: the light edge stays white.
        let art = image::GrayImage::from_fn(40, 40, |x, _| image::Luma([if x < 20 { 0 } else if x == 20 { 150 } else { 255 }]));
        assert_eq!(ink(art), 20 * 40);
        // Even mid-grey becomes a pattern of about half the dots.
        let photo = image::GrayImage::from_pixel(40, 40, image::Luma([128]));
        assert!((600..1000).contains(&ink(photo)));
    }

    #[test]
    fn image_mode_and_invert_decide_how_a_picture_turns_black_and_white() {
        let drawn = |img: &image::GrayImage, mode, invert| {
            let mut layer = Pixmap::new(40, 40).unwrap();
            draw_image(&mut layer, &image::DynamicImage::ImageLuma8(img.clone()), mode, invert);
            layer.pixels().iter().map(|p| p.alpha() > 0).collect::<Vec<_>>()
        };
        let count = |v: &[bool]| v.iter().filter(|b| **b).count();
        // Light grey is "line art" to Auto (nothing printed); as a photo it is dithered to about 21 % ink.
        let light = image::GrayImage::from_pixel(40, 40, image::Luma([200]));
        assert_eq!(count(&drawn(&light, ImageMode::Auto, false)), 0);
        assert_eq!(count(&drawn(&light, ImageMode::Line, false)), 0);
        let photo = count(&drawn(&light, ImageMode::Photo, false));
        assert!((250..450).contains(&photo), "{photo}");
        // Mid grey: Auto dithers it, Line cuts it hard (100 is black, 160 white).
        let dark = image::GrayImage::from_pixel(40, 40, image::Luma([100]));
        assert_eq!(count(&drawn(&dark, ImageMode::Line, false)), 1600);
        let mid = count(&drawn(&dark, ImageMode::Auto, false));
        assert!(mid > 600 && mid < 1200, "dithered: {mid}");
        assert_eq!(count(&drawn(&image::GrayImage::from_pixel(40, 40, image::Luma([160])), ImageMode::Line, false)), 0);
        // Invert swaps black and white, also for pictures drawn as a threshold.
        let art = image::GrayImage::from_fn(40, 40, |x, _| image::Luma([if x < 20 { 0 } else { 255 }]));
        let (plain, inv) = (drawn(&art, ImageMode::Auto, false), drawn(&art, ImageMode::Auto, true));
        assert!(plain.iter().zip(&inv).all(|(a, b)| a != b));
        assert!(plain[0] && !plain[39] && !inv[0] && inv[39]);
        assert_eq!(count(&drawn(&art, ImageMode::Line, true)), 800);
    }

    #[test]
    fn a_stored_image_renders_with_its_mode() {
        let dir = std::env::temp_dir().join(format!("ol-img-mode-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        image::GrayImage::from_pixel(20, 20, image::Luma([200])).save(dir.join("hell.png")).unwrap();
        let render = |kind: Kind| {
            let mut label = Label::text("29x90", "x").unwrap();
            label.objects = vec![Object { x: 0.0, y: 0.0, w: 40.0, h: 40.0, rotation: 0.0, kind }];
            ink(&Renderer::new(&dir).render(&label).unwrap())
        };
        let mode = |mode, invert| Kind::Image { file: "hell.png".into(), mode, invert };
        assert_eq!(render(mode(ImageMode::Auto, false)), 0);
        assert!(render(mode(ImageMode::Photo, false)) > 1000);
        assert!(render(mode(ImageMode::Auto, true)) > 10_000, "inverted white paper is black");
        std::fs::remove_dir_all(dir).unwrap();
    }

    fn px(b: &Bitmap, x: u32, y: u32) -> bool {
        b.pixels[(y * b.width + x) as usize] == 0
    }

    /// Number of black runs along a row or column.
    fn runs(b: &Bitmap, horizontal: bool, at: u32, from: u32, to: u32) -> usize {
        let mut n = 0;
        let mut prev = false;
        for i in from..to {
            let now = if horizontal { px(b, i, at) } else { px(b, at, i) };
            n += (now && !prev) as usize;
            prev = now;
        }
        n
    }

    fn one(kind: Kind, x: f32, y: f32, w: f32, h: f32) -> Bitmap {
        let mut label = Label::text("29x90", "x").unwrap();
        label.objects = vec![Object { x, y, w, h, rotation: 0.0, kind }];
        renderer().render(&label).unwrap()
    }

    fn rect(stroke: f32, radius: f32, style: LineStyle, fill: bool) -> Kind {
        Kind::Rect { stroke, radius, style, fill, shape: Shape::Rect }
    }

    fn ink(b: &Bitmap) -> usize {
        b.pixels.iter().filter(|p| **p == 0).count()
    }

    #[test]
    fn rect_styles_differ_along_the_edge() {
        // Frame 200 x 60 pt at (10, 4): 833 x 250 px from (42, 17).
        let (x0, x1, y0) = (42, 42 + 833, 17);
        let solid = one(rect(1.5, 0.0, LineStyle::Solid, false), 10.0, 4.0, 200.0, 60.0);
        assert_eq!(runs(&solid, true, y0 + 2, x0, x1), 1);
        assert!(!px(&solid, 400, 100), "outline only");
        let dashed = one(rect(1.5, 0.0, LineStyle::Dashed, false), 10.0, 4.0, 200.0, 60.0);
        let n = runs(&dashed, true, y0 + 2, x0, x1);
        assert!((10..60).contains(&n), "dashes {n}");
        assert!(px(&dashed, x0 + 2, y0 + 2) && px(&dashed, x1 - 3, y0 + 2), "corners are closed");
        assert!(px(&dashed, x0 + 2, 17 + 250 - 3) && px(&dashed, x1 - 3, 17 + 250 - 3));
        let dotted = one(rect(1.5, 0.0, LineStyle::Dotted, false), 10.0, 4.0, 200.0, 60.0);
        let d = runs(&dotted, true, y0 + 3, x0, x1);
        assert!(d > n, "dots {d} vs dashes {n}");
        assert!(ink(&dotted) < ink(&solid) && ink(&dashed) < ink(&solid));
        // Rounded dashed frame: gaps remain, corners are drawn.
        let round = one(rect(1.5, 8.0, LineStyle::Dashed, false), 10.0, 4.0, 200.0, 60.0);
        assert!(runs(&round, true, y0 + 2, x0 + 40, x1 - 40) >= 8);
        assert!(ink(&round) > 0);
    }

    #[test]
    fn double_frame_has_two_lines_and_fill_is_solid() {
        let double = one(rect(1.5, 6.0, LineStyle::Double, false), 10.0, 4.0, 200.0, 60.0);
        assert_eq!(runs(&double, false, 400, 17, 17 + 250), 4, "two lines at top and bottom");
        let solid = one(rect(1.5, 6.0, LineStyle::Solid, false), 10.0, 4.0, 200.0, 60.0);
        assert_eq!(runs(&solid, false, 400, 17, 17 + 250), 2);
        // Total thickness about three strokes (6 px each).
        let first = (17..40).take_while(|y| !px(&double, 400, *y)).count();
        let thick = (17 + first as u32..60).take_while(|y| px(&double, 400, *y) || *y < 17 + first as u32 + 20).filter(|y| px(&double, 400, *y)).count();
        assert!(thick >= 10 && thick <= 14, "{thick}");
        let filled = one(rect(1.5, 6.0, LineStyle::Solid, true), 10.0, 4.0, 200.0, 60.0);
        assert!(px(&filled, 400, 140) && px(&filled, 60, 40));
        assert!(!px(&filled, 42, 17), "rounded corner stays white");
        assert!(ink(&filled) > 5 * ink(&solid));
    }

    fn ellipse(style: LineStyle, fill: bool) -> Kind {
        Kind::Rect { stroke: 1.5, radius: 9.0, style, fill, shape: Shape::Ellipse }
    }

    #[test]
    fn ellipse_is_an_outline_a_disc_or_double_and_follows_the_box() {
        // Box 100 × 60 pt at (10, 4): 417 × 250 px from (42, 17), centre (250, 142).
        let solid = one(ellipse(LineStyle::Solid, false), 10.0, 4.0, 100.0, 60.0);
        assert_eq!(runs(&solid, true, 142, 42, 460), 2, "left and right edge");
        assert_eq!(runs(&solid, false, 250, 17, 267), 2, "top and bottom edge");
        assert!(!px(&solid, 42 + 2, 17 + 2) && !px(&solid, 250, 142), "corner and inside stay white");
        let (l, t, r, b) = black_bounds(&solid);
        assert!((l as i32 - 42).abs() <= 1 && (r as i32 - 458).abs() <= 1 && (t as i32 - 17).abs() <= 1 && (b as i32 - 266).abs() <= 1, "{l} {t} {r} {b}");
        // Edge thickness is the stroke: 1.5 pt = 6 px.
        let thick = (42..120).filter(|x| px(&solid, *x, 142)).count();
        assert!((5..=7).contains(&thick), "{thick}");
        let disc = one(ellipse(LineStyle::Solid, true), 10.0, 4.0, 100.0, 60.0);
        assert!(px(&disc, 250, 142) && px(&disc, 60, 142) && !px(&disc, 42, 17));
        let share = ink(&disc) as f32 / (417.0 * 250.0);
        assert!((share - std::f32::consts::FRAC_PI_4).abs() < 0.02, "{share}");
        let double = one(ellipse(LineStyle::Double, false), 10.0, 4.0, 100.0, 60.0);
        assert_eq!(runs(&double, true, 142, 42, 460), 4, "two lines on each side");
        assert_eq!(runs(&double, false, 250, 17, 267), 4);
        let dashed = one(ellipse(LineStyle::Dashed, false), 10.0, 4.0, 100.0, 60.0);
        let dotted = one(ellipse(LineStyle::Dotted, false), 10.0, 4.0, 100.0, 60.0);
        assert!(ink(&dashed) < ink(&solid) && ink(&dotted) < ink(&dashed), "{} {} {}", ink(&solid), ink(&dashed), ink(&dotted));
        // Dashes and dots spread all the way round: every quarter of the outline has ink.
        for bm in [&dashed, &dotted] {
            for (x0, x1, y0, y1) in [(42, 250, 17, 142), (250, 459, 17, 142), (42, 250, 142, 267), (250, 459, 142, 267)] {
                let n = (y0..y1).flat_map(|y| (x0..x1).map(move |x| (x, y))).filter(|(x, y)| px(bm, *x, *y)).count();
                assert!(n > 300, "{n}");
            }
        }
        let gaps = |bm: &Bitmap| (0..360).filter(|i| {
            let u = std::f32::consts::TAU * *i as f32 / 360.0;
            !px(bm, (250.0 + 206.0 * u.cos()) as u32, (142.0 + 123.0 * u.sin()) as u32)
        }).count();
        assert!(gaps(&dashed) > 40 && gaps(&dotted) > 40, "{} {}", gaps(&dashed), gaps(&dotted));
        // A circle stays round and the radius is ignored.
        let circle = one(ellipse(LineStyle::Solid, true), 10.0, 4.0, 40.0, 40.0);
        let (l, t, r, b) = black_bounds(&circle);
        assert!(((r - l) as i32 - (b - t) as i32).abs() <= 1);
    }

    #[test]
    fn line_follows_the_longer_axis_and_is_centred() {
        // 100 x 20 pt box at (10, 10): 417 x 83 px from (42, 42); the line is 6 px thick at y 83.
        let h = one(Kind::Line { stroke: 1.5, style: LineStyle::Solid }, 10.0, 10.0, 100.0, 20.0);
        let (l, t, r, b) = black_bounds(&h);
        assert_eq!((l, r), (42, 42 + 416));
        assert!((5..=7).contains(&(b - t + 1)), "{}", b - t + 1);
        assert!(((t + b) as i32 - 2 * 83).abs() <= 2, "{t} {b}");
        let v = one(Kind::Line { stroke: 1.5, style: LineStyle::Solid }, 10.0, 10.0, 20.0, 60.0);
        let (l, t, r, b) = black_bounds(&v);
        assert!((t as i32 - 42).abs() <= 1 && ((b - t + 1) as i32 - 250).abs() <= 1, "{t} {b}");
        assert!((5..=7).contains(&(r - l + 1)) && ((l + r) as i32 - 2 * 83).abs() <= 2);
        let dashed = one(Kind::Line { stroke: 1.5, style: LineStyle::Dashed }, 10.0, 10.0, 100.0, 20.0);
        let n = runs(&dashed, true, 83, 42, 460);
        assert!(n >= 8, "{n}");
        let dotted = one(Kind::Line { stroke: 1.5, style: LineStyle::Dotted }, 10.0, 10.0, 100.0, 20.0);
        assert!(runs(&dotted, true, 83, 42, 460) > n);
        let double = one(Kind::Line { stroke: 1.5, style: LineStyle::Double }, 10.0, 10.0, 100.0, 20.0);
        assert_eq!(runs(&double, false, 200, 42, 125), 2);
        let (_, t, _, b) = black_bounds(&double);
        assert!((16..=20).contains(&(b - t + 1)), "three strokes thick: {}", b - t + 1);
    }

    #[test]
    fn inverted_text_is_white_on_black_and_underline_adds_ink() {
        let text = |invert, underline| Kind::Text {
            text: "Sekt".into(),
            font: "Helvetica".into(),
            bold: true,
            italic: false,
            size: 24.0,
            auto_fit: true,
            align: Align::Center,
            invert,
            underline,
            valign: VAlign::Middle,
            line_spacing: 1.0,
            spacing: 0.0,
        };
        let plain = one(text(false, false), 10.0, 10.0, 200.0, 50.0);
        let inv = one(text(true, false), 10.0, 10.0, 200.0, 50.0);
        // Box 833 x 208 px from (42, 42); corner is rounded, the margin just inside is black.
        assert!(!px(&inv, 42, 42) && px(&inv, 42 + 6, 42 + 60) && px(&inv, 42 + 100, 42 + 5));
        assert!(ink(&inv) > 3 * ink(&plain), "mostly black box");
        // White glyphs inside: both colours in the middle band.
        let mid_white = (200..700).filter(|x| !px(&inv, *x, 146)).count();
        assert!(mid_white > 20 && mid_white < 480, "{mid_white}");
        let (l, t, r, b) = black_bounds(&inv);
        assert!(l >= 42 && t >= 42 && r <= 42 + 833 && b <= 42 + 208);
        let under = one(text(false, true), 10.0, 10.0, 200.0, 50.0);
        assert!(ink(&under) > ink(&plain) + 300);
        // The underline is a horizontal bar below the letters.
        let (_, _, _, bp) = black_bounds(&plain);
        let (_, _, _, bu) = black_bounds(&under);
        assert!(bu >= bp);
        let wide_rows = (0..under.height).filter(|y| runs(&under, true, *y, 0, under.width) == 1 && (0..under.width).filter(|x| px(&under, *x, *y)).count() > 300).count();
        assert!(wide_rows >= 3, "{wide_rows}");
    }

    #[test]
    fn old_labels_render_exactly_as_before() {
        let old = r#"{"media":"29x90","objects":[{"type":"rect","x":1,"y":1,"w":100,"h":40,"stroke":2,"radius":6},
            {"type":"text","x":10,"y":8,"w":80,"h":20,"text":"Mus","bold":true}]}"#;
        let a = renderer().render(&serde_json::from_str(old).unwrap()).unwrap();
        let spelled = old.replace(r#""radius":6"#, r#""radius":6,"style":"solid","fill":false"#).replace(r#""bold":true"#, r#""bold":true,"invert":false,"underline":false"#);
        let b = renderer().render(&serde_json::from_str(&spelled).unwrap()).unwrap();
        assert!(a.pixels == b.pixels && ink(&a) > 0);
        // The text layout options spelled out with their defaults change nothing either.
        let layout = spelled.replace(r#""underline":false"#, r#""underline":false,"valign":"middle","line_spacing":1.0,"spacing":0.0"#);
        assert!(layout != spelled);
        let c = renderer().render(&serde_json::from_str(&layout).unwrap()).unwrap();
        assert!(a.pixels == c.pixels);
    }

    fn text_with(text: &str, size: f32, auto_fit: bool, valign: VAlign, line_spacing: f32, spacing: f32) -> Kind {
        Kind::Text { text: text.into(), font: "Helvetica".into(), bold: true, italic: false, size, auto_fit, align: Align::Left, invert: false, underline: false, valign, line_spacing, spacing }
    }

    #[test]
    fn text_sits_top_middle_or_bottom_of_its_box() {
        // Box 100 × 60 pt at (10, 10): 417 × 250 px from (42, 42); one line of 14 pt text.
        let at = |v| black_bounds(&one(text_with("Hxe", 14.0, false, v, 1.0, 0.0), 10.0, 10.0, 100.0, 60.0));
        let (top, mid, bottom) = (at(VAlign::Top), at(VAlign::Middle), at(VAlign::Bottom));
        assert!(top.1 < mid.1 && mid.1 < bottom.1, "{top:?} {mid:?} {bottom:?}");
        assert!(top.1 - 42 < 20 && 42 + 250 - bottom.3 < 30, "flush with the box edges");
        assert_eq!(top.3 - top.1, bottom.3 - bottom.1);
        // The middle is where text always was: centred as a block.
        assert!((2 * mid.1 as i32 - (top.1 + bottom.1) as i32).abs() <= 2, "{top:?} {mid:?} {bottom:?}");
        // With auto_fit a text limited by width leaves room, which top and bottom use.
        let fit = |v| black_bounds(&one(text_with("Hi", 24.0, true, v, 1.0, 0.0), 10.0, 10.0, 60.0, 100.0));
        assert!(fit(VAlign::Top).1 < fit(VAlign::Middle).1 && fit(VAlign::Middle).1 < fit(VAlign::Bottom).1);
    }

    #[test]
    fn line_and_letter_spacing_change_the_text_as_asked() {
        let height = |f: f32| {
            let b = black_bounds(&one(text_with("Hx\nHx", 12.0, false, VAlign::Top, f, 0.0), 10.0, 10.0, 100.0, 90.0));
            b.3 - b.1
        };
        let (tight, normal, loose) = (height(0.7), height(1.0), height(1.6));
        assert!(tight < normal && normal < loose, "{tight} {normal} {loose}");
        // 12 pt = 50 px; the second line moves by 0.6 × 1.18 × 50 px.
        assert!((loose as i32 - normal as i32 - 35).abs() <= 3, "{normal} -> {loose}");
        let width = |s: f32| {
            let b = black_bounds(&one(text_with("Hallo", 12.0, false, VAlign::Top, 1.0, s), 10.0, 10.0, 100.0, 30.0));
            b.2 - b.0
        };
        let (narrow, plain, wide) = (width(-1.0), width(0.0), width(5.0));
        assert!(narrow < plain && plain < wide, "{narrow} {plain} {wide}");
        // 5 pt = 21 px between five letters: four gaps.
        assert!((wide as i32 - plain as i32 - 4 * 21).abs() <= 6, "{plain} -> {wide}");
        // Auto-fit still keeps the spaced text inside its box, and a larger gap makes it smaller.
        let fitted = |s: f32| {
            let b = one(text_with("Sekt", 24.0, true, VAlign::Middle, 1.0, s), 10.0, 10.0, 60.0, 40.0);
            let (l, t, r, bt) = black_bounds(&b);
            assert!(l >= 42 && r <= 42 + 250 && t >= 42 && bt <= 42 + 167, "inside the box: {l} {r} {t} {bt}");
            bt - t
        };
        assert!(fitted(8.0) < fitted(0.0));
        // Spaced, multi-line, right-aligned and underlined text still draws.
        let mut kind = text_with("Ab\nCd", 12.0, true, VAlign::Bottom, 1.5, 2.0);
        if let Kind::Text { align, underline, .. } = &mut kind {
            (*align, *underline) = (Align::Right, true);
        }
        assert!(ink(&one(kind, 10.0, 10.0, 100.0, 50.0)) > 0);
    }

    #[test]
    fn codes_render_crisp_and_bad_data_is_an_error_not_a_panic() {
        // 60 × 60 pt at (10, 4): 250 dots, version 2 QR (25 modules) + 8 quiet = 7 dots per module.
        let qr = one(Kind::Code { data: "https://example.org".into(), symbology: Symbology::Qr }, 10.0, 4.0, 60.0, 60.0);
        let (l, t, r, b) = black_bounds(&qr);
        assert_eq!((r - l + 1, b - t + 1), (175, 175));
        assert_eq!(((l - 42) as i32 - (250 - 175) / 2).abs(), 0);
        // Every black run in every row is a multiple of the module size.
        for y in t..=b {
            let (mut run, mut prev) = (0, false);
            for x in l..=r + 1 {
                let now = x <= r && px(&qr, x, y);
                if now { run += 1 } else if prev { assert_eq!(run % 7, 0, "row {y}"); run = 0 }
                prev = now;
            }
        }
        // A barcode fills its height.
        let bar = one(Kind::Code { data: "4006381333931".into(), symbology: Symbology::Ean13 }, 10.0, 4.0, 150.0, 30.0);
        let (_, t, _, b) = black_bounds(&bar);
        assert_eq!((t, b), (17, 17 + 125 - 1));
        let mut label = Label::text("29x90", "x").unwrap();
        for (data, symbology) in [("12345", Symbology::Ean13), ("Größe", Symbology::Code128), ("", Symbology::Qr)] {
            label.objects[0].kind = Kind::Code { data: data.into(), symbology };
            assert!(renderer().render(&label).is_err(), "{data}");
        }
    }

    #[test]
    fn a_family_without_a_regular_cut_is_still_used() {
        let mut r = renderer();
        // Only where the fonts are installed (macOS): Futura has no regular, DIN Condensed only a condensed bold.
        for family in ["Futura", "DIN Condensed", "Arial Black"] {
            if !r.has_font(family) {
                continue;
            }
            for (bold, italic) in [(false, false), (true, true)] {
                let buffer = r.layout(&TextSpec { text: "Hamburg", font: family, bold, italic, line: 1.0, track: 0.0 }, 40.0);
                let used: Vec<String> = buffer.layout_runs().flat_map(|run| run.glyphs.iter().map(|g| g.font_id).collect::<Vec<_>>()).filter_map(|id| r.fonts.db().face(id).map(|f| f.families[0].0.clone())).collect();
                assert!(!used.is_empty() && used.iter().all(|u| u == family), "{family} bold={bold} italic={italic}: {used:?}");
            }
            let sample = r.font_sample(family, 52);
            assert!(sample.height == 52 && sample.pixels.contains(&0));
        }
        assert!(!r.families().iter().any(|f| f == "GB18030 Bitmap"));
    }

    #[test]
    fn portrait_swaps_canvas() {
        let mut label = Label::text("29x90", "x").unwrap();
        label.orientation = Orientation::Portrait;
        label.objects[0].w = 73.0;
        label.objects[0].h = 200.0;
        let b = renderer().render(&label).unwrap();
        assert_eq!((b.width, b.height), (306, 991));
    }

    #[test]
    fn a_flag_is_both_halves_with_the_wrap_between_and_a_strip_turns_the_second() {
        use crate::model::Format;
        // 10 mm rod: 31.4 mm of blank tape, 371 dots.
        let rod = 28.35;
        for orientation in [Orientation::Landscape, Orientation::Portrait] {
            let fold = if orientation == Orientation::Landscape { crate::model::Fold::Vertical } else { crate::model::Fold::Horizontal };
            let mut label = Label::text_in("62", Format { orientation, length: Some(100.0), flag: Some(rod), fold }, "Ab").unwrap();
            let whole = renderer().render_print(&label).unwrap();
            label.flag = None;
            let half = renderer().render(&label).unwrap();
            assert_eq!(renderer().render_print(&label).unwrap().pixels, half.pixels, "no flag, no change");
            let (w, h, gap) = (half.width, half.height, 371);
            let at = |x: u32, y: u32| whole.pixels[(y * whole.width + x) as usize];
            let of = |x: u32, y: u32| half.pixels[(y * half.width + x) as usize];
            if orientation == Orientation::Landscape {
                assert_eq!((whole.width, whole.height), (2 * w + gap, h));
                for (x, y) in (0..w).step_by(7).flat_map(|x| (0..h).step_by(7).map(move |y| (x, y))) {
                    assert_eq!((at(x, y), at(w + gap + x, y)), (of(x, y), of(x, y)), "side by side, both upright");
                }
                assert!((w..w + gap).all(|x| (0..h).all(|y| at(x, y) == 255)), "the wrap is blank");
            } else {
                assert_eq!((whole.width, whole.height), (w, 2 * h + gap));
                for (x, y) in (0..w).step_by(7).flat_map(|x| (0..h).step_by(7).map(move |y| (x, y))) {
                    assert_eq!((at(x, y), at(w - 1 - x, 2 * h + gap - 1 - y)), (of(x, y), of(x, y)), "the second half is upside down");
                }
                assert!((h..h + gap).all(|y| (0..w).all(|x| at(x, y) == 255)), "the wrap is blank");
            }
            assert!(half.pixels.contains(&0));
        }
        // Die-cut labels cannot make a flag, and a rod has a sane thickness.
        let mut die_cut = Label::text("29x90", "x").unwrap();
        die_cut.flag = Some(17.0);
        assert!(die_cut.validate().unwrap_err().to_string().contains("Endlosrollen"));
        let mut thick = Label::text("62", "x").unwrap();
        thick.flag = Some(500.0);
        assert!(thick.validate().unwrap_err().to_string().contains("Stabdicke"));
        // Old labels have no flag and a plain label does not write one.
        assert!(!serde_json::to_string(&Label::text("62", "x").unwrap()).unwrap().contains("flag"));
        thick.flag = Some(17.0);
        assert_eq!(thick.printed_long(100.0), 100.0, "side by side on a strip needs no more tape");
        thick.fold = crate::model::Fold::Horizontal;
        let back: Label = serde_json::from_str(&serde_json::to_string(&thick).unwrap()).unwrap();
        assert_eq!((back.flag, back.printed_long(100.0).round()), (Some(17.0), 253.0));
    }
}

