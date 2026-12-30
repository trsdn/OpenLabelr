//! One window: type what the label is for, pick a finished suggestion or edit it,
//! press Enter. Templates left, print settings right.

use crate::menu::Command;
use crate::edit::{self, Corner, EditKey, Guide, History, KeyAction, Targets};
use crate::{code, history};
use crate::library::Library;
use crate::model::{media, today, Fold, DEFAULT_ROD_PT, Align, Format, ImageMode, Kind, Label, LineStyle, Media, Object, Orientation, Shape, Symbology, VAlign, MEDIA, MIN_TAPE_PT, PX_PER_PT};
use crate::ops;
use crate::print::Cut;
use crate::render::{Bitmap, Renderer};
use crate::settings::{self, Settings};
use crate::{suggest, symbols};
use eframe::egui::{self, Key, KeyboardShortcut, Modifiers};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// Pause after the last keystroke before the AI is asked.
const AI_DELAY: Duration = Duration::from_millis(900);
const APPLE_DELAY: Duration = Duration::from_millis(400);
const INPUT_ID: &str = "what";
/// Time to change one's mind between Enter and the printer starting.
const PRINT_DELAY: Duration = Duration::from_secs(2);
/// How long a success message stays.
const NOTICE_TTL: Duration = Duration::from_secs(4);
const PRINTER_POLL: Duration = Duration::from_secs(3);
/// Typing, or nudging with the keys, within this time of the last change stays one undo step.
const EDIT_PAUSE: Duration = Duration::from_secs(1);
const UNDO_STEPS: usize = 100;
const LABEL_TEXT: &str = "label-text";
const CODE_DATA: &str = "code-data";
const CANVAS_ID: &str = "canvas";
/// Screen pixels within which an edge snaps, and within which a corner handle is grabbed.
const SNAP_PX: f32 = 6.0;
const HANDLE_PX: f32 = 10.0;
const GUIDE: egui::Color32 = egui::Color32::from_rgb(235, 60, 140);
/// Room kept for the status strip, so nothing above it moves when it fills.
/// Template column: every cell is this high, and the hover picture this wide.
const THUMB_HEIGHT: f32 = 52.0;
const CAPTION_HEIGHT: f32 = 18.0;
const PREVIEW_WIDTH: f32 = 420.0;
const STATUS_HEIGHT: f32 = 44.0;
const TILE: egui::Vec2 = egui::vec2(200.0, 76.0);
const BLUE: egui::Color32 = egui::Color32::from_rgb(0, 122, 255);
const RED: egui::Color32 = egui::Color32::from_rgb(220, 60, 50);
const GREEN: egui::Color32 = egui::Color32::from_rgb(40, 170, 80);
const ORANGE: egui::Color32 = egui::Color32::from_rgb(235, 130, 20);
/// A single label on endless tape longer than this (mm) gets a warning before printing.
const LONG_LABEL_MM: f32 = 100.0;

pub fn run(start: Option<String>) -> anyhow::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([1180.0, 760.0]).with_min_inner_size([930.0, 560.0]),
        ..Default::default()
    };
    eframe::run_native("OpenLabelr", options, Box::new(move |cc| {
        // Follow the macOS appearance (this is egui's default; stated so it stays so).
        cc.egui_ctx.set_theme(egui::ThemePreference::System);
        // The title bar follows it too (winit would, unless a theme was forced).
        cc.egui_ctx.send_viewport_cmd(egui::ViewportCommand::SetTheme(egui::SystemTheme::SystemDefault));
        let mut app = App::new();
        let ctx = cc.egui_ctx.clone();
        // Without the menu bar the keyboard shortcuts still work.
        app.menu = crate::menu::install(move || ctx.request_repaint()).map_err(|e| eprintln!("Menüleiste: {e}")).ok();
        if let Some(text) = start {
            app.input = text;
            app.input_changed();
        }
        Ok(Box::new(app))
    }))
        .map_err(|e| anyhow::anyhow!("Fenster konnte nicht geöffnet werden: {e}"))
}

type Printer = fn(&mut Renderer, &Label, u32, Cut) -> anyhow::Result<String>;

/// Order of the suggestion sources in the grid.
const TEMPLATE: u8 = 0;
const LAYOUT: u8 = 1;
const APPLE: u8 = 2;
const AI: u8 = 3;

/// A suggestion with its picture. `source` names it and stays the same while typing.
struct Tile {
    source: String,
    rank: u8,
    label: Label,
    picture: Option<egui::TextureHandle>,
}

impl Tile {
    fn new(source: String, rank: u8, label: Label) -> Self {
        Tile { source, rank, label, picture: None }
    }
}

/// A place in the grid: a finished tile, or room kept for answers still on their way.
enum Slot {
    Tile(usize),
    Pending(&'static str),
}

/// Where the app stands with an update.
#[derive(Clone, PartialEq)]
enum Update {
    Idle,
    /// Looking; `true` when the user asked, who then always gets an answer.
    Checking(bool),
    UpToDate,
    Available(crate::update::Available),
    Installing(crate::update::Available),
    Failed(String),
}

enum UpdateNews {
    Checked(anyhow::Result<Option<crate::update::Available>>),
    Installed(anyhow::Result<()>),
}

struct Notice {
    text: String,
    /// Raw reason, shown on hover.
    detail: Option<String>,
    error: bool,
    at: Instant,
}

#[derive(Clone, Copy, PartialEq)]
enum Tab {
    Templates,
    History,
}

/// What the print thread reports when it is done.
struct Printed {
    done: usize,
    total: usize,
    copies: u32,
    error: Option<String>,
}

/// A print waiting out its countdown, with what the user saw when pressing Enter.
struct Armed {
    deadline: Instant,
    seen: (Label, BTreeMap<String, String>),
}

type Answer = mpsc::Receiver<anyhow::Result<Vec<Label>>>;

/// Everything an undo step brings back besides the label itself. What the pinned-draft
/// logic compares (`adopted`, `preferred`) is part of it, so undo cannot fight that logic.
#[derive(Clone)]
struct Snap {
    label: Label,
    values: BTreeMap<String, String>,
    name: String,
    selected: Option<usize>,
    adopted: Label,
    preferred: String,
}

/// A drag on the canvas: the object as it was, where the pointer went down (label points),
/// the corner being pulled (`None` moves the whole object) and what may be snapped to.
struct Grab {
    corner: Option<Corner>,
    start: egui::Rect,
    origin: egui::Pos2,
    targets: Targets,
}

fn value_id(field: &str) -> egui::Id {
    egui::Id::new(("value", field))
}

fn upload(ctx: &egui::Context, name: &str, bitmap: &Bitmap) -> egui::TextureHandle {
    let image = egui::ColorImage::from_gray([bitmap.width as usize, bitmap.height as usize], &bitmap.pixels);
    ctx.load_texture(name, image, egui::TextureOptions::LINEAR)
}

fn picture(ctx: &egui::Context, renderer: &mut Renderer, label: &Label, name: &str) -> Option<egui::TextureHandle> {
    let bitmap = renderer.render(&label.filled(&BTreeMap::new(), &today())).ok()?;
    Some(upload(ctx, name, &bitmap))
}

const GRID: (usize, usize) = (64, 24);
/// Share of ink cells that may lack ink of the other picture nearby.
const ALIKE: f32 = 0.04;

/// Coarse grid of the picture: true where a cell holds any ink.
fn ink(bitmap: &Bitmap) -> Vec<bool> {
    let (w, h) = (bitmap.width as usize, bitmap.height as usize);
    let mut out = vec![false; GRID.0 * GRID.1];
    for (i, cell) in out.iter_mut().enumerate() {
        let (tx, ty) = (i % GRID.0, i / GRID.0);
        let (x0, x1) = (tx * w / GRID.0, ((tx + 1) * w / GRID.0).max(tx * w / GRID.0 + 1).min(w));
        let (y0, y1) = (ty * h / GRID.1, ((ty + 1) * h / GRID.1).max(ty * h / GRID.1 + 1).min(h));
        let sum: u32 = (y0..y1).flat_map(|y| (x0..x1).map(move |x| (x, y))).map(|(x, y)| bitmap.pixels[y * w + x] as u32).sum();
        *cell = sum < 245 * ((x1 - x0) * (y1 - y0)) as u32;
    }
    out
}

/// True when two rendered labels look almost the same: all ink of each lies within one cell
/// of ink of the other. Bold or a shifted pixel passes; a frame, a symbol or another line does not.
fn alike(a: &Bitmap, b: &Bitmap) -> bool {
    let (a, b) = (ink(a), ink(b));
    let near = |g: &[bool], i: usize| {
        let (x, y) = ((i % GRID.0) as isize, (i / GRID.0) as isize);
        (-1..=1).any(|dy| (-1..=1).any(|dx| (0..GRID.0 as isize).contains(&(x + dx)) && (0..GRID.1 as isize).contains(&(y + dy)) && g[(y + dy) as usize * GRID.0 + (x + dx) as usize]))
    };
    let stray = |from: &[bool], to: &[bool]| (0..from.len()).filter(|&i| from[i] && !near(to, i)).count();
    let total = a.iter().chain(&b).filter(|c| **c).count().max(1);
    ((stray(&a, &b) + stray(&b, &a)) as f32 / total as f32) < ALIKE
}

/// Share of the label's width/height that centres may differ by, and of an object's size that its size may differ by.
const SHIFT: f32 = 0.15;
const RESIZE: f32 = 0.35;

/// True when two labels are the same layout up to small shifts and size changes: same medium
/// and orientation, and every object has a partner of the same kind and content (text, symbol
/// code, image) nearby. Bold, font, size and alignment do not count; an extra frame, a
/// different line style, fill, underline or inverted text does.
/// `canvas` is the label's size in points.
fn structure_alike(a: &Label, b: &Label, canvas: (f32, f32)) -> bool {
    fn same_content(a: &Kind, b: &Kind) -> bool {
        match (a, b) {
            (
                Kind::Text { text: x, invert: i, underline: u, valign: va, line_spacing: la, spacing: sa, .. },
                Kind::Text { text: y, invert: j, underline: v, valign: vb, line_spacing: lb, spacing: sb, .. },
            ) => x.trim() == y.trim() && i == j && u == v && va == vb && la == lb && sa == sb,
            (Kind::Image { file: x, mode: m, invert: i }, Kind::Image { file: y, mode: n, invert: j }) => x == y && m == n && i == j,
            (Kind::Symbol { code: x, .. }, Kind::Symbol { code: y, .. }) => x == y,
            (Kind::Code { data: x, symbology: s }, Kind::Code { data: y, symbology: t }) => x == y && s == t,
            (Kind::Rect { style: x, fill: f, shape: s, .. }, Kind::Rect { style: y, fill: g, shape: t, .. }) => x == y && f == g && s == t,
            (Kind::Line { style: x, .. }, Kind::Line { style: y, .. }) => x == y,
            _ => false,
        }
    }
    let near = |p: &Object, q: &Object| {
        let (dx, dy) = ((p.x + p.w / 2.0 - q.x - q.w / 2.0).abs(), (p.y + p.h / 2.0 - q.y - q.h / 2.0).abs());
        let close = |d: f32, of: f32| d <= RESIZE * of;
        dx < SHIFT * canvas.0 && dy < SHIFT * canvas.1 && close((p.w - q.w).abs(), p.w.max(q.w)) && close((p.h - q.h).abs(), p.h.max(q.h)) && same_content(&p.kind, &q.kind)
    };
    // Few objects, so a plain search over pairings is enough.
    fn pair(a: &[Object], b: &[Object], taken: &mut Vec<bool>, near: &dyn Fn(&Object, &Object) -> bool) -> bool {
        let Some((first, rest)) = a.split_first() else { return true };
        for j in 0..b.len() {
            if !taken[j] && near(first, &b[j]) {
                taken[j] = true;
                if pair(rest, b, taken, near) {
                    return true;
                }
                taken[j] = false;
            }
        }
        false
    }
    a.media == b.media && a.orientation == b.orientation && a.objects.len() == b.objects.len() && pair(&a.objects, &b.objects, &mut vec![false; b.objects.len()], &near)
}

/// How an object is called in the object list: "Text: Sekt", "Rahmen", "Linie" …
fn object_name(o: &Object) -> String {
    match &o.kind {
        Kind::Text { text, .. } => {
            let line = text.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
            let short: String = line.chars().take(24).collect();
            format!("Text: {short}{}", if line.chars().count() > 24 { "…" } else { "" })
        }
        Kind::Rect { shape: Shape::Ellipse, .. } => "Ellipse".into(),
        Kind::Rect { .. } => "Rahmen".into(),
        Kind::Line { .. } => "Linie".into(),
        Kind::Symbol { .. } => "Symbol".into(),
        Kind::Image { .. } => "Bild".into(),
        Kind::Code { symbology, .. } => symbology_name(*symbology).into(),
    }
}

/// What the field menu of a text offers: name and placeholder, appended to the text.
const FIELDS: [(&str, &str); 6] = [
    ("Datum", "{datum}"),
    ("Datum + 30 Tage", "{datum+30}"),
    ("Uhrzeit", "{zeit}"),
    ("Laufende Nummer", "{nr}"),
    ("Jahr", "{jahr}"),
    ("Kalenderwoche", "{kw}"),
];

fn symbology_name(s: Symbology) -> &'static str {
    match s {
        Symbology::Qr => "QR-Code",
        Symbology::Code128 => "Code 128",
        Symbology::Ean13 => "EAN-13",
    }
}

/// The label as the preview draws it: a code that cannot be drawn shows as a dashed box,
/// so the error can be told at the field instead of the preview going blank.
fn drawable(label: &Label) -> Label {
    let mut label = label.clone();
    for o in &mut label.objects {
        if matches!(&o.kind, Kind::Code { data, symbology } if code::problem(data, *symbology, o.w, o.h).is_some()) {
            o.kind = Kind::rect(1.5, 0.0);
            if let Kind::Rect { style, .. } = &mut o.kind {
                *style = LineStyle::Dashed;
            }
        }
    }
    label
}

/// A horizontal line across the middle of the label.
fn new_line(canvas: (f32, f32)) -> Object {
    Object { x: 4.0, y: canvas.1 / 2.0 - 1.0, w: (canvas.0 - 8.0).max(8.0), h: 2.0, rotation: 0.0, kind: Kind::Line { stroke: 1.5, style: LineStyle::Solid } }
}

/// What the "Einfügen" buttons add.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Insert {
    Text,
    Frame,
    Line,
    Code,
    Image,
    Paste,
}

/// The tools for the selected object.
#[derive(Clone, Copy, PartialEq, Debug)]
enum ObjectAction {
    Front,
    Back,
    Duplicate,
    Delete,
}

/// Width of the right panel: room for a label column and a control column.
const PANEL_WIDTH: f32 = 330.0;
const LABEL_COL: f32 = 92.0;

/// What an inspector button draws. All of it is painted, so no font has to carry the glyphs.
#[derive(Clone, Copy, PartialEq)]
enum Icon {
    Text,
    Frame,
    Ellipse,
    Line,
    Code,
    Image,
    Symbol,
    Paste,
    Gear,
    Front,
    Back,
    Copy,
    Trash,
    Bold,
    Italic,
    Underline,
    /// Lines flush left, centred, flush right (0, 1, 2).
    Horiz(u8),
    /// Text at the top, the middle, the bottom of a box.
    Vert(u8),
    Dash(LineStyle),
    Word(&'static str),
}

fn kind_icon(kind: &Kind) -> Icon {
    match kind {
        Kind::Text { .. } => Icon::Text,
        Kind::Rect { shape: Shape::Ellipse, .. } => Icon::Ellipse,
        Kind::Rect { .. } => Icon::Frame,
        Kind::Line { .. } => Icon::Line,
        Kind::Symbol { .. } => Icon::Symbol,
        Kind::Image { .. } => Icon::Image,
        Kind::Code { .. } => Icon::Code,
    }
}

/// Paint `icon` centred in `rect`; `bg` is what overlapping shapes are covered with.
fn paint_icon(painter: &egui::Painter, rect: egui::Rect, icon: Icon, color: egui::Color32, bg: egui::Color32) {
    let b = egui::Rect::from_center_size(rect.center(), egui::vec2(14.0, 14.0));
    let p = |x: f32, y: f32| b.min + egui::vec2(x, y);
    let stroke = egui::Stroke::new(1.5, color);
    let bar = egui::Stroke::new(2.0, color);
    let r = |x: f32, y: f32, w: f32, h: f32| egui::Rect::from_min_size(p(x, y), egui::vec2(w, h));
    let line = |a: egui::Pos2, c: egui::Pos2, s: egui::Stroke| {
        painter.line_segment([a, c], s);
    };
    let outline = |rect: egui::Rect, fill: egui::Color32| {
        painter.rect(rect, 1.5, fill, stroke, egui::StrokeKind::Inside);
    };
    match icon {
        Icon::Text => {
            line(p(1.0, 2.0), p(13.0, 2.0), bar);
            line(p(7.0, 2.0), p(7.0, 13.0), bar);
        }
        Icon::Frame => outline(r(1.0, 2.0, 12.0, 10.0), egui::Color32::TRANSPARENT),
        Icon::Ellipse => {
            painter.add(egui::Shape::ellipse_stroke(b.center(), egui::vec2(6.0, 4.8), stroke));
        }
        Icon::Line => line(p(0.5, 10.0), p(13.5, 4.0), bar),
        Icon::Code => {
            for (x, y) in [(1.0, 1.0), (8.0, 1.0), (1.0, 8.0)] {
                outline(r(x, y, 5.0, 5.0), egui::Color32::TRANSPARENT);
            }
            for (x, y) in [(8.5, 8.5), (11.5, 11.5), (11.5, 8.5)] {
                painter.rect_filled(r(x, y, 2.0, 2.0), 0.0, color);
            }
        }
        Icon::Image => {
            outline(r(1.0, 2.0, 12.0, 10.0), egui::Color32::TRANSPARENT);
            painter.add(egui::Shape::line(vec![p(2.0, 11.0), p(5.5, 7.0), p(8.0, 9.5), p(10.0, 7.5), p(12.0, 10.0)], egui::Stroke::new(1.3, color)));
            painter.circle_filled(p(10.0, 4.8), 1.3, color);
        }
        Icon::Symbol => {
            let points: Vec<egui::Pos2> = (0..10)
                .map(|k| {
                    let angle = std::f32::consts::PI * (k as f32 / 5.0) - std::f32::consts::FRAC_PI_2;
                    let radius = if k % 2 == 0 { 6.8 } else { 2.9 };
                    b.center() + egui::vec2(angle.cos(), angle.sin()) * radius + egui::vec2(0.0, 0.5)
                })
                .collect();
            painter.add(egui::Shape::closed_line(points, egui::Stroke::new(1.3, color)));
        }
        Icon::Paste => {
            outline(r(2.0, 2.5, 10.0, 11.0), egui::Color32::TRANSPARENT);
            painter.rect_filled(r(4.5, 0.5, 5.0, 3.5), 1.0, color);
        }
        Icon::Gear => {
            painter.circle_stroke(b.center(), 4.2, stroke);
            painter.circle_stroke(b.center(), 1.4, egui::Stroke::new(1.2, color));
            for k in 0..8 {
                let a = std::f32::consts::FRAC_PI_4 * k as f32;
                let d = egui::vec2(a.cos(), a.sin());
                line(b.center() + d * 5.2, b.center() + d * 7.0, egui::Stroke::new(2.2, color));
            }
        }
        Icon::Front => {
            outline(r(0.5, 5.5, 8.0, 8.0), egui::Color32::TRANSPARENT);
            painter.rect_filled(r(5.5, 0.5, 8.0, 8.0), 1.5, color);
        }
        Icon::Back => {
            painter.rect_filled(r(0.5, 5.5, 8.0, 8.0), 1.5, color);
            outline(r(5.5, 0.5, 8.0, 8.0), bg);
        }
        Icon::Copy => {
            outline(r(0.5, 0.5, 8.0, 8.0), egui::Color32::TRANSPARENT);
            outline(r(5.5, 5.5, 8.0, 8.0), bg);
        }
        Icon::Trash => {
            line(p(1.5, 3.5), p(12.5, 3.5), stroke);
            painter.add(egui::Shape::line(vec![p(5.0, 3.5), p(5.0, 1.5), p(9.0, 1.5), p(9.0, 3.5)], egui::Stroke::new(1.2, color)));
            painter.add(egui::Shape::line(vec![p(3.0, 5.0), p(3.8, 13.0), p(10.2, 13.0), p(11.0, 5.0)], stroke));
            line(p(7.0, 6.0), p(7.0, 11.5), egui::Stroke::new(1.2, color));
        }
        Icon::Bold | Icon::Italic | Icon::Underline => {
            let (text, italics, underline) = match icon {
                Icon::Bold => ("B", false, false),
                Icon::Italic => ("I", true, false),
                _ => ("U", false, true),
            };
            let format = egui::TextFormat { font_id: egui::FontId::proportional(15.0), color, italics, underline: if underline { egui::Stroke::new(1.3, color) } else { egui::Stroke::NONE }, ..Default::default() };
            let galley = painter.layout_job(egui::text::LayoutJob::single_section(text.into(), format));
            let at = rect.center() - galley.size() / 2.0;
            painter.galley(at, galley.clone(), color);
            if icon == Icon::Bold {
                painter.galley(at + egui::vec2(0.7, 0.0), galley, color);
            }
        }
        Icon::Horiz(i) => {
            for (k, len) in [12.0, 7.0, 10.0].into_iter().enumerate() {
                let x = 1.0 + (12.0 - len) * i as f32 / 2.0;
                line(p(x, 2.5 + 4.5 * k as f32), p(x + len, 2.5 + 4.5 * k as f32), stroke);
            }
        }
        Icon::Vert(i) => {
            painter.rect_stroke(r(0.5, 0.5, 13.0, 13.0), 1.5, egui::Stroke::new(1.0, color.gamma_multiply(0.45)), egui::StrokeKind::Inside);
            let top = [2.5, 5.0, 7.5][i as usize];
            line(p(3.0, top + 0.5), p(11.0, top + 0.5), stroke);
            line(p(3.0, top + 3.5), p(9.0, top + 3.5), stroke);
        }
        Icon::Dash(style) => {
            let (x0, x1, y) = (rect.left() + 8.0, rect.right() - 8.0, rect.center().y);
            let h = |y: f32, s: egui::Stroke| line(egui::pos2(x0, y), egui::pos2(x1, y), s);
            match style {
                LineStyle::Solid => h(y, bar),
                LineStyle::Double => {
                    h(y - 2.0, egui::Stroke::new(1.4, color));
                    h(y + 2.0, egui::Stroke::new(1.4, color));
                }
                LineStyle::Dashed => {
                    let mut x = x0;
                    while x < x1 {
                        line(egui::pos2(x, y), egui::pos2((x + 5.0).min(x1), y), bar);
                        x += 8.0;
                    }
                }
                LineStyle::Dotted => {
                    let mut x = x0 + 1.0;
                    while x <= x1 {
                        painter.circle_filled(egui::pos2(x, y), 1.2, color);
                        x += 4.5;
                    }
                }
            }
        }
        Icon::Word(text) => {
            painter.text(rect.center(), egui::Align2::CENTER_CENTER, text, egui::FontId::proportional(13.0), color);
        }
    }
}

/// A button with a painted icon and a word, or the icon alone.
fn tool_button(ui: &mut egui::Ui, size: egui::Vec2, icon: Icon, word: &str, enabled: bool) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(size, if enabled { egui::Sense::click() } else { egui::Sense::hover() });
    let visuals = if enabled { *ui.style().interact(&response) } else { ui.visuals().widgets.noninteractive };
    let mut color = ui.visuals().text_color();
    if !enabled {
        color = color.gamma_multiply(0.35);
    }
    let fill = if enabled { visuals.weak_bg_fill } else { egui::Color32::TRANSPARENT };
    let painter = ui.painter();
    painter.rect(rect, 6.0, fill, egui::Stroke::new(1.0, visuals.bg_stroke.color), egui::StrokeKind::Inside);
    let bg = if enabled { visuals.weak_bg_fill } else { ui.visuals().panel_fill };
    if word.is_empty() {
        paint_icon(painter, rect, icon, color, bg);
    } else {
        let galley = painter.layout_no_wrap(word.into(), egui::FontId::proportional(14.0), color);
        let total = 18.0 + 6.0 + galley.size().x;
        let left = rect.center().x - total / 2.0;
        paint_icon(painter, egui::Rect::from_min_size(egui::pos2(left, rect.top()), egui::vec2(18.0, rect.height())), icon, color, bg);
        painter.galley(egui::pos2(left + 24.0, rect.center().y - galley.size().y / 2.0), galley, color);
    }
    response
}

/// A segmented control: `width` shared between the cells. Returns the cell that was clicked.
fn segments(ui: &mut egui::Ui, width: f32, cells: &[(Icon, &str)], on: impl Fn(usize) -> bool) -> Option<usize> {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, 26.0), egui::Sense::hover());
    let visuals = ui.visuals().clone();
    let painter = ui.painter().clone();
    painter.rect(rect, 6.0, visuals.widgets.inactive.weak_bg_fill, egui::Stroke::new(1.0, visuals.widgets.noninteractive.bg_stroke.color), egui::StrokeKind::Inside);
    let cell = rect.width() / cells.len() as f32;
    let mut clicked = None;
    for (i, (icon, tip)) in cells.iter().enumerate() {
        let area = egui::Rect::from_min_size(rect.min + egui::vec2(cell * i as f32, 0.0), egui::vec2(cell, rect.height()));
        let r = ui.interact(area, response.id.with(i), egui::Sense::click()).on_hover_text(*tip);
        let selected = on(i);
        if selected {
            painter.rect_filled(area.shrink(2.0), 4.5, BLUE);
        } else if r.hovered() {
            painter.rect_filled(area.shrink(2.0), 4.5, visuals.widgets.hovered.weak_bg_fill);
        }
        if i > 0 && !selected && !on(i - 1) {
            painter.line_segment([area.left_top() + egui::vec2(0.0, 6.0), area.left_bottom() - egui::vec2(0.0, 6.0)], egui::Stroke::new(1.0, visuals.widgets.noninteractive.bg_stroke.color));
        }
        let color = if selected { egui::Color32::WHITE } else { visuals.text_color() };
        paint_icon(&painter, area, *icon, color, visuals.widgets.inactive.weak_bg_fill);
        if r.clicked() {
            clicked = Some(i);
        }
    }
    clicked
}

/// Four buttons: the object turned by 0, 90, 180 or 270 degrees.
fn rotation_row(ui: &mut egui::Ui, rotation: &mut f32) {
    let items = [(Icon::Word("0°"), "Nicht gedreht"), (Icon::Word("90°"), "Um 90° gedreht"), (Icon::Word("180°"), "Um 180° gedreht"), (Icon::Word("270°"), "Um 270° gedreht")];
    if let Some(i) = segments(ui, ui.available_width(), &items, |i| (*rotation - 90.0 * i as f32).abs() < 1.0) {
        *rotation = 90.0 * i as f32;
    }
}

/// One row of the object list: icon and name, blue when selected.
fn object_row(ui: &mut egui::Ui, o: &Object, selected: bool) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 26.0), egui::Sense::click());
    let visuals = ui.visuals();
    let color = if selected { egui::Color32::WHITE } else { visuals.text_color() };
    let painter = ui.painter();
    if selected {
        painter.rect_filled(rect, 5.0, BLUE);
    } else if response.hovered() {
        painter.rect_filled(rect, 5.0, visuals.widgets.hovered.weak_bg_fill);
    }
    paint_icon(painter, egui::Rect::from_min_size(rect.min + egui::vec2(4.0, 0.0), egui::vec2(22.0, rect.height())), kind_icon(&o.kind), color, if selected { BLUE } else { visuals.panel_fill });
    let mut job = egui::text::LayoutJob::simple_singleline(object_name(o), egui::FontId::proportional(14.0), color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(rect.width() - 36.0);
    let galley = painter.layout_job(job);
    painter.galley(egui::pos2(rect.left() + 32.0, rect.center().y - galley.size().y / 2.0), galley, color);
    response
}

/// A small heading over a group of options.
fn group(ui: &mut egui::Ui, title: &str) {
    ui.add_space(8.0);
    ui.label(egui::RichText::new(title).size(12.5).strong().color(ui.visuals().weak_text_color()));
}

/// Labels left, controls right, the same column width everywhere.
fn grid(ui: &mut egui::Ui, id: &str, add: impl FnOnce(&mut egui::Ui)) {
    egui::Grid::new(id).num_columns(2).min_col_width(LABEL_COL).spacing([8.0, 6.0]).show(ui, add);
}

/// Line style as drawn samples, thickness in millimetres.
fn stroke_grid(ui: &mut egui::Ui, stroke: &mut f32, style: &mut LineStyle) {
    grid(ui, "stroke", |ui| {
        ui.label("Art");
        let names = [(Icon::Dash(LineStyle::Solid), "Durchgezogen"), (Icon::Dash(LineStyle::Dashed), "Gestrichelt"), (Icon::Dash(LineStyle::Dotted), "Gepunktet"), (Icon::Dash(LineStyle::Double), "Doppelt")];
        let all = [LineStyle::Solid, LineStyle::Dashed, LineStyle::Dotted, LineStyle::Double];
        if let Some(i) = segments(ui, (ui.available_width() - 8.0).max(160.0), &names, |i| *style == all[i]) {
            *style = all[i];
        }
        ui.end_row();
        ui.label("Stärke");
        ui.horizontal(|ui| {
            mm_field(ui, stroke, 0.5..=8.0);
            for (name, mm) in [("Dünn", 0.35), ("Dick", 1.0)] {
                if ui.small_button(name).clicked() {
                    *stroke = edit::to_pt(mm);
                }
            }
        });
        ui.end_row();
    });
}

/// Rows the tile grid shows at once: two, or three when more tiles than two rows hold.
fn tile_rows(tiles: usize, cols: usize) -> usize {
    if tiles > 2 * cols { 3 } else { 2 }
}

/// True when both labels use the same line styles, fills, inversions and underlines (the
/// coarse picture comparison cannot tell a dashed frame from a solid one).
fn same_finish(a: &Label, b: &Label) -> bool {
    let finish = |l: &Label| {
        let mut v: Vec<String> = l
            .objects
            .iter()
            .filter_map(|o| match &o.kind {
                Kind::Text { invert, underline, valign, line_spacing, spacing, .. } => Some(format!("t{invert}{underline}{valign:?}{line_spacing}{spacing}")),
                Kind::Rect { style, fill, shape, .. } => Some(format!("r{style:?}{fill}{shape:?}")),
                Kind::Line { style, .. } => Some(format!("l{style:?}")),
                Kind::Code { symbology, .. } => Some(format!("c{symbology:?}")),
                Kind::Image { mode, invert, .. } => Some(format!("i{mode:?}{invert}")),
                _ => None,
            })
            .collect();
        v.sort();
        v
    };
    finish(a) == finish(b) && a.numbering == b.numbering
}

/// What a label holds, as a tile name: "KI: Symbol + Rahmen", "KI: zwei Zeilen", "KI: Weiß auf Schwarz".
fn describe(label: &Label) -> String {
    let lines: usize = label.objects.iter().map(|o| if let Kind::Text { text, .. } = &o.kind { text.lines().filter(|l| !l.trim().is_empty()).count() } else { 0 }).sum();
    let kinds: Vec<&Kind> = label.objects.iter().map(|o| &o.kind).collect();
    let frame = |style: LineStyle, fill: bool| match (fill, style) {
        (true, _) => "Fläche",
        (_, LineStyle::Solid) => "Rahmen",
        (_, LineStyle::Dashed) => "gestrichelter Rahmen",
        (_, LineStyle::Dotted) => "gepunkteter Rahmen",
        (_, LineStyle::Double) => "Doppelrahmen",
    };
    let mut parts: Vec<String> = Vec::new();
    let mut add = |name: &str| {
        if !parts.iter().any(|p| p == name) {
            parts.push(name.into());
        }
    };
    let any = |f: fn(&&Kind) -> bool| kinds.iter().any(f);
    if any(|k| matches!(k, Kind::Symbol { .. })) {
        add("Symbol");
    }
    if any(|k| matches!(k, Kind::Image { .. })) {
        add("Bild");
    }
    for k in &kinds {
        if let Kind::Code { symbology, .. } = k {
            add(if *symbology == Symbology::Qr { "QR-Code" } else { "Strichcode" });
        }
    }
    for k in &kinds {
        match k {
            Kind::Rect { style, fill, shape: Shape::Ellipse, .. } => add(match (fill, style) {
                (true, _) => "gefüllte Ellipse",
                (_, LineStyle::Solid) => "Ellipse",
                (_, LineStyle::Dashed) => "gestrichelte Ellipse",
                (_, LineStyle::Dotted) => "gepunktete Ellipse",
                (_, LineStyle::Double) => "doppelte Ellipse",
            }),
            Kind::Rect { style, fill, .. } => add(frame(*style, *fill)),
            Kind::Line { style, .. } => add(match style {
                LineStyle::Solid => "Linie",
                LineStyle::Double => "Doppellinie",
                LineStyle::Dashed => "gestrichelte Linie",
                LineStyle::Dotted => "gepunktete Linie",
            }),
            _ => {}
        }
    }
    if any(|k| matches!(k, Kind::Text { invert: true, .. })) {
        add("Weiß auf Schwarz");
    }
    if any(|k| matches!(k, Kind::Text { underline: true, .. })) {
        add("unterstrichen");
    }
    if any(|k| matches!(k, Kind::Text { valign: VAlign::Top, .. })) {
        add("Text oben");
    }
    if any(|k| matches!(k, Kind::Text { valign: VAlign::Bottom, .. })) {
        add("Text unten");
    }
    if any(|k| matches!(k, Kind::Text { spacing, .. } if *spacing > 0.0)) {
        add("gesperrt");
    }
    if any(|k| matches!(k, Kind::Text { line_spacing, .. } if *line_spacing > 1.0)) {
        add("mehr Zeilenabstand");
    }
    match lines {
        0 | 1 if parts.is_empty() => parts.push("Text".into()),
        0 | 1 => {}
        2 => parts.push("zwei Zeilen".into()),
        3 => parts.push("drei Zeilen".into()),
        n => parts.push(format!("{n} Zeilen")),
    }
    format!("KI: {}", parts.join(" + "))
}

/// `name`, or `name 2`, `name 3` … when a tile already carries it.
fn unique_name(tiles: &[Tile], name: String) -> String {
    let taken = |n: &str| tiles.iter().any(|t| t.source == n);
    (1..).map(|n| if n == 1 { name.clone() } else { format!("{name} {n}") }).find(|n| !taken(n)).unwrap_or(name)
}

/// A clickable picture on white paper, fitted into `room`.
fn thumbnail(ui: &mut egui::Ui, texture: &egui::TextureHandle, room: egui::Vec2, selected: bool) -> egui::Response {
    let (area, response) = ui.allocate_exact_size(room, egui::Sense::click());
    let size = texture.size_vec2();
    let scale = ((room.x - 8.0) / size.x).min((room.y - 8.0) / size.y);
    let rect = egui::Rect::from_center_size(area.center(), size * scale);
    let painter = ui.painter();
    painter.rect_filled(rect.expand(3.0), 4.0, egui::Color32::WHITE);
    painter.image(texture.id(), rect, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), egui::Color32::WHITE);
    // White paper needs an edge against a light window.
    painter.rect_stroke(rect.expand(3.0), 4.0, ui.visuals().widgets.noninteractive.bg_stroke, egui::StrokeKind::Outside);
    if selected {
        painter.rect_stroke(rect.expand(3.0), 4.0, egui::Stroke::new(3.0, egui::Color32::from_rgb(0, 122, 255)), egui::StrokeKind::Outside);
    }
    response
}

/// The context-menu entry that starts renaming a template.
fn rename_item(ui: &mut egui::Ui, name: &str, start: &mut Option<String>) {
    if ui.button("Umbenennen").clicked() {
        *start = Some(name.to_string());
        ui.close();
    }
}

/// A length held in points, shown and edited in millimetres with one decimal.
fn mm_field(ui: &mut egui::Ui, pt: &mut f32, range: std::ops::RangeInclusive<f32>) -> bool {
    let mut mm = edit::to_mm(*pt);
    let field = egui::DragValue::new(&mut mm)
        .speed(0.1)
        .range(edit::to_mm(*range.start())..=edit::to_mm(*range.end()))
        .clamp_existing_to_range(false)
        .custom_formatter(|v, _| edit::fmt_mm(v))
        .custom_parser(|text| text.trim().replace(',', ".").parse().ok())
        .suffix(" mm");
    // Written back only after a real edit, so showing a value never changes it.
    let changed = ui.add(field).changed();
    if changed {
        *pt = edit::to_pt(mm);
    }
    changed
}

/// A roll length in whole millimetres.
fn to_mm_round(pt: f32) -> i32 {
    edit::to_mm(pt).round() as i32
}

/// What a format button draws.
#[derive(Clone, Copy)]
enum Pic {
    /// Cut across the roll, text across.
    Strip,
    /// Cut along the roll, text along.
    Band,
    /// A die-cut label of this width to height.
    Wide(f32),
}

/// A big toggle button with a small drawing of the cut label and its text lines.
fn format_button(ui: &mut egui::Ui, width: f32, selected: bool, pic: Pic, title: &str, caption: &str) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, if caption.is_empty() { 96.0 } else { 140.0 }), egui::Sense::click());
    let visuals = ui.visuals();
    let (fill, stroke) = if selected {
        (BLUE.gamma_multiply(0.18), egui::Stroke::new(2.0, BLUE))
    } else {
        (if response.hovered() { visuals.widgets.hovered.bg_fill } else { visuals.widgets.inactive.weak_bg_fill }, egui::Stroke::new(1.0, visuals.widgets.noninteractive.bg_stroke.color))
    };
    let ink = if selected { BLUE } else { visuals.text_color().gamma_multiply(0.75) };
    let paper = egui::Color32::WHITE;
    let painter = ui.painter();
    painter.rect(rect, 8.0, fill, stroke, egui::StrokeKind::Inside);
    let area = egui::Rect::from_min_size(rect.min + egui::vec2(8.0, 8.0), egui::vec2(rect.width() - 16.0, 56.0));
    let lines = |r: egui::Rect, vertical: bool| {
        // Two lines of text, running along the cut label's reading direction.
        for k in 0..2 {
            let t = 0.35 + 0.3 * k as f32;
            let (a, b) = if vertical {
                let x = r.left() + r.width() * t;
                (egui::pos2(x, r.top() + 5.0), egui::pos2(x, r.bottom() - 5.0 - 6.0 * k as f32))
            } else {
                let y = r.top() + r.height() * t;
                (egui::pos2(r.left() + 5.0, y), egui::pos2(r.right() - 5.0 - 10.0 * k as f32, y))
            };
            painter.line_segment([a, b], egui::Stroke::new(2.0, ink));
        }
    };
    match pic {
        Pic::Strip | Pic::Band => {
            // The roll runs top to bottom; the cut piece is outlined white with dashed cut marks.
            let tape = egui::Rect::from_center_size(area.center(), egui::vec2(area.height() * 0.95, area.height()));
            painter.rect_filled(tape, 2.0, ink.gamma_multiply(0.25));
            let piece = match pic {
                Pic::Strip => egui::Rect::from_center_size(tape.center(), egui::vec2(tape.width(), tape.height() * 0.36)),
                _ => tape.shrink2(egui::vec2(0.0, 3.0)),
            };
            painter.rect(piece, 1.0, paper, egui::Stroke::new(1.5, ink), egui::StrokeKind::Inside);
            for y in [piece.top(), piece.bottom()] {
                painter.line_segment([egui::pos2(tape.left() - 5.0, y), egui::pos2(tape.left(), y)], egui::Stroke::new(1.5, ink));
                painter.line_segment([egui::pos2(tape.right(), y), egui::pos2(tape.right() + 5.0, y)], egui::Stroke::new(1.5, ink));
            }
            lines(piece, matches!(pic, Pic::Band));
        }
        Pic::Wide(aspect) => {
            let size = if aspect >= 1.0 { egui::vec2(area.height() * aspect.min(2.2), area.height()) } else { egui::vec2(area.height() * aspect, area.height()) };
            let piece = egui::Rect::from_center_size(area.center(), size);
            painter.rect(piece, 2.0, paper, egui::Stroke::new(1.5, ink), egui::StrokeKind::Inside);
            lines(piece, false);
        }
    }
    let text_color = visuals.text_color();
    let top = rect.top() + 70.0;
    let galley = painter.layout(title.to_string(), egui::FontId::proportional(15.0), text_color, rect.width() - 12.0);
    let h = galley.size().y;
    painter.galley(egui::pos2(rect.center().x - galley.size().x / 2.0, top), galley, text_color);
    if !caption.is_empty() {
        let galley = painter.layout(caption.to_string(), egui::FontId::proportional(13.0), text_color.gamma_multiply(0.8), rect.width() - 14.0);
        painter.galley(egui::pos2(rect.left() + 7.0, top + h + 3.0), galley, text_color);
    }
    response
}

/// Technical-drawing dimension lines with end ticks above and left of the label, in millimetres.
fn dimension_lines(ui: &egui::Ui, rect: egui::Rect, canvas: (f32, f32)) {
    let color = ui.visuals().text_color().gamma_multiply(0.7);
    let stroke = egui::Stroke::new(1.0, color);
    let font = egui::FontId::proportional(14.0);
    let painter = ui.painter();
    let tick = 5.0;
    let top = rect.top() - 22.0;
    // Extension lines from the label edge, then the line with its ticks and the value on it.
    for x in [rect.left(), rect.right()] {
        painter.line_segment([egui::pos2(x, rect.top() - 8.0), egui::pos2(x, top - tick)], stroke);
        painter.line_segment([egui::pos2(x - tick, top + tick), egui::pos2(x + tick, top - tick)], stroke);
    }
    painter.line_segment([egui::pos2(rect.left(), top), egui::pos2(rect.right(), top)], stroke);
    let text = format!("{} mm", edit::fmt_dim(edit::to_mm(canvas.0)));
    let galley = painter.layout_no_wrap(text, font.clone(), color);
    let at = egui::pos2(rect.center().x - galley.size().x / 2.0, top - galley.size().y / 2.0);
    painter.rect_filled(egui::Rect::from_min_size(at, galley.size()).expand2(egui::vec2(4.0, 0.0)), 0.0, ui.visuals().panel_fill);
    painter.galley(at, galley, color);
    let left = rect.left() - 24.0;
    for y in [rect.top(), rect.bottom()] {
        painter.line_segment([egui::pos2(rect.left() - 10.0, y), egui::pos2(left - tick, y)], stroke);
        painter.line_segment([egui::pos2(left - tick, y + tick), egui::pos2(left + tick, y - tick)], stroke);
    }
    painter.line_segment([egui::pos2(left, rect.top()), egui::pos2(left, rect.bottom())], stroke);
    let text = format!("{} mm", edit::fmt_dim(edit::to_mm(canvas.1)));
    let galley = painter.layout_no_wrap(text, font, color);
    let at = egui::pos2(left - 8.0 - galley.size().x, rect.center().y - galley.size().y / 2.0);
    painter.galley(at, galley, color);
}

struct App {
    printer: Printer,
    /// Templates with their content, for suggestions and thumbnails.
    stored: Vec<(String, Label)>,
    thumbnails: BTreeMap<String, egui::TextureHandle>,
    input: String,
    focus_input: bool,
    tiles: Vec<Tile>,
    /// Source of the tile the user picked; kept while typing, whatever its index.
    preferred: String,
    /// The label as last taken from a tile or template; a different label is a hand-made draft.
    adopted: Label,
    reveal: bool,
    typed_at: Instant,
    /// Input the AI was last asked about, and its pending answer.
    ai_asked: String,
    apple_asked: String,
    apple_job: Option<(String, mpsc::Receiver<anyhow::Result<crate::apple::Parts>>)>,
    ai_job: Option<(String, Answer)>,
    change: String,
    change_job: Option<Answer>,
    symbol_search: String,
    settings_open: bool,
    /// The selection the panel last scrolled to.
    scrolled_to: Option<usize>,
    command_down: bool,
    update: Update,
    update_rx: Option<mpsc::Receiver<UpdateNews>>,
    symbol_pictures: BTreeMap<u32, egui::TextureHandle>,
    /// Family names set in their own font, made when the font list first shows them.
    font_pictures: BTreeMap<String, egui::TextureHandle>,
    library: Library,
    renderer: Renderer,
    families: Vec<String>,
    settings: Settings,
    templates: Vec<String>,
    search: String,
    name: String,
    /// Template being renamed (old name, text so far), and whether its field still wants focus.
    renaming: Option<(String, String)>,
    focus_rename: bool,
    /// Commands chosen in the native menu bar.
    menu: Option<mpsc::Receiver<Command>>,
    label: Label,
    /// The format chosen for the roll: orientation, and the length on endless tape (`None` = automatic).
    format: Format,
    values: BTreeMap<String, String>,
    selected: Option<usize>,
    copies: u32,
    cut: Cut,
    series: bool,
    notice: Option<Notice>,
    ai_down: bool,
    armed: Option<Armed>,
    printer_ok: Option<bool>,
    printer_rx: Option<mpsc::Receiver<bool>>,
    tab: Tab,
    focus_search: bool,
    history: Vec<history::Entry>,
    history_pictures: BTreeMap<usize, egui::TextureHandle>,
    /// One label per page of a multi-page PDF; empty otherwise. `page` is on screen.
    pages: Vec<Label>,
    page: usize,
    only_page: bool,
    printing: Option<mpsc::Receiver<Printed>>,
    preview: Option<egui::TextureHandle>,
    /// What the preview was rendered from.
    rendered: Option<Label>,
    focus_text: bool,
    delete_armed: bool,
    ai_key: String,
    grab: Option<Grab>,
    /// Snap lines to draw while a drag sits on a target.
    guides: Vec<Guide>,
    edits: History<Snap>,
    /// The state at the end of the last frame; a difference to it is a new edit.
    mark: Snap,
    gesture_open: bool,
    last_edit: Option<(EditKey, Instant)>,
}

fn new_label(media_id: &str) -> Label {
    Label::text(media_id, "Text").unwrap_or_else(|_| unreachable!("built-in media id"))
}

impl App {
    fn new() -> Self {
        let mut app = Self::with(Library::open_default(), crate::print::print);
        // Start on the roll used last, in the format chosen for it.
        if let Some(m) = app.settings.media.as_deref().and_then(|id| media(id).ok()) {
            app.format = app.settings.format(m.id);
            app.label = app.fresh_in(m.id);
            app.adopted = app.label.clone();
            app.quiet();
        }
        app
    }

    /// An empty label in the chosen format.
    fn fresh(&self) -> Label {
        self.fresh_in(&self.label.media)
    }

    fn fresh_in(&self, media_id: &str) -> Label {
        let format = self.format_for(media_id, self.format);
        Label::text_in(media_id, format, "Text").unwrap_or_else(|_| unreachable!("built-in media id"))
    }

    /// The format with what a roll cannot have taken away: die-cut labels have no length and make no flag.
    fn format_for(&self, media_id: &str, format: Format) -> Format {
        match media(media_id) {
            Ok(m) if !m.endless() => Format { length: None, flag: None, ..format },
            // Halves that share the tape's width leave only so much for the rod.
            Ok(m) => Format { flag: format.flag.map(|rod| rod.min(format.max_rod(m))), ..format },
            _ => format,
        }
    }

    fn media(&self) -> &'static Media {
        media(&self.label.media).unwrap_or(&MEDIA[0])
    }

    /// Remember the roll and its format for the next label and the next start.
    fn remember_format(&mut self) {
        self.settings.media = Some(self.label.media.clone());
        self.settings.set_format(&self.label.media.clone(), self.format);
        // Tests must not write the real settings file.
        if !cfg!(test) {
            let _ = self.settings.save();
        }
    }

    /// Take another roll and/or format. The draft is not thrown away: one object keeps filling
    /// the label, several are scaled with it; suggestions for typed text start over.
    fn change_format(&mut self, media_id: &str, format: Format) {
        let pinned = self.pinned();
        let old = self.renderer.canvas_pt(&self.label).unwrap_or((200.0, 70.0));
        let format = self.format_for(media_id, format);
        let Ok(m) = media(media_id) else { return };
        self.format = format;
        self.label.media = m.id.into();
        // What the layouts would see: the typed text, else what is on the label.
        let (longest, lines) = self.text_stats();
        let canvas = suggest::canvas(m, format, longest, lines, 0.0);
        self.label.orientation = format.orientation;
        self.label.flag = format.flag;
        self.label.fold = format.fold;
        self.label.length = m.endless().then_some(if format.orientation == Orientation::Portrait { canvas.1 } else { canvas.0 });
        edit::resize_objects(&mut self.label.objects, old, canvas);
        // Roll and format are not edits of the draft.
        if !pinned {
            self.adopted = self.label.clone();
        }
        if self.pages.len() > 1 {
            self.align_pages();
        }
        if !self.input.is_empty() {
            self.propose(pinned);
        }
        self.remember_format();
    }

    /// Longest line and number of lines of the typed text, or of the texts on the label.
    fn text_stats(&self) -> (usize, usize) {
        if !self.typed().trim().is_empty() {
            let (title, detail) = suggest::split(self.typed());
            return (title.chars().count().max(detail.chars().count()), title.lines().count().max(1) + detail.lines().count());
        }
        let texts: Vec<&str> = self.label.objects.iter().filter_map(|o| if let Kind::Text { text, .. } = &o.kind { Some(text.as_str()) } else { None }).collect();
        let longest = texts.iter().flat_map(|t| t.lines()).map(|l| l.chars().count()).max().unwrap_or(0);
        (longest, texts.iter().map(|t| t.lines().count().max(1)).sum::<usize>().max(1))
    }

    fn with(library: Library, printer: Printer) -> Self {
        let renderer = Renderer::new(library.image_dir());
        let families = renderer.families();
        let templates = library.list();
        let mut app = App {
            printer,
            families,
            renderer,
            templates,
            library,
            settings: Settings::load(),
            search: String::new(),
            name: String::new(),
            renaming: None,
            focus_rename: false,
            menu: None,
            label: new_label("29x90"),
            format: Format::standard(&MEDIA[0]),
            values: BTreeMap::new(),
            selected: None,
            copies: 1,
            cut: Cut::Each,
            series: false,
            notice: None,
            ai_down: false,
            armed: None,
            printer_ok: None,
            printer_rx: None,
            tab: Tab::Templates,
            focus_search: false,
            history: Vec::new(),
            history_pictures: BTreeMap::new(),
            pages: Vec::new(),
            page: 0,
            only_page: false,
            printing: None,
            preview: None,
            rendered: None,
            focus_text: false,
            delete_armed: false,
            stored: Vec::new(),
            thumbnails: BTreeMap::new(),
            input: String::new(),
            focus_input: true,
            tiles: Vec::new(),
            preferred: String::new(),
            adopted: new_label("29x90"),
            reveal: false,
            typed_at: Instant::now(),
            ai_asked: String::new(),
            apple_asked: String::new(),
            apple_job: None,
            ai_job: None,
            change: String::new(),
            change_job: None,
            symbol_search: String::new(),
            settings_open: false,
            scrolled_to: None,
            command_down: false,
            update: Update::Idle,
            update_rx: None,
            symbol_pictures: BTreeMap::new(),
            font_pictures: BTreeMap::new(),
            ai_key: String::new(),
            grab: None,
            guides: Vec::new(),
            edits: History::new(UNDO_STEPS),
            mark: Snap { label: new_label("29x90"), values: BTreeMap::new(), name: String::new(), selected: None, adopted: new_label("29x90"), preferred: String::new() },
            gesture_open: false,
            last_edit: None,
        };
        app.refresh();
        app
    }

    /// Reload the template list and everything derived from it.
    fn refresh(&mut self) {
        self.templates = self.library.list();
        self.stored = self.templates.iter().filter_map(|n| Some((n.clone(), self.library.load(n).ok()?))).collect();
        self.thumbnails.clear();
        self.history = history::recent(&self.library);
        self.history_pictures.clear();
    }

    fn snap(&self) -> Snap {
        Snap {
            label: self.label.clone(),
            values: self.values.clone(),
            name: self.name.clone(),
            selected: self.selected,
            adopted: self.adopted.clone(),
            preferred: self.preferred.clone(),
        }
    }

    /// Accept the current state as the baseline: a change made by the app itself, not an edit.
    fn quiet(&mut self) {
        self.mark = self.snap();
    }

    fn reset_edits(&mut self) {
        self.edits.clear();
        self.last_edit = None;
        self.quiet();
    }

    /// Once per frame: a label that differs from the last frame is an edit, and the state
    /// before it an undo step. A drag is one step, and so is typing (or nudging) without a pause.
    fn track(&mut self, dragging: bool, now: Instant) {
        if !dragging {
            self.gesture_open = false;
        }
        if self.label != self.mark.label || self.values != self.mark.values {
            let key = edit::classify((&self.mark.label, &self.mark.values), (&self.label, &self.values));
            let same_run = || matches!((&key, &self.last_edit), (Some(k), Some((last, at))) if k == last && now.duration_since(*at) < EDIT_PAUSE);
            let merge = if dragging { std::mem::replace(&mut self.gesture_open, true) } else { same_run() };
            if !merge {
                self.edits.push(self.mark.clone());
            }
            self.last_edit = key.filter(|_| !dragging).map(|k| (k, now));
        }
        self.quiet();
    }

    fn restore(&mut self, snap: Snap) {
        self.label = snap.label;
        self.values = snap.values;
        self.name = snap.name;
        self.selected = snap.selected.filter(|i| *i < self.label.objects.len());
        self.adopted = snap.adopted;
        self.preferred = snap.preferred;
        self.delete_armed = false;
        self.grab = None;
        self.guides.clear();
        self.last_edit = None;
        self.quiet();
    }

    fn undo(&mut self) {
        if let Some(previous) = self.edits.undo(self.snap()) {
            self.restore(previous);
        }
    }

    fn redo(&mut self) {
        if let Some(next) = self.edits.redo(self.snap()) {
            self.restore(next);
        }
    }

    /// ⌘Z belongs to the app unless a text field outside the label (input line, search, name,
    /// settings) has the focus; that one keeps its own undo.
    fn owns_undo(&self, ctx: &egui::Context) -> bool {
        let Some(id) = ctx.memory(|m| m.focused()) else { return true };
        !ctx.text_edit_focused() || id == egui::Id::new(LABEL_TEXT) || id == egui::Id::new(CODE_DATA) || self.label.fields().iter().any(|f| id == value_id(f))
    }

    /// The object whose text a series splits into lines: the selected one, else the first text.
    fn text_target(&self) -> Option<usize> {
        self.selected.or_else(|| self.label.objects.iter().position(|o| matches!(o.kind, Kind::Text { .. })))
    }

    /// The text object the field below the label edits: the selected one, or with a series
    /// the first text, since that field is the only place for several lines.
    fn shown_text(&self) -> Option<usize> {
        let is_text = |i: &usize| self.label.objects.get(*i).is_some_and(|o| matches!(o.kind, Kind::Text { .. }));
        self.selected.filter(is_text).or_else(|| if self.series && self.label.fields().is_empty() { (0..self.label.objects.len()).find(|i| is_text(i)) } else { None })
    }

    fn add_object(&mut self, object: Object) {
        self.label.objects.push(object);
        self.selected = Some(self.label.objects.len() - 1);
    }

    /// Remove the selected object; the last one stays.
    fn remove_selected(&mut self) {
        if let (Some(i), true) = (self.selected, self.label.objects.len() > 1) {
            self.label.objects.remove(i);
            self.selected = Some(i.saturating_sub(1));
        }
    }

    /// Put the selected object on top of all others, or below them; the selection follows.
    fn move_selected(&mut self, to_front: bool) {
        if let Some(i) = self.selected {
            self.selected = Some(edit::reorder(&mut self.label.objects, i, to_front));
        }
    }

    fn duplicate_selected(&mut self) {
        if let Some(copy) = self.selected.and_then(|i| self.label.objects.get(i)).cloned() {
            let offset = edit::to_pt(2.0);
            self.add_object(Object { x: copy.x + offset, y: copy.y + offset, ..copy });
        }
    }

    fn apply_key(&mut self, action: KeyAction) {
        let Some(i) = self.selected.filter(|i| *i < self.label.objects.len()) else {
            if let KeyAction::Next(_) = action {
                self.selected = Some(0);
            }
            return;
        };
        match action {
            KeyAction::Nudge(mm) => {
                let o = &mut self.label.objects[i];
                (o.x, o.y) = (o.x + edit::to_pt(mm.x), o.y + edit::to_pt(mm.y));
            }
            KeyAction::Delete => self.remove_selected(),
            KeyAction::Duplicate => self.duplicate_selected(),
            KeyAction::Next(forward) => {
                let n = self.label.objects.len();
                self.selected = Some(if forward { (i + 1) % n } else { (i + n - 1) % n });
            }
        }
    }

    /// Take a label into preview and editor without moving the keyboard focus.
    fn adopt(&mut self, label: Label) {
        self.follow_format_of(&label);
        let focus = self.focus_text;
        self.show(label, String::new());
        self.focus_text = focus;
    }

    /// A template or history entry keeps its own format; the controls show it. Layouts never differ from the choice.
    fn follow_format_of(&mut self, label: &Label) {
        let other_roll = label.media != self.label.media;
        let fixed_differs = self.format.length.is_some() && label.length != self.format.length;
        if other_roll || label.orientation != self.format.orientation || fixed_differs || (label.flag, label.fold) != (self.format.flag, self.format.fold) {
            self.format = Format::of(label);
        }
    }

    fn choose(&mut self, index: usize) {
        if let Some(tile) = self.tiles.get(index) {
            let label = tile.label.clone();
            self.preferred = tile.source.clone();
            self.adopt(label);
        }
    }

    /// The picked kind of layout if it is still offered, else the first tile.
    fn chosen(&self) -> Option<usize> {
        self.tiles.iter().position(|t| t.source == self.preferred).or((!self.tiles.is_empty()).then_some(0))
    }

    /// True once the label was edited by hand; typing above then leaves it alone.
    fn pinned(&self) -> bool {
        self.adopted != self.label || self.values.values().any(|v| !v.is_empty())
    }

    /// The input without a trailing quantity.
    fn typed(&self) -> &str {
        suggest::quantity(&self.input).0
    }

    /// Offer the chosen tile as the label, unless it already is.
    fn follow(&mut self) {
        if let Some(label) = self.chosen().map(|i| self.tiles[i].label.clone()) {
            if self.adopted != label || self.label != label {
                self.adopt(label);
            }
        }
    }

    /// Fresh suggestions for the typed text; the label follows unless `pinned`.
    fn propose(&mut self, pinned: bool) {
        self.typed_at = Instant::now();
        self.apple_asked.clear();
        self.ai_asked.clear();
        let (text, count) = suggest::quantity(&self.input);
        if let Some(n) = count {
            self.copies = n;
        }
        let found = suggest::suggest(text, &self.label.media, self.format, &self.stored);
        self.tiles = found
            .into_iter()
            .map(|s| Tile::new(s.source.clone(), if s.source.starts_with("Vorlage ") { TEMPLATE } else { LAYOUT }, s.label))
            .collect();
        if !pinned {
            self.follow();
        }
    }

    fn input_changed(&mut self) {
        self.propose(self.pinned());
    }

    /// New tiles arrived: put them in their slots and follow the pick if it was among them.
    fn settle(&mut self) {
        self.tiles.sort_by_key(|t| t.rank);
        if !self.pinned() {
            self.follow();
        }
        self.quiet();
    }

    fn notify(&mut self, text: impl Into<String>, error: bool) {
        self.notice = Some(Notice { text: text.into(), detail: None, error, at: Instant::now() });
    }

    fn ok(&mut self, text: impl Into<String>) {
        self.notify(text, false);
    }

    fn fail(&mut self, text: impl Into<String>) {
        self.notify(text, true);
    }

    /// Plain words for an AI failure; the raw error stays in the hover.
    fn explain_ai(&mut self, e: &anyhow::Error) {
        let text = if e.to_string().starts_with("KI-Endpunkt nicht erreichbar") {
            "KI-Endpunkt nicht erreichbar. Vorschläge kommen vorerst nur aus Vorlagen und Layouts."
        } else {
            "Die KI hat keinen brauchbaren Vorschlag geliefert."
        };
        self.notice = Some(Notice { text: text.into(), detail: Some(format!("{e:#}")), error: true, at: Instant::now() });
    }

    /// Reported once; typing on would otherwise repeat it after every pause.
    fn ai_failed(&mut self, e: &anyhow::Error) {
        if !std::mem::replace(&mut self.ai_down, true) {
            self.explain_ai(e);
        }
    }

    fn apple_pending(&self) -> bool {
        let typed = self.typed();
        !self.settings.apple_off
            && crate::apple::installed()
            && typed.trim().chars().count() >= 4
            && !self.tiles.iter().any(|t| t.rank == APPLE)
            && (self.apple_job.is_some() || typed != self.apple_asked)
    }

    fn ai_pending(&self) -> bool {
        let typed = self.typed();
        self.ai_ready()
            && typed.trim().chars().count() >= 4
            && !self.tiles.iter().any(|t| t.rank == AI)
            && (self.ai_job.is_some() || (!self.settings.ai_manual && typed != self.ai_asked))
    }

    /// Grid order: templates, layouts, Apple, AI. Slots of answers still pending are kept free.
    fn slots(&self) -> Vec<Slot> {
        let mut out = Vec::new();
        for rank in [TEMPLATE, LAYOUT, APPLE, AI] {
            out.extend(self.tiles.iter().enumerate().filter(|(_, t)| t.rank == rank).map(|(i, _)| Slot::Tile(i)));
            let (pending, name, count) = match rank {
                APPLE => (self.apple_pending(), "Apple", 2),
                AI => (self.ai_pending(), "KI", 3),
                _ => (false, "", 0),
            };
            if pending {
                out.extend((0..count).map(|_| Slot::Pending(name)));
            }
        }
        out
    }

    fn ai_ready(&self) -> bool {
        !self.settings.ai_off && !self.settings.ai_base_url.is_empty() && !self.settings.ai_model.is_empty()
    }

    fn ask_ai(&mut self, ctx: &egui::Context) {
        let (tx, rx) = mpsc::channel();
        let (settings, text, media_id, format, ctx) = (self.settings.clone(), self.typed().to_string(), self.label.media.clone(), self.format, ctx.clone());
        self.ai_asked = text.clone();
        std::thread::spawn(move || {
            let _ = tx.send(crate::ai::variants(&settings, &text, &media_id, format));
            ctx.request_repaint();
        });
        self.ai_job = Some((self.ai_asked.clone(), rx));
    }

    fn ask_change(&mut self, ctx: &egui::Context) {
        let (tx, rx) = mpsc::channel();
        let (settings, label, wish, ctx) = (self.settings.clone(), self.label.clone(), self.change.clone(), ctx.clone());
        std::thread::spawn(move || {
            let _ = tx.send(crate::ai::refine(&settings, &label, &wish).map(|l| vec![l]));
            ctx.request_repaint();
        });
        self.change_job = Some(rx);
    }

    /// On-device suggestions: private and quick, so they come first.
    fn poll_apple(&mut self, ctx: &egui::Context) {
        if let Some((asked, job)) = &self.apple_job {
            match job.try_recv() {
                Ok(result) => {
                    let current = asked == self.typed();
                    self.apple_job = None;
                    // A refusal or error just means no extra tiles.
                    if let (true, Ok(p)) = (current, result) {
                        for s in suggest::from_parts(&p.title, &p.detail, crate::apple::symbol_code(&p.symbol), &self.label.media, self.format) {
                            self.offer(|_| format!("Apple: {}", s.source), APPLE, s.label.clone());
                        }
                        self.settle();
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => self.apple_job = None,
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        let wanted = !self.settings.apple_off
            && crate::apple::installed()
            && self.apple_job.is_none()
            && self.typed().trim().chars().count() >= 4
            && self.typed() != self.apple_asked;
        if !wanted {
            return;
        }
        if let Some(wait) = APPLE_DELAY.checked_sub(self.typed_at.elapsed()) {
            ctx.request_repaint_after(wait);
            return;
        }
        let (tx, rx) = mpsc::channel();
        let (text, ctx) = (self.typed().to_string(), ctx.clone());
        self.apple_asked = text.clone();
        self.apple_job = Some((text.clone(), rx));
        std::thread::spawn(move || {
            let _ = tx.send(crate::apple::parts(&text));
            ctx.request_repaint();
        });
    }

    /// Add a suggestion unless an existing tile looks or is laid out almost the same.
    fn offer(&mut self, source: impl FnOnce(&[Tile]) -> String, rank: u8, label: Label) {
        let Ok(bitmap) = self.renderer.render(&label.filled(&BTreeMap::new(), &today())) else { return };
        let renderer = &mut self.renderer;
        let (shown, canvas) = (label.filled(&BTreeMap::new(), &today()), renderer.canvas_pt(&label).unwrap_or((200.0, 70.0)));
        let same = self.tiles.iter().any(|t| {
            same_finish(&t.label, &label) && (renderer.render(&t.label.filled(&BTreeMap::new(), &today())).is_ok_and(|b| alike(&b, &bitmap)) || structure_alike(&t.label.filled(&BTreeMap::new(), &today()), &shown, canvas))
        });
        if !same {
            let name = source(&self.tiles);
            self.tiles.push(Tile::new(name, rank, label));
        }
    }

    /// Collect finished AI answers and start the next request when typing paused.
    fn poll_ai(&mut self, ctx: &egui::Context) {
        if let Some((asked, job)) = &self.ai_job {
            match job.try_recv() {
                Ok(result) => {
                    let current = asked == self.typed();
                    self.ai_job = None;
                    // An answer for older text is dropped.
                    if current {
                        match result {
                            Ok(labels) => {
                                self.ai_down = false;
                                for label in labels {
                                    let name = describe(&label);
                                    self.offer(|tiles| unique_name(tiles, name), AI, label);
                                }
                                self.settle();
                            }
                            Err(e) => self.ai_failed(&e),
                        }
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => self.ai_job = None,
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        if let Some(job) = &self.change_job {
            match job.try_recv() {
                Ok(result) => {
                    self.change_job = None;
                    match result {
                        Ok(mut labels) => {
                            if let Some(label) = labels.pop() {
                                // The refined label counts as a hand-made change.
                                let before = self.adopted.clone();
                                self.adopt(label);
                                self.adopted = before;
                                self.change.clear();
                            }
                        }
                        Err(e) => self.explain_ai(&e),
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => self.change_job = None,
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        let wanted = !self.settings.ai_manual
            && self.ai_ready()
            && self.ai_job.is_none()
            && self.typed().trim().chars().count() >= 4
            && self.typed() != self.ai_asked;
        if wanted {
            match AI_DELAY.checked_sub(self.typed_at.elapsed()) {
                Some(wait) => ctx.request_repaint_after(wait),
                None => self.ask_ai(ctx),
            }
        }
    }

    /// Put a library picture on the label: alone on an untouched label, else added.
    fn place_image(&mut self, file: String) {
        let untouched = self.label == self.fresh() && self.input.is_empty();
        if untouched {
            let result = ops::image_label(&self.library, &self.library.image_dir().join(&file), &self.label.media);
            if let Some(label) = self.report(result) {
                self.show(label, String::new());
                self.focus_input = false;
            }
        } else {
            let (cw, ch) = self.renderer.canvas_pt(&self.label).unwrap_or((200.0, 70.0));
            let side = (ch.min(cw) - 8.0).max(8.0);
            self.add_object(Object { x: 4.0, y: 4.0, w: side, h: side, rotation: 0.0, kind: Kind::image(file) });
        }
        self.ok("Bild eingefügt");
    }

    /// Pictures and files from the clipboard; plain text is left to the text fields.
    fn paste(&mut self) {
        let Ok(mut clipboard) = arboard::Clipboard::new() else { return };
        if let Ok(files) = clipboard.get().file_list() {
            if !files.is_empty() {
                for file in files {
                    self.open_file(&file);
                }
                return;
            }
        }
        if clipboard.get_text().is_ok_and(|t| !t.is_empty()) {
            return;
        }
        let Ok(image) = clipboard.get_image() else { return };
        let result = (|| {
            let rgba = image::RgbaImage::from_raw(image.width as u32, image.height as u32, image.bytes.into_owned())
                .ok_or_else(|| anyhow::anyhow!("Bild in der Zwischenablage ist unlesbar"))?;
            let mut png = std::io::Cursor::new(Vec::new());
            rgba.write_to(&mut png, image::ImageFormat::Png)?;
            self.library.add_image_bytes(&png.into_inner(), "png")
        })();
        if let Some(file) = self.report(result) {
            self.place_image(file);
        }
    }

    fn show(&mut self, label: Label, name: String) {
        let paged = !self.pages.is_empty();
        self.label = label;
        self.name = name;
        self.values.clear();
        self.selected = None;
        self.series = false;
        self.pages.clear();
        self.only_page = false;
        self.adopted = self.label.clone();
        self.focus_text = true;
        self.delete_armed = false;
        // Undo cannot bring the pages back, so it starts over.
        if paged {
            self.reset_edits();
        }
    }

    fn report<T>(&mut self, result: anyhow::Result<T>) -> Option<T> {
        result.map_err(|e| self.fail(format!("{e:#}"))).ok()
    }

    /// A free name taken from what was typed or what is on the label.
    fn proposed_name(&self) -> String {
        let from_label = self.label.objects.iter().find_map(|o| match &o.kind {
            Kind::Text { text, .. } => text.lines().next().map(String::from),
            _ => None,
        });
        let typed = suggest::split(self.typed()).0;
        let base = if typed.is_empty() { from_label.unwrap_or_default() } else { typed };
        let base = crate::library::safe_name(&base).unwrap_or_else(|_| "Etikett".into());
        let base: String = base.chars().take(60).collect();
        let mut name = base.clone();
        let mut n = 2;
        while self.library.exists(&name) {
            name = format!("{base} {n}");
            n += 1;
        }
        name
    }

    fn save(&mut self) {
        if self.name.trim().is_empty() {
            self.name = self.proposed_name();
        }
        let pinned = self.pinned();
        let result = self.library.save(&self.name, &self.label);
        if let Some(name) = self.report(result) {
            self.ok(format!("„{name}“ gespeichert"));
            self.refresh();
            // Reload: pictures now point into the library.
            if let Ok(label) = self.library.load(&name) {
                self.label = label;
            }
            if !pinned {
                self.adopted = self.label.clone();
            }
            self.name = name;
            self.quiet();
        }
    }

    /// The labels the print button produces: every page, or one, or one per line in series mode.
    fn jobs(&self) -> Vec<Label> {
        let mut jobs = self.raw_jobs();
        // {nr} counts on across all printed labels: every label takes the copies of the ones before.
        let mut used = 0i64;
        for job in &mut jobs {
            job.numbering.start = job.numbering.start.saturating_add(job.numbering.step.saturating_mul(used));
            used += self.copies as i64;
        }
        jobs
    }

    fn raw_jobs(&self) -> Vec<Label> {
        let date = today();
        if self.pages.len() > 1 && !self.only_page {
            let shown = |i, page| if i == self.page { &self.label } else { page };
            return self.pages.iter().enumerate().map(|(i, page)| shown(i, page).filled_open(&self.values, &date)).collect();
        }
        let fields = self.label.fields();
        if !self.series {
            return vec![self.label.filled_open(&self.values, &date)];
        }
        if let Some(first) = fields.first() {
            self.values
                .get(first)
                .map(|v| v.as_str())
                .unwrap_or("")
                .lines()
                .filter(|l| !l.trim().is_empty())
                .map(|line| {
                    let mut values = self.values.clone();
                    values.insert(first.clone(), line.into());
                    self.label.filled_open(&values, &date)
                })
                .collect()
        } else if let Some((i, text)) = self.text_target().and_then(|i| match &self.label.objects.get(i)?.kind {
            Kind::Text { text, .. } => Some((i, text)),
            _ => None,
        }) {
            text.lines()
                .filter(|l| !l.trim().is_empty())
                .map(|line| {
                    let mut label = self.label.clone();
                    if let Kind::Text { text, .. } = &mut label.objects[i].kind {
                        *text = line.into();
                    }
                    label.filled_open(&self.values, &date)
                })
                .collect()
        } else {
            Vec::new()
        }
    }

    /// Enter and the button: start the countdown, or send now when it already runs.
    fn request_print(&mut self, ctx: &egui::Context) {
        if self.printing.is_some() {
            return;
        }
        if self.armed.is_some() {
            self.flush_print(ctx);
        } else if self.printer_ok == Some(false) {
            self.fail("Drucker nicht verbunden – ist der QL-700 eingeschaltet und per USB angeschlossen?");
        } else if self.jobs().is_empty() {
            self.fail("Nichts zu drucken");
        } else {
            self.notice = None;
            self.armed = Some(Armed { deadline: Instant::now() + PRINT_DELAY, seen: (self.label.clone(), self.values.clone()) });
        }
    }

    fn cancel_print(&mut self, why: &str) {
        self.armed = None;
        self.ok(why);
    }

    /// Send when the time is up; a label changed meanwhile is not what was meant to print.
    fn tick_print(&mut self, ctx: &egui::Context) {
        let Some(armed) = &self.armed else { return };
        if armed.seen != (self.label.clone(), self.values.clone()) {
            self.cancel_print("Druck abgebrochen, weil das Etikett geändert wurde");
        } else if let Some(left) = armed.deadline.checked_duration_since(Instant::now()) {
            ctx.request_repaint_after(left.min(Duration::from_millis(200)));
        } else {
            self.flush_print(ctx);
        }
    }

    /// Print on a thread: the queue check can take seconds. The thread makes its own
    /// renderer and notes each printed label in the history.
    fn flush_print(&mut self, ctx: &egui::Context) {
        self.armed = None;
        let jobs = self.jobs();
        if jobs.is_empty() {
            self.fail("Nichts zu drucken");
            return;
        }
        let (tx, rx) = mpsc::channel();
        let (printer, library, copies, cut, ctx) = (self.printer, self.library.clone(), self.copies, self.cut, ctx.clone());
        std::thread::spawn(move || {
            let mut renderer = Renderer::new(library.image_dir());
            let (mut done, mut error) = (0, None);
            for job in &jobs {
                if let Err(e) = printer(&mut renderer, job, copies, cut) {
                    error = Some(format!("{e:#}"));
                    break;
                }
                done += 1;
                if let Err(e) = history::record_with(&library, job, copies, cut) {
                    eprintln!("Warnung: Verlauf nicht gespeichert: {e:#}");
                }
            }
            let _ = tx.send(Printed { done, total: jobs.len(), copies, error });
            ctx.request_repaint();
        });
        self.printing = Some(rx);
    }

    fn poll_print(&mut self) {
        let Some(job) = &self.printing else { return };
        match job.try_recv() {
            Ok(printed) => self.print_done(printed),
            Err(mpsc::TryRecvError::Disconnected) => {
                self.printing = None;
                self.fail("Der Druck wurde unerwartet beendet");
            }
            Err(mpsc::TryRecvError::Empty) => {}
        }
    }

    fn print_done(&mut self, printed: Printed) {
        self.printing = None;
        if printed.done > 0 {
            self.history = history::recent(&self.library);
            self.history_pictures.clear();
        }
        match printed.error {
            Some(e) => self.fail(format!("{e} ({} von {} gedruckt)", printed.done, printed.total)),
            None => {
                let mut text = format!("{} Etikett(en) an den Drucker geschickt", printed.total * printed.copies as usize);
                if self.label.uses_nr() {
                    // The next print continues where this one stopped.
                    let n = &mut self.label.numbering;
                    n.start = n.start.saturating_add(n.step.saturating_mul((printed.total * printed.copies as usize) as i64));
                    self.adopted.numbering.start = n.start;
                    text.push_str(&format!(" – nächste Nummer: {}", n.format(0)));
                    self.quiet();
                }
                self.ok(text);
                self.copies = 1;
                // Typing on must not set the quantity again.
                if suggest::quantity(&self.input).1.is_some() {
                    self.input = self.typed().to_string();
                }
            }
        }
    }

    /// Ask for the printer on a thread: the check runs external tools.
    fn poll_printer(&mut self, ctx: &egui::Context) {
        let rx = self.printer_rx.get_or_insert_with(|| {
            let (tx, rx) = mpsc::channel();
            let ctx = ctx.clone();
            std::thread::spawn(move || {
                let mut last = None;
                loop {
                    let ok = std::env::var_os("OPENLABELR_DRY_RUN").is_some() || crate::print::status().connected;
                    // Wake the window only when something changed.
                    if last != Some(ok) {
                        last = Some(ok);
                        if tx.send(ok).is_err() {
                            break;
                        }
                        ctx.request_repaint();
                    }
                    std::thread::sleep(PRINTER_POLL);
                }
            });
            rx
        });
        while let Ok(ok) = rx.try_recv() {
            self.printer_ok = Some(ok);
        }
    }

    fn open_file(&mut self, path: &Path) {
        let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        if ext == "lbx" {
            let result = ops::import_lbx(&self.library, &self.renderer, path);
            if let Some((name, warnings)) = self.report(result) {
                self.refresh();
                if let Ok(label) = self.library.load(&name) {
                    self.show(label, name.clone());
                }
                self.ok(if warnings.is_empty() { format!("„{name}“ importiert") } else { format!("„{name}“: {}", warnings.join("; ")) });
            }
        } else if ext == "pdf" {
            let result = ops::file_labels(&self.library, path, &self.label.media);
            if let Some(labels) = self.report(result) {
                match labels.as_slice() {
                    [] => {}
                    [only] => {
                        if let Some(Kind::Image { file, .. }) = only.objects.first().map(|o| o.kind.clone()) {
                            self.place_image(file);
                        }
                    }
                    _ => self.load_pages(labels),
                }
            }
        } else {
            let result = self.library.add_image(path);
            if let Some(file) = self.report(result) {
                self.place_image(file);
            }
        }
    }

    /// A blank label and the cursor in the input line.
    fn new_blank(&mut self) {
        self.show(self.fresh(), String::new());
        self.input.clear();
        self.tiles.clear();
        self.preferred.clear();
        self.focus_input = true;
        self.focus_text = false;
    }

    /// Put a stored or printed label in the editor, replacing whatever the input line made.
    fn load_label(&mut self, label: Label, name: String) {
        self.format = Format::of(&label);
        self.show(label, name);
        self.input.clear();
        self.tiles.clear();
        self.preferred.clear();
        self.focus_input = false;
        self.notice = None;
    }

    /// Show the first page of a PDF and keep all of them for printing.
    fn load_pages(&mut self, labels: Vec<Label>) {
        let first = labels[0].clone();
        self.load_label(first, String::new());
        self.focus_text = false;
        self.pages = labels;
        self.page = 0;
        self.reset_edits();
    }

    fn goto_page(&mut self, page: usize) {
        self.pages[self.page] = self.label.clone();
        self.page = page;
        self.label = self.pages[page].clone();
        self.adopted = self.label.clone();
        self.selected = None;
        self.reset_edits();
    }

    /// Give the other pages the medium and orientation chosen for this one.
    fn align_pages(&mut self) {
        for page in self.pages.iter_mut().enumerate().filter(|(i, _)| *i != self.page).map(|(_, page)| page) {
            let Some(Kind::Image { file, .. }) = page.objects.first().map(|o| o.kind.clone()) else { continue };
            let Ok(mut fresh) = ops::picture_label(&self.library, file, &self.label.media) else { continue };
            if fresh.orientation != self.label.orientation {
                let o = &mut fresh.objects[0];
                std::mem::swap(&mut o.w, &mut o.h);
                fresh.orientation = self.label.orientation;
            }
            fresh.flag = self.label.flag;
            fresh.fold = self.label.fold;
            *page = fresh;
        }
    }

    fn pager(&mut self, ui: &mut egui::Ui) {
        let total = self.pages.len();
        if total < 2 {
            return;
        }
        let mut goto = None;
        ui.horizontal(|ui| {
            if ui.add_enabled(self.page > 0, egui::Button::new("<")).clicked() {
                goto = Some(self.page - 1);
            }
            ui.label(format!("Seite {} von {total}", self.page + 1));
            if ui.add_enabled(self.page + 1 < total, egui::Button::new(">")).clicked() {
                goto = Some(self.page + 1);
            }
            if ui.checkbox(&mut self.only_page, "nur diese Seite").changed() && self.armed.is_some() {
                self.cancel_print("Druck abgebrochen, weil sich die Auswahl geändert hat");
            }
        });
        if let Some(page) = goto {
            self.goto_page(page);
        }
    }

    fn side_panel(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.tab, Tab::Templates, "Vorlagen").on_hover_text("⌘1");
            ui.selectable_value(&mut self.tab, Tab::History, "Verlauf").on_hover_text("⌘2");
        });
        ui.separator();
        match self.tab {
            Tab::Templates => self.templates_panel(ui),
            Tab::History => self.history_panel(ui),
        }
    }

    fn templates_panel(&mut self, ui: &mut egui::Ui) {
        let search = ui.add(egui::TextEdit::singleline(&mut self.search).id(egui::Id::new("search")).hint_text("Suchen  ⌘F"));
        if std::mem::take(&mut self.focus_search) {
            search.request_focus();
        }
        ui.horizontal(|ui| {
            if ui.button("+ Neu").on_hover_text("⌘N").clicked() {
                self.new_blank();
            }
            if ui.button("Importieren…").clicked() {
                self.import();
            }
        });
        ui.separator();
        let needle = self.search.to_lowercase();
        let found: Vec<&(String, Label)> = self.stored.iter().filter(|(n, _)| n.to_lowercase().contains(&needle)).collect();
        let cell = ((ui.available_width() - ui.spacing().item_spacing.x) / 2.0).floor();
        let mut chosen = None;
        let mut start = None;
        let mut finish = None;
        egui::ScrollArea::vertical().show(ui, |ui| {
            for row in found.chunks(2) {
                ui.horizontal(|ui| {
                    for (name, label) in row {
                        if !self.thumbnails.contains_key(name) {
                            if let Some(picture) = picture(ui.ctx(), &mut self.renderer, label, name) {
                                self.thumbnails.insert(name.clone(), picture);
                            }
                        }
                        let selected = *name == self.name;
                        ui.vertical(|ui| {
                            ui.set_width(cell);
                            ui.set_min_height(THUMB_HEIGHT + CAPTION_HEIGHT + ui.spacing().item_spacing.y);
                            let room = egui::vec2(cell, THUMB_HEIGHT);
                            let r = match self.thumbnails.get(name) {
                                Some(texture) => thumbnail(ui, texture, room, selected).on_hover_ui(|ui| {
                                    let size = texture.size_vec2();
                                    ui.add(egui::Image::new((texture.id(), size * (PREVIEW_WIDTH / size.x).min(PREVIEW_WIDTH / size.y))));
                                    ui.label(name);
                                }),
                                None => ui.allocate_response(room, egui::Sense::click()),
                            };
                            if r.clicked() {
                                chosen = Some(name.clone());
                            }
                            r.context_menu(|ui| rename_item(ui, name, &mut start));
                            if let Some((_, text)) = self.renaming.as_mut().filter(|(old, _)| old == name) {
                                let edit = ui.add(egui::TextEdit::singleline(text).id(egui::Id::new(("rename", name))).desired_width(cell));
                                if std::mem::take(&mut self.focus_rename) {
                                    edit.request_focus();
                                }
                                let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                                finish = if enter {
                                    Some(Some((name.clone(), text.clone())))
                                } else if ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) || (edit.lost_focus() && !self.focus_rename) {
                                    Some(None)
                                } else {
                                    None
                                };
                            } else {
                                ui.allocate_ui(egui::vec2(cell, CAPTION_HEIGHT), |ui| {
                                    let r = ui.add(egui::Label::new(egui::RichText::new(name).small().strong().color(if selected { BLUE } else { ui.visuals().text_color() })).truncate().sense(egui::Sense::click()));
                                    let r = r.on_hover_text(format!("{name}\nDoppelklick benennt um"));
                                    if r.double_clicked() {
                                        start = Some(name.clone());
                                    } else if r.clicked() {
                                        chosen = Some(name.clone());
                                    }
                                    r.context_menu(|ui| rename_item(ui, name, &mut start));
                                });
                            }
                        });
                    }
                });
            }
        });
        if let Some(name) = start {
            self.renaming = Some((name.clone(), name));
            self.focus_rename = true;
        }
        match finish {
            Some(Some((old, new))) => self.rename_template(&old, &new),
            Some(None) => self.renaming = None,
            None => {}
        }
        if let Some(name) = chosen {
            let result = self.library.load(&name);
            if let Some(label) = self.report(result) {
                self.load_label(label, name);
            }
        }
    }

    /// Rename a stored template and keep the loaded name in step.
    fn rename_template(&mut self, old: &str, new: &str) {
        self.renaming = None;
        if new.trim() == old {
            return;
        }
        let result = self.library.rename(old, new);
        if let Some(name) = self.report(result) {
            for current in [&mut self.name, &mut self.mark.name] {
                if current == old {
                    *current = name.clone();
                }
            }
            self.refresh();
            self.ok(format!("Umbenannt in „{name}“"));
        }
    }

    fn history_panel(&mut self, ui: &mut egui::Ui) {
        if self.history.is_empty() {
            ui.label("Noch nichts gedruckt.");
            return;
        }
        const ROW: f32 = 92.0;
        let mut chosen = None;
        let mut again = None;
        egui::ScrollArea::vertical().show_rows(ui, ROW, self.history.len(), |ui, rows| {
            for i in rows {
                let entry = &self.history[i];
                if !self.history_pictures.contains_key(&i) {
                    if let Some(picture) = picture(ui.ctx(), &mut self.renderer, &entry.label, &format!("history-{i}")) {
                        self.history_pictures.insert(i, picture);
                    }
                }
                ui.allocate_ui(egui::vec2(ui.available_width(), ROW), |ui| {
                    ui.vertical(|ui| {
                        if let Some(texture) = self.history_pictures.get(&i) {
                            let r = thumbnail(ui, texture, egui::vec2(ui.available_width(), 54.0), false).on_hover_text(history::title(&entry.label));
                            chosen = chosen.or(r.clicked().then_some(i));
                        }
                        ui.horizontal(|ui| {
                            let copies = if entry.copies > 1 { format!(" · x{}", entry.copies) } else { String::new() };
                            ui.label(egui::RichText::new(format!("{}{copies}", entry.printed_at)).small());
                            if ui.small_button("Nochmal").clicked() {
                                again = Some(i);
                            }
                        });
                    });
                });
            }
        });
        if let Some(i) = chosen.or(again) {
            self.open_entry(i, again.is_some(), ui.ctx());
        }
    }

    /// Load a printed label into the editor; `again` also starts the print countdown.
    fn open_entry(&mut self, index: usize, again: bool, ctx: &egui::Context) {
        let entry = self.history[index].clone();
        self.load_label(entry.label, String::new());
        if again {
            self.copies = entry.copies;
            self.cut = entry.cut;
            self.request_print(ctx);
        }
    }

    /// Add a new object of this kind and select it.
    fn insert(&mut self, what: Insert) {
        let (cw, ch) = self.renderer.canvas_pt(&self.label).unwrap_or((200.0, 70.0));
        let add = match what {
            Insert::Text => Some(match new_label(&self.label.media).objects.remove(0).kind {
                k @ Kind::Text { .. } => Object { x: 4.0, y: 4.0, w: cw * 0.6, h: ch * 0.4, rotation: 0.0, kind: k },
                _ => unreachable!("a text label holds text"),
            }),
            Insert::Frame => Some(Object { x: 1.0, y: 1.0, w: cw - 2.0, h: ch - 2.0, rotation: 0.0, kind: Kind::rect(1.5, 4.0) }),
            Insert::Line => Some(new_line((cw, ch))),
            Insert::Code => {
                let side = (ch - 8.0).clamp(20.0, 90.0);
                Some(Object { x: 4.0, y: 4.0, w: side, h: side, rotation: 0.0, kind: Kind::Code { data: "https://".into(), symbology: Symbology::Qr } })
            }
            Insert::Image => rfd::FileDialog::new().add_filter("Bild oder PDF", &["png", "jpg", "jpeg", "bmp", "gif", "pdf"]).pick_file().and_then(|file| {
                let result = self.library.add_image(&file);
                self.report(result).map(|file| Object { x: 4.0, y: 4.0, w: ch - 8.0, h: ch - 8.0, rotation: 0.0, kind: Kind::image(file) })
            }),
            Insert::Paste => {
                self.paste();
                None
            }
        };
        if let Some(object) = add {
            self.add_object(object);
            self.focus_text = true;
        }
    }

    fn insert_symbol(&mut self, code: u32) {
        let (cw, ch) = self.renderer.canvas_pt(&self.label).unwrap_or((200.0, 70.0));
        let side = (ch.min(cw) - 8.0).max(8.0);
        let kind = Kind::Symbol { font: symbols::FONT.into(), code };
        self.add_object(Object { x: 4.0, y: 4.0, w: side, h: side, rotation: 0.0, kind });
    }

    /// A click in the object list: select, or deselect when it was the selected one.
    fn pick(&mut self, index: usize) {
        self.selected = if self.selected == Some(index) { None } else { Some(index) };
    }

    fn object_action(&mut self, action: ObjectAction) {
        match action {
            ObjectAction::Front => self.move_selected(true),
            ObjectAction::Back => self.move_selected(false),
            ObjectAction::Duplicate => self.duplicate_selected(),
            ObjectAction::Delete => self.remove_selected(),
        }
    }

    /// "Einfügen": one grid of equal buttons.
    fn insert_section(&mut self, ui: &mut egui::Ui) {
        ui.label(egui::RichText::new("Einfügen").heading());
        let gap = ui.spacing().item_spacing;
        let width = ((ui.available_width() - 2.0 * gap.x) / 3.0).floor();
        let size = egui::vec2(width, 28.0);
        let mut what = None;
        egui::Grid::new("insert").num_columns(3).spacing(gap).show(ui, |ui| {
            let items = [(Icon::Text, "Text", Insert::Text), (Icon::Frame, "Rahmen", Insert::Frame), (Icon::Line, "Linie", Insert::Line), (Icon::Code, "Code", Insert::Code), (Icon::Image, "Bild", Insert::Image)];
            for (i, (icon, word, insert)) in items.into_iter().enumerate() {
                if tool_button(ui, size, icon, word, true).clicked() {
                    what = Some(insert);
                }
                if i == 2 {
                    ui.end_row();
                }
            }
            let button = tool_button(ui, size, Icon::Symbol, "Symbol", true);
            egui::Popup::from_toggle_button_response(&button).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).width(300.0).show(|ui| self.symbol_picker(ui));
            ui.end_row();
        });
        if tool_button(ui, egui::vec2(ui.available_width(), 28.0), Icon::Paste, "Aus Zwischenablage", true).on_hover_text("Bild oder Datei aus der Zwischenablage einsetzen (⌘V)").clicked() {
            what = Some(Insert::Paste);
        }
        if let Some(what) = what {
            self.insert(what);
        }
    }

    fn symbol_picker(&mut self, ui: &mut egui::Ui) {
        ui.add(egui::TextEdit::singleline(&mut self.symbol_search).hint_text("Suchen, z. B. Werkzeug, Apfel").desired_width(f32::INFINITY));
        let codes: Vec<u32> = if self.symbol_search.trim().is_empty() {
            symbols::SYMBOLS.iter().map(|(code, _)| *code).collect()
        } else {
            let needle = self.symbol_search.to_lowercase();
            let mut codes = symbols::find(&needle);
            codes.extend(symbols::SYMBOLS.iter().filter(|(_, words)| words.contains(needle.trim())).map(|(code, _)| *code));
            codes.dedup();
            codes
        };
        let mut chosen = None;
        egui::ScrollArea::vertical().id_salt("symbols").max_height(220.0).show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                for code in codes {
                    if !self.symbol_pictures.contains_key(&code) {
                        if let Ok(bitmap) = self.renderer.symbol(symbols::FONT, code, 18.0) {
                            let name = format!("symbol-{code}");
                            self.symbol_pictures.insert(code, upload(ui.ctx(), &name, &bitmap));
                        }
                    }
                    if let Some(texture) = self.symbol_pictures.get(&code) {
                        if thumbnail(ui, texture, egui::vec2(34.0, 34.0), false).clicked() {
                            chosen = Some(code);
                        }
                    }
                }
            });
        });
        if let Some(code) = chosen {
            self.insert_symbol(code);
            ui.close();
        }
    }

    /// "Objekte": every object of the label, the front one on top, and the tools for the selected one.
    fn objects_section(&mut self, ui: &mut egui::Ui) {
        let heading = ui.label(egui::RichText::new("Objekte").heading());
        // A new selection brings the list and the options below it into view.
        if std::mem::replace(&mut self.scrolled_to, self.selected) != self.selected && self.selected.is_some() {
            heading.scroll_to_me(Some(egui::Align::TOP));
        }
        let mut clicked = None;
        egui::Frame::new().stroke(ui.visuals().widgets.noninteractive.bg_stroke).corner_radius(6.0).inner_margin(2.0).show(ui, |ui| {
            egui::ScrollArea::vertical().id_salt("objects").max_height(180.0).auto_shrink([false, true]).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                for (i, o) in self.label.objects.iter().enumerate().rev() {
                    if object_row(ui, o, self.selected == Some(i)).clicked() {
                        clicked = Some(i);
                    }
                }
            });
        });
        if let Some(i) = clicked {
            self.pick(i);
            // The click happened right here; nothing to scroll to.
            self.scrolled_to = self.selected;
        }
        let Some(at) = self.selected.filter(|i| *i < self.label.objects.len()) else {
            ui.add_space(4.0);
            ui.label(egui::RichText::new("Objekt anklicken, um es zu ändern – auf dem Etikett oder hier in der Liste.").weak());
            return;
        };
        let count = self.label.objects.len();
        let size = egui::vec2(32.0, 26.0);
        let mut action = None;
        ui.horizontal(|ui| {
            let tools = [
                (Icon::Front, "Nach vorn: über alle anderen legen", at + 1 < count, ObjectAction::Front),
                (Icon::Back, "Nach hinten: unter alle anderen legen", at > 0, ObjectAction::Back),
                (Icon::Copy, "Duplizieren (⌘D)", true, ObjectAction::Duplicate),
                (Icon::Trash, "Löschen (Entf) – das letzte Objekt bleibt", count > 1, ObjectAction::Delete),
            ];
            for (icon, tip, enabled, what) in tools {
                if tool_button(ui, size, icon, "", enabled).on_hover_text(tip).clicked() && enabled {
                    action = Some(what);
                }
            }
        });
        if let Some(action) = action {
            self.object_action(action);
        }
    }

    /// The options of the selected object, most used first; position and size last and folded away.
    fn properties(&mut self, ui: &mut egui::Ui) {
        let canvas = self.renderer.canvas_pt(&self.label).unwrap_or((200.0, 70.0));
        // The problem of a code is judged on what it will print, placeholders filled.
        let code_problem = self.selected.and_then(|i| {
            let shown = self.label.filled(&self.values, &today());
            let o = shown.objects.get(i)?;
            match &o.kind {
                Kind::Code { data, symbology } => code::problem(data, *symbology, o.w, o.h),
                _ => None,
            }
        });
        let fields_empty = self.label.fields().is_empty();
        let newline = KeyboardShortcut::new(Modifiers::SHIFT, Key::Enter);
        let enter = ui.input(|i| i.modifiers.is_none() && i.events.iter().any(|e| matches!(e, egui::Event::Key { key: Key::Enter, pressed: true, repeat: false, .. })));
        let mut print = false;
        let Some(o) = self.selected.and_then(|i| self.label.objects.get_mut(i)) else { return };
        ui.add_space(4.0);
        match &mut o.kind {
            Kind::Text { text, font, bold, italic, size, auto_fit, align, invert, underline, valign, line_spacing, spacing } => {
                group(ui, "Inhalt");
                let id = egui::Id::new(LABEL_TEXT);
                let r = ui.add(egui::TextEdit::multiline(text).id(id).desired_rows(3).desired_width(f32::INFINITY).return_key(newline));
                if self.focus_text && fields_empty {
                    r.request_focus();
                    // Select all, so typing replaces the template's text.
                    let mut state = egui::TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
                    let end = egui::text::CCursor::new(text.chars().count());
                    state.cursor.set_char_range(Some(egui::text::CCursorRange::two(egui::text::CCursor::new(0), end)));
                    state.store(ui.ctx(), id);
                    self.focus_text = false;
                }
                print |= enter && r.has_focus();
                ui.horizontal(|ui| {
                    ui.menu_button("Feld einfügen", |ui| {
                        for (name, placeholder) in FIELDS {
                            if ui.button(name).clicked() {
                                text.push_str(placeholder);
                                ui.close();
                            }
                        }
                    })
                    .response
                    .on_hover_text("Platzhalter wie {datum} werden beim Drucken zum heutigen Datum usw.");
                    ui.label(egui::RichText::new("Shift+Enter: neue Zeile").small().weak());
                });

                group(ui, "Schrift");
                grid(ui, "font", |ui| {
                    ui.label("Schriftart");
                    egui::ComboBox::from_id_salt("font").width(ui.available_width() - 8.0).height(380.0).selected_text(font.clone()).show_ui(ui, |ui| {
                        // Every family is shown in its own font.
                        let row = egui::vec2(ui.available_width().max(280.0), 28.0);
                        for family in &self.families {
                            let (rect, response) = ui.allocate_exact_size(row, egui::Sense::click());
                            if ui.is_rect_visible(rect) {
                                let visuals = ui.style().interact_selectable(&response, font == family);
                                if font == family || response.hovered() {
                                    ui.painter().rect_filled(rect, 4.0, visuals.weak_bg_fill);
                                }
                                // Twice the row's height in pixels keeps the letters smooth.
                                let texture = self.font_pictures.entry(family.clone()).or_insert_with(|| {
                                    let b = self.renderer.font_sample(family, 56);
                                    let ink: Vec<egui::Color32> = b.pixels.iter().map(|p| egui::Color32::from_white_alpha(255 - p)).collect();
                                    ui.ctx().load_texture(format!("font-{family}"), egui::ColorImage::new([b.width as usize, b.height as usize], ink), egui::TextureOptions::LINEAR)
                                });
                                let size = texture.size_vec2() * (row.y / texture.size_vec2().y);
                                let at = egui::Rect::from_min_size(rect.min + egui::vec2(6.0, 0.0), size).intersect(rect);
                                let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(at.width() / size.x, 1.0));
                                ui.painter().image(texture.id(), at, uv, visuals.text_color());
                            }
                            if response.on_hover_text(family).clicked() {
                                *font = family.clone();
                            }
                        }
                    });
                    ui.end_row();
                    ui.label("Größe");
                    ui.horizontal(|ui| {
                        ui.add_enabled(!*auto_fit, egui::DragValue::new(size).range(4.0..=400.0).suffix(" pt"));
                        ui.checkbox(auto_fit, "Automatisch").on_hover_text("Die Schrift füllt das Feld so groß wie möglich.");
                    });
                    ui.end_row();
                    ui.label("Auszeichnung");
                    let styles = [(Icon::Bold, "Fett"), (Icon::Italic, "Kursiv"), (Icon::Underline, "Unterstrichen")];
                    if let Some(i) = segments(ui, 3.0 * 36.0, &styles, |i| [*bold, *italic, *underline][i]) {
                        let flag = [&mut *bold, &mut *italic, &mut *underline].into_iter().nth(i);
                        if let Some(flag) = flag {
                            *flag = !*flag;
                        }
                    }
                    ui.end_row();
                });

                group(ui, "Ausrichtung");
                grid(ui, "align", |ui| {
                    ui.label("Waagerecht");
                    let items = [(Icon::Horiz(0), "Linksbündig"), (Icon::Horiz(1), "Zentriert"), (Icon::Horiz(2), "Rechtsbündig")];
                    if let Some(i) = segments(ui, 3.0 * 44.0, &items, |i| *align == [Align::Left, Align::Center, Align::Right][i]) {
                        *align = [Align::Left, Align::Center, Align::Right][i];
                    }
                    ui.end_row();
                    ui.label("Senkrecht");
                    let items = [(Icon::Vert(0), "Oben"), (Icon::Vert(1), "Mittig"), (Icon::Vert(2), "Unten")];
                    if let Some(i) = segments(ui, 3.0 * 44.0, &items, |i| *valign == [VAlign::Top, VAlign::Middle, VAlign::Bottom][i]) {
                        *valign = [VAlign::Top, VAlign::Middle, VAlign::Bottom][i];
                    }
                    ui.end_row();
                });

                group(ui, "Stil");
                ui.checkbox(invert, "Weiß auf Schwarz");

                ui.add_space(4.0);
                egui::CollapsingHeader::new(egui::RichText::new("Abstände").size(12.5).strong().color(ui.visuals().weak_text_color())).id_salt("spacing").default_open(false).show(ui, |ui| {
                    grid(ui, "spacing", |ui| {
                        ui.label("Zeilenabstand");
                        ui.add(egui::DragValue::new(line_spacing).range(0.7..=2.0).speed(0.01).fixed_decimals(2));
                        ui.end_row();
                        ui.label("Zeichenabstand");
                        ui.add(egui::DragValue::new(spacing).range(-1.0..=10.0).speed(0.05).fixed_decimals(1).suffix(" pt"));
                        ui.end_row();
                    });
                });
            }
            Kind::Rect { stroke, radius, style, fill, shape } => {
                group(ui, "Form");
                let items = [(Icon::Word("Rechteck"), "Rechteck"), (Icon::Word("Ellipse"), "Ellipse")];
                if let Some(i) = segments(ui, ui.available_width(), &items, |i| *shape == [Shape::Rect, Shape::Ellipse][i]) {
                    *shape = [Shape::Rect, Shape::Ellipse][i];
                }
                group(ui, "Linie");
                stroke_grid(ui, stroke, style);
                if *shape == Shape::Rect {
                    group(ui, "Ecken");
                    grid(ui, "corners", |ui| {
                        ui.label("Radius");
                        ui.horizontal(|ui| {
                            mm_field(ui, radius, 0.0..=20.0);
                            for (name, mm) in [("Eckig", 0.0), ("Rund", 2.0)] {
                                if ui.small_button(name).clicked() {
                                    *radius = edit::to_pt(mm);
                                }
                            }
                        });
                        ui.end_row();
                    });
                }
                group(ui, "Füllung");
                ui.checkbox(fill, "Gefüllt (schwarz)");
            }
            Kind::Line { stroke, style } => {
                group(ui, "Linie");
                stroke_grid(ui, stroke, style);
            }
            Kind::Code { data, symbology } => {
                group(ui, "Inhalt");
                let field = if *symbology == Symbology::Qr { egui::TextEdit::multiline(data).desired_rows(3) } else { egui::TextEdit::singleline(data) };
                ui.add(field.id(egui::Id::new(CODE_DATA)).desired_width(f32::INFINITY));
                if let Some(problem) = &code_problem {
                    ui.label(egui::RichText::new(problem).color(RED));
                }
                group(ui, "Code");
                grid(ui, "code", |ui| {
                    ui.label("Art");
                    egui::ComboBox::from_id_salt("symbology").width(ui.available_width() - 8.0).selected_text(symbology_name(*symbology)).show_ui(ui, |ui| {
                        for s in [Symbology::Qr, Symbology::Code128, Symbology::Ean13] {
                            ui.selectable_value(symbology, s, symbology_name(s));
                        }
                    });
                    ui.end_row();
                });
            }
            Kind::Image { mode, invert, .. } => {
                group(ui, "Bild");
                grid(ui, "image", |ui| {
                    ui.label("Modus");
                    let name = |m: ImageMode| match m {
                        ImageMode::Auto => "Automatisch",
                        ImageMode::Line => "Strichzeichnung",
                        ImageMode::Photo => "Foto",
                    };
                    egui::ComboBox::from_id_salt("imagemode").width(ui.available_width() - 8.0).selected_text(name(*mode)).show_ui(ui, |ui| {
                        for m in [ImageMode::Auto, ImageMode::Line, ImageMode::Photo] {
                            ui.selectable_value(mode, m, name(m));
                        }
                    });
                    ui.end_row();
                });
                ui.checkbox(invert, "Invertieren");
            }
            Kind::Symbol { .. } => {
                ui.label(egui::RichText::new("Ein Symbol hat keine eigenen Optionen. Größe und Lage stehen unter „Position & Größe“.").weak());
            }
        }

        ui.add_space(8.0);
        egui::CollapsingHeader::new(egui::RichText::new("Position & Größe").size(12.5).strong().color(ui.visuals().weak_text_color())).id_salt("geometry").default_open(false).show(ui, |ui| {
            egui::Grid::new("geometry").num_columns(4).spacing([8.0, 6.0]).show(ui, |ui| {
                ui.label("X");
                mm_field(ui, &mut o.x, f32::NEG_INFINITY..=f32::INFINITY);
                ui.label("Y");
                mm_field(ui, &mut o.y, f32::NEG_INFINITY..=f32::INFINITY);
                ui.end_row();
                ui.label("Breite");
                mm_field(ui, &mut o.w, 2.0..=2800.0);
                ui.label("Höhe");
                mm_field(ui, &mut o.h, 2.0..=2800.0);
                ui.end_row();
            });
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                let width = (ui.available_width() - ui.spacing().item_spacing.x) / 2.0;
                for (text, horizontal) in [("Waagerecht mittig", true), ("Senkrecht mittig", false)] {
                    if ui.add_sized([width, 22.0], egui::Button::new(text)).clicked() {
                        let shift = edit::center_shift(edit::visual(o), canvas, horizontal);
                        if horizontal { o.x += shift } else { o.y += shift }
                    }
                }
            });
            ui.add_space(4.0);
            ui.label("Drehung");
            rotation_row(ui, &mut o.rotation);
        });
        if print {
            self.request_print(ui.ctx());
        }
    }

    /// The window behind the gear: where suggestions come from.
    fn settings_window(&mut self, ctx: &egui::Context) {
        if !self.settings_open {
            return;
        }
        let mut open = true;
        egui::Window::new("Einstellungen").open(&mut open).collapsible(false).resizable(false).default_width(380.0).pivot(egui::Align2::CENTER_CENTER).default_pos(ctx.content_rect().center()).show(ctx, |ui| self.settings_body(ui));
        self.settings_open = open;
    }

    /// Look for a newer release in the background.
    fn check_update(&mut self, ctx: &egui::Context, asked: bool) {
        if self.update_rx.is_some() {
            return;
        }
        // An offer already on the table is not asked for again by the daily look.
        if !asked && matches!(self.update, Update::Available(_)) {
            return;
        }
        if asked {
            self.update = Update::Checking(true);
        } else if self.update == Update::Idle {
            self.update = Update::Checking(false);
        }
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(UpdateNews::Checked(crate::update::check()));
            ctx.request_repaint();
        });
        self.update_rx = Some(rx);
    }

    fn install_update(&mut self, ctx: &egui::Context) {
        let Update::Available(found) = self.update.clone() else { return };
        if self.update_rx.is_some() {
            return;
        }
        self.update = Update::Installing(found.clone());
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(UpdateNews::Installed(crate::update::install(&found)));
            ctx.request_repaint();
        });
        self.update_rx = Some(rx);
    }

    /// The daily look, and what a running check or installation reports.
    fn poll_update(&mut self, ctx: &egui::Context) {
        if let Some(news) = self.update_rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.update_rx = None;
            let asked = self.update == Update::Checking(true);
            match news {
                UpdateNews::Checked(Ok(Some(found))) => self.update = Update::Available(found),
                UpdateNews::Checked(Ok(None)) => self.update = if asked { Update::UpToDate } else { Update::Idle },
                // Being offline is not worth a message unless the user asked.
                UpdateNews::Checked(Err(e)) => self.update = if asked { Update::Failed(format!("{e:#}")) } else { Update::Idle },
                UpdateNews::Installed(Ok(())) => {
                    crate::update::relaunch();
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
                UpdateNews::Installed(Err(e)) => {
                    self.settings_open = true;
                    self.update = Update::Failed(format!("{e:#}"));
                }
            }
        }
        if self.settings.update_off || crate::update::bundle().is_none() {
            return;
        }
        if crate::update::due(self.settings.update_checked, crate::update::now()) {
            self.settings.update_checked = Some(crate::update::now());
            let _ = self.settings.save();
            self.check_update(ctx, false);
        }
        ctx.request_repaint_after(crate::update::WAKE);
    }

    /// A newer release, offered above everything else until taken or put off.
    fn update_banner(&mut self, ui: &mut egui::Ui) {
        let (found, installing) = match &self.update {
            Update::Available(found) => (found.clone(), false),
            Update::Installing(found) => (found.clone(), true),
            _ => return,
        };
        let (mut install, mut later) = (false, false);
        egui::Panel::top("update").show(ui, |ui| {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                if installing {
                    ui.spinner();
                    ui.label(format!("OpenLabelr {} wird geladen und geprüft …", found.version));
                    return;
                }
                ui.label(egui::RichText::new(format!("OpenLabelr {} ist da", found.version)).strong());
                ui.label(egui::RichText::new(format!("(du hast {})", crate::update::current())).weak());
                if found.image.is_some() {
                    install = ui.button("Installieren und neu starten").clicked();
                }
                ui.hyperlink_to(if found.image.is_some() { "Was ist neu" } else { "Zur Release-Seite" }, &found.page);
                later = ui.button("Später").on_hover_text("Morgen wird wieder gefragt.").clicked();
            });
            ui.add_space(4.0);
        });
        if install {
            self.install_update(ui.ctx());
        }
        if later {
            self.update = Update::Idle;
        }
    }

    /// "Updates" in the settings: the switch, a look on demand and what came of it.
    fn update_settings(&mut self, ui: &mut egui::Ui) {
        ui.add_space(10.0);
        ui.label(egui::RichText::new("Updates").heading());
        let mut auto = !self.settings.update_off;
        if ui.checkbox(&mut auto, "Automatisch nach Updates suchen").on_hover_text("Einmal am Tag wird bei GitHub nach einer neuen Version gefragt. Installiert wird erst auf deinen Klick.").changed() {
            self.settings.update_off = !auto;
            let _ = self.settings.save();
        }
        let busy = self.update_rx.is_some();
        let (mut check, mut install) = (false, false);
        ui.horizontal(|ui| {
            check = ui.add_enabled(!busy, egui::Button::new("Jetzt suchen")).clicked();
            match &self.update {
                Update::Checking(_) => {
                    ui.spinner();
                }
                Update::UpToDate => {
                    ui.label(format!("Version {} ist aktuell.", crate::update::current()));
                }
                Update::Available(found) => {
                    ui.label(format!("Version {} ist da.", found.version));
                    install = found.image.is_some() && ui.button("Installieren").clicked();
                }
                Update::Installing(_) => {
                    ui.spinner();
                    ui.label("Wird geladen und geprüft …");
                }
                Update::Idle | Update::Failed(_) => {
                    ui.label(egui::RichText::new(format!("Version {}", crate::update::current())).weak());
                }
            }
        });
        if let Update::Failed(reason) = &self.update {
            ui.colored_label(ORANGE, reason);
            ui.hyperlink_to("Zur Release-Seite", crate::update::RELEASES);
        }
        if check {
            self.check_update(ui.ctx(), true);
        }
        if install {
            self.install_update(ui.ctx());
        }
    }

    fn settings_body(&mut self, ui: &mut egui::Ui) {
        ui.label(egui::RichText::new("Vorschläge").heading());
        let weak = |ui: &mut egui::Ui, text: &str| {
            ui.label(egui::RichText::new(text).weak());
        };
        weak(ui, "Layouts und Vorlagen kommen immer. Dazu kannst du zwei Helfer einschalten, einzeln oder beide – jeder liefert eigene Kacheln.");
        let mut changed = false;
        if crate::apple::installed() {
            ui.add_space(4.0);
            let mut on = !self.settings.apple_off;
            changed |= ui.checkbox(&mut on, "Apple Intelligence").changed();
            self.settings.apple_off = !on;
            weak(ui, "Läuft auf diesem Mac, nichts verlässt das Gerät. Erkennt Titel, Zusatz und Symbol.");
        }
        ui.add_space(4.0);
        let mut on = !self.settings.ai_off;
        changed |= ui.checkbox(&mut on, "KI-Dienst").changed();
        self.settings.ai_off = !on;
        weak(ui, "Ein Sprachmodell über das Netz. Entwirft eigene Layouts und führt „Ändern lassen“ aus.");
        if on {
            ui.indent("ai", |ui| {
                ui.label("Adresse (OpenAI-kompatibel)");
                ui.add(egui::TextEdit::singleline(&mut self.settings.ai_base_url).hint_text("http://localhost:11434/v1").desired_width(f32::INFINITY));
                ui.label("Modell");
                ui.add(egui::TextEdit::singleline(&mut self.settings.ai_model).desired_width(f32::INFINITY));
                ui.label("Schlüssel (leer = unverändert)");
                ui.add(egui::TextEdit::singleline(&mut self.ai_key).password(true).desired_width(f32::INFINITY));
                if ui.button("Sichern").clicked() {
                    let mut result = self.settings.save();
                    if result.is_ok() && !self.ai_key.is_empty() {
                        result = settings::set_api_key(&self.ai_key);
                        self.ai_key.clear();
                    }
                    if self.report(result).is_some() {
                        self.ai_down = false;
                        self.ok("KI-Dienst gesichert");
                    }
                }
                if !self.ai_ready() {
                    ui.label(egui::RichText::new("Noch nicht eingerichtet: Adresse und Modell fehlen.").color(RED));
                }
                ui.add_space(4.0);
                ui.label("Wann fragen?");
                changed |= ui.radio_value(&mut self.settings.ai_manual, false, "Beim Tippen, nach kurzer Pause").changed();
                changed |= ui.radio_value(&mut self.settings.ai_manual, true, "Nur auf den Knopf „KI fragen“").changed();
            });
        }
        if changed {
            let result = self.settings.save();
            self.report(result);
        }
        self.update_settings(ui);
    }

    /// Printer state, and the gear that opens the settings window.
    fn printer_line(&mut self, ui: &mut egui::Ui) {
        let (color, text) = match self.printer_ok {
            Some(true) => (GREEN, "Drucker verbunden"),
            Some(false) => (RED, "Drucker nicht verbunden"),
            None => (egui::Color32::GRAY, "Drucker wird gesucht …"),
        };
        ui.horizontal(|ui| {
            let (dot, _) = ui.allocate_exact_size(egui::vec2(12.0, 12.0), egui::Sense::hover());
            ui.painter().circle_filled(dot.center(), 5.0, color);
            ui.label(text);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if tool_button(ui, egui::vec2(30.0, 24.0), Icon::Gear, "", true).on_hover_text("Einstellungen (⌘,)").clicked() {
                    self.settings_open = true;
                }
            });
        });
        if self.printer_ok == Some(false) {
            ui.small("QL-700 einschalten und per USB anschließen.");
        }
    }

    /// Copies, series and the big print button, directly below the preview.
    fn print_row(&mut self, ui: &mut egui::Ui) {
        let waiting = self.armed.is_some();
        let connected = self.printer_ok != Some(false);
        let busy = self.printing.is_some();
        let text = if busy {
            "Druckt …".to_string()
        } else if waiting {
            "Abbrechen  (Esc)".into()
        } else if self.pages.len() > 1 && !self.only_page {
            format!("Alle {} Seiten drucken  (Enter)", self.pages.len())
        } else {
            "Drucken  (Enter)".into()
        };
        let enabled = connected && !busy;
        let mut clicked = false;
        ui.horizontal(|ui| {
            let side = if self.copies > 1 { 420.0 } else { 240.0 };
            let mut button = egui::Button::new(egui::RichText::new(text).size(18.0).strong().color(egui::Color32::WHITE)).min_size(egui::vec2((ui.available_width() - side).max(160.0), 40.0));
            if enabled {
                button = button.fill(BLUE);
            }
            clicked = ui.add_enabled(enabled, button).clicked();
            ui.label("Anzahl");
            ui.add(egui::DragValue::new(&mut self.copies).range(1..=crate::print::MAX_COPIES));
            if self.copies > 1 {
                egui::ComboBox::from_id_salt("cut").selected_text(if self.cut == Cut::Each { "Schnitt: je Etikett" } else { "Schnitt: am Ende" }).show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.cut, Cut::Each, "Nach jedem Etikett schneiden");
                    ui.selectable_value(&mut self.cut, Cut::End, "Erst am Ende schneiden");
                });
            }
            ui.checkbox(&mut self.series, "Serie").on_hover_text("Jede Zeile des Textes wird ein eigenes Etikett – drei Zeilen ergeben drei Etiketten.");
        });
        self.paper_line(ui);
        if self.label.uses_nr() {
            let n = &mut self.label.numbering;
            ui.horizontal(|ui| {
                ui.label("Nummerierung");
                ui.label("Start");
                ui.add(egui::DragValue::new(&mut n.start).range(-1_000_000_000..=1_000_000_000));
                ui.label("Schritt");
                ui.add(egui::DragValue::new(&mut n.step).range(-1000..=1000));
                ui.label("Stellen");
                ui.add(egui::DragValue::new(&mut n.digits).range(0..=12));
            });
            if n.step == 0 {
                n.step = 1;
            }
            ui.small(format!("Erste Nummer {}, danach {}. Nach dem Druck zählt Start weiter.", n.format(0), n.format(1)));
        }
        if self.pages.len() > 1 {
            let note = if self.only_page {
                format!("Gedruckt wird nur Seite {}.", self.page + 1)
            } else {
                format!("Drucken druckt alle {} Seiten, jede {} Mal.", self.pages.len(), self.copies)
            };
            ui.label(egui::RichText::new(note).strong().color(ui.visuals().hyperlink_color));
        }
        if clicked {
            if waiting {
                self.cancel_print("Druck abgebrochen");
            } else {
                self.request_print(ui.ctx());
            }
        }
    }

    /// Roll, cut (strip or band, or the shape of a die-cut label), its free dimension and what it adds up to.
    fn format_section(&mut self, ui: &mut egui::Ui) {
        let m = self.media();
        ui.label(egui::RichText::new("Format").heading());
        ui.label("Rolle");
        let mut new_media = None;
        egui::ComboBox::from_id_salt("media").selected_text(m.title).show_ui(ui, |ui| {
            for other in MEDIA {
                if ui.selectable_label(m.id == other.id, other.title).clicked() && m.id != other.id {
                    new_media = Some(other.id);
                }
            }
        });
        if let Some(id) = new_media {
            let format = self.settings.format(id);
            self.change_format(id, format);
        }
        let m = self.media();
        let mm = |pt: f32| to_mm_round(pt);
        ui.add_space(4.0);
        ui.label(if m.endless() { "Zuschnitt" } else { "Ausrichtung" });
        let (quer, hoch) = if m.endless() {
            let across = mm(m.page_width);
            (
                ("Streifen".to_string(), format!("Text quer über die Rolle · {across} mm breit"), Pic::Strip),
                ("Band".to_string(), format!("Text längs der Rolle · {across} mm hoch"), Pic::Band),
            )
        } else {
            let (long, cross) = (mm(m.page_length.unwrap_or(0.0)), mm(m.page_width));
            (
                (format!("Quer · {long} × {cross} mm"), String::new(), Pic::Wide(long as f32 / cross as f32)),
                (format!("Hoch · {cross} × {long} mm"), String::new(), Pic::Wide(cross as f32 / long as f32)),
            )
        };
        // Streifen (text across the roll) is the portrait label, Band the landscape one; die-cut: Quer is landscape.
        let (first, second) = if m.endless() { (Orientation::Portrait, Orientation::Landscape) } else { (Orientation::Landscape, Orientation::Portrait) };
        let width = (ui.available_width() - ui.spacing().item_spacing.x) / 2.0;
        let mut picked = None;
        ui.horizontal(|ui| {
            for (orientation, (title, caption, pic)) in [(first, quer), (second, hoch)] {
                if format_button(ui, width, self.format.orientation == orientation, pic, &title, &caption).clicked() {
                    picked = Some(orientation);
                }
            }
        });
        if let Some(orientation) = picked.filter(|o| *o != self.format.orientation) {
            self.change_format(&m.id.to_string(), Format { orientation, length: None, ..self.format });
        }

        if m.endless() {
            self.length_row(ui, m);
            self.flag_row(ui, m);
        }
        ui.add_space(6.0);
        // A flag uses the tape for both halves and the wrap around the rod.
        let long = self.renderer.canvas_pt(&self.label).map(|c| self.label.printed_long(edit::long_side(self.label.orientation, c))).unwrap_or(0.0);
        let (pw, ph) = edit::paper_mm(m, self.label.orientation, long);
        ui.label(egui::RichText::new(format!("Etikett: {} × {} mm", edit::fmt_dim(pw), edit::fmt_dim(ph))).size(16.0).strong());
        if m.endless() {
            ui.label(egui::RichText::new(format!("Verbrauch: {} mm Rolle", edit::fmt_dim(crate::print::tape_mm(long)))).size(15.0));
            if self.format.length.is_some_and(|l| l < MIN_TAPE_PT) {
                ui.label("Kürzer als 12,7 mm schneidet der QL-700 nicht; es wird auf 12,7 mm verlängert.");
            }
        }
        if let Ok(c) = self.renderer.canvas_pt(&self.label) {
            ui.label(format!("Bedruckt: {} × {} mm", edit::fmt_dim(edit::to_mm(c.0)), edit::fmt_dim(edit::to_mm(c.1))));
        }
    }

    /// Endless tape: the free dimension (height of a strip, length of a band): presets, a field, automatic.
    fn length_row(&mut self, ui: &mut egui::Ui, m: &'static Media) {
        let strip = self.format.orientation == Orientation::Portrait;
        ui.add_space(4.0);
        ui.label(if strip { "Höhe" } else { "Länge" });
        let presets: [f32; 4] = if strip { [12.0, 17.0, 25.0, 38.0] } else { [50.0, 75.0, 100.0, 150.0] };
        let current = self.renderer.canvas_pt(&self.label).map(|c| edit::long_side(self.label.orientation, c)).unwrap_or(MIN_TAPE_PT);
        let mut chosen = None;
        ui.horizontal_wrapped(|ui| {
            for mm in presets {
                // 12 mm is under the minimum of 12.7 mm and becomes that.
                let pt = edit::to_pt(mm).max(MIN_TAPE_PT);
                let on = self.format.length.is_some_and(|l| (l - pt).abs() < 1.0);
                if ui.selectable_label(on, format!("{mm:.0}")).clicked() {
                    chosen = Some(pt);
                }
            }
        });
        ui.horizontal(|ui| {
            let mut pt = self.format.length.unwrap_or(current);
            let manual = self.format.length.is_some();
            let top = if strip { 300.0 } else { 2800.0 };
            if ui.add_enabled_ui(manual, |ui| mm_field(ui, &mut pt, MIN_TAPE_PT..=top)).inner {
                chosen = Some(pt.clamp(MIN_TAPE_PT, top));
            }
            let mut auto = !manual;
            if ui.checkbox(&mut auto, "Automatisch").on_hover_text(if strip { "Die Höhe richtet sich nach den Zeilen: 15 mm für eine, 24 mm für zwei." } else { "Die Länge richtet sich nach dem Text." }).changed() {
                chosen = Some(if auto { 0.0 } else { current });
            }
        });
        if let Some(pt) = chosen {
            let length = (pt > 0.0).then_some(pt);
            self.change_format(m.id, Format { length, ..self.format });
        }
    }

    /// Endless tape: print the label twice to fold it around a rod, readable from both sides.
    fn flag_row(&mut self, ui: &mut egui::Ui, m: &'static Media) {
        ui.add_space(4.0);
        let mut format = self.format;
        let mut on = format.flag.is_some();
        let mut rod = format.flag.unwrap_or(DEFAULT_ROD_PT);
        let mut changed = ui
            .checkbox(&mut on, "Fahne (beidseitig, um einen Stab)")
            .on_hover_text("Druckt das Etikett zweimal, mit leerem Band für den Stab dazwischen. Um den Stab gelegt und Rücken an Rücken zusammengeklebt ist es von beiden Seiten gleich lesbar.")
            .changed();
        if on {
            ui.horizontal(|ui| {
                for (fold, title, hint) in [
                    (Fold::Vertical, "Nebeneinander", "Faltkante senkrecht: links und rechts dasselbe, der Stab steht."),
                    (Fold::Horizontal, "Übereinander", "Faltkante waagerecht: oben und unten dasselbe, der Stab liegt. Die untere Hälfte wird kopfüber gedruckt, damit sie nach dem Falten richtig steht."),
                ] {
                    if ui.selectable_label(format.fold == fold, title).on_hover_text(hint).clicked() && format.fold != fold {
                        format.fold = fold;
                        changed = true;
                    }
                }
            });
            format.flag = Some(rod);
            ui.horizontal(|ui| {
                ui.label("Stabdicke");
                changed |= mm_field(ui, &mut rod, 0.0..=format.max_rod(m));
            });
            ui.label(if format.flag_along() {
                "Die Hälften folgen aufeinander: das Etikett wird doppelt so lang."
            } else {
                "Das Etikett wird in der Mitte geteilt: jede Hälfte ist halb so breit, kein Band mehr."
            });
        }
        if changed {
            self.change_format(m.id, Format { flag: on.then_some(rod.max(0.0)), ..format });
        }
    }

    /// Paper use of the print job on endless tape, with a warning for very long labels.
    fn paper_line(&mut self, ui: &mut egui::Ui) {
        if !self.media().endless() {
            return;
        }
        let mut each = Vec::new();
        for job in self.jobs() {
            if let Ok(c) = self.renderer.canvas_pt(&job) {
                each.push(job.printed_long(edit::long_side(job.orientation, c)));
            }
        }
        let Some(&first) = each.first() else { return };
        let one = crate::print::tape_mm(first);
        let total: f32 = each.iter().map(|l| crate::print::tape_mm(*l)).sum::<f32>() * self.copies as f32;
        let used = if each.len() == 1 && self.copies > 1 {
            format!("{} × {} mm = {} mm", self.copies, edit::fmt_dim(one), edit::fmt_dim(total))
        } else if each.len() == 1 {
            format!("Verbraucht {} mm", edit::fmt_dim(one))
        } else {
            format!("Verbraucht {} mm für {} Etiketten", edit::fmt_dim(total), each.len() * self.copies as usize)
        };
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new(used).size(15.0));
            let longest = each.iter().cloned().fold(0.0, f32::max);
            if edit::to_mm(longest) > LONG_LABEL_MM {
                ui.label(egui::RichText::new(format!("Langes Etikett: {} mm", edit::fmt_dim(edit::to_mm(longest)))).size(15.0).strong().color(ORANGE));
            }
        });
    }

    fn properties_panel(&mut self, ui: &mut egui::Ui) {
        self.printer_line(ui);
        ui.separator();
        self.format_section(ui);

        ui.separator();
        self.insert_section(ui);

        ui.separator();
        self.objects_section(ui);
        self.properties(ui);

        ui.separator();
        ui.label(egui::RichText::new("Vorlage").heading());
        ui.add(egui::TextEdit::singleline(&mut self.name).hint_text("Name").desired_width(f32::INFINITY));
        ui.horizontal(|ui| {
            if ui.button("Speichern  ⌘S").clicked() {
                self.save();
            }
            if self.templates.contains(&self.name) {
                let text = if self.delete_armed { "Wirklich löschen?" } else { "Löschen" };
                if ui.button(text).clicked() {
                    if self.delete_armed {
                        let result = self.library.delete(&self.name);
                        if self.report(result).is_some() {
                            self.refresh();
                            self.show(self.fresh(), String::new());
                        }
                    } else {
                        self.delete_armed = true;
                    }
                }
            }
        });
        ui.add_space(8.0);
    }

    /// Up and down step through the tiles in reading order while the input line has focus;
    /// left and right stay with the text cursor.
    fn arrow_keys(&mut self, ui: &egui::Ui) {
        let step = ui.input_mut(|i| {
            if !i.modifiers.is_none() {
                return 0;
            }
            i.consume_key(Modifiers::NONE, Key::ArrowDown) as isize - i.consume_key(Modifiers::NONE, Key::ArrowUp) as isize
        });
        if step == 0 {
            return;
        }
        let order: Vec<usize> = self.slots().iter().filter_map(|s| if let Slot::Tile(i) = s { Some(*i) } else { None }).collect();
        let Some(at) = order.iter().position(|i| Some(*i) == self.chosen()) else { return };
        if let Some(next) = at.checked_add_signed(step).and_then(|n| order.get(n)) {
            self.choose(*next);
            self.reveal = true;
        }
    }

    /// ⌘S save, ⌘N new, ⌘P print, ⌘F search templates, ⌘1 and ⌘2 switch the side tab,
    /// ⌘Z and ⇧⌘Z undo and redo. The menu bar runs the same commands.
    fn shortcuts(&mut self, ui: &egui::Ui) {
        let shortcut = |key| ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, key));
        let mut commands = Vec::new();
        if self.owns_undo(ui.ctx()) {
            // Redo first: ⌘Z also matches while Shift is held.
            if ui.input_mut(|i| i.consume_key(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z)) {
                commands.push(Command::Redo);
            } else if shortcut(Key::Z) {
                commands.push(Command::Undo);
            }
        }
        for (key, command) in [(Key::S, Command::Save), (Key::N, Command::New), (Key::P, Command::Print), (Key::F, Command::Find), (Key::Num1, Command::Templates), (Key::Num2, Command::History)] {
            if shortcut(key) {
                commands.push(command);
            }
        }
        if self.selected.is_some() && !ui.ctx().text_edit_focused() && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            self.selected = None;
        }
        commands.extend(self.menu.iter().flat_map(|rx| rx.try_iter()));
        for command in commands {
            self.run_command(ui.ctx(), command);
        }
    }

    /// What a shortcut or a menu item does.
    fn run_command(&mut self, ctx: &egui::Context, command: Command) {
        match command {
            Command::New => self.new_blank(),
            Command::Import => self.import(),
            Command::Save => self.save(),
            Command::Print => self.request_print(ctx),
            Command::Undo if self.owns_undo(ctx) => self.undo(),
            Command::Redo if self.owns_undo(ctx) => self.redo(),
            Command::Undo | Command::Redo => {}
            Command::Duplicate => self.apply_key(KeyAction::Duplicate),
            Command::Paste => self.paste(),
            Command::Templates | Command::Find => {
                self.tab = Tab::Templates;
                self.focus_search = command == Command::Find;
            }
            Command::History => self.tab = Tab::History,
            Command::Settings => self.settings_open = true,
            Command::Update => {
                self.settings_open = true;
                self.check_update(ctx, true);
            }
            Command::Quit => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
        }
    }

    fn import(&mut self) {
        if let Some(files) = rfd::FileDialog::new().add_filter("Vorlagen, Bilder, PDF", &["lbx", "png", "jpg", "jpeg", "bmp", "gif", "pdf"]).pick_files() {
            for file in files {
                self.open_file(&file);
            }
        }
    }

    /// The "what is it for" line and the suggestions below it.
    fn compose(&mut self, ui: &mut egui::Ui) {
        let id = egui::Id::new(INPUT_ID);
        if ui.memory(|m| m.has_focus(id)) {
            self.arrow_keys(ui);
        }
        let enter = ui.input(|i| {
            i.events.iter().any(|e| matches!(e, egui::Event::Key { key: Key::Enter, pressed: true, repeat: false, .. }))
        });
        ui.horizontal(|ui| {
            let button = self.settings.ai_manual && self.ai_ready();
            let width = ui.available_width() - if button { 130.0 } else { 30.0 };
            let field = ui.add(
                egui::TextEdit::singleline(&mut self.input)
                    .id(id)
                    .font(egui::TextStyle::Heading)
                    .hint_text("Was soll drauf?  z. B. Erdbeermarmelade, heute  (x6 = sechs Stück)")
                    .desired_width(width),
            );
            if self.focus_input {
                field.request_focus();
                self.focus_input = false;
            }
            if field.changed() {
                self.input_changed();
                // The label following the typed text is not an edit of its own.
                self.quiet();
            }
            if field.lost_focus() && enter && !self.input.trim().is_empty() {
                self.request_print(ui.ctx());
                field.request_focus();
            }
            if button && ui.button("KI fragen").clicked() && !self.typed().trim().is_empty() && self.ai_job.is_none() {
                self.ai_down = false;
                self.ask_ai(ui.ctx());
            }
            if self.ai_job.is_some() {
                ui.spinner();
            }
        });
        if !self.settings.ai_off && !self.ai_ready() {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("KI-Dienst ist eingeschaltet, aber noch nicht eingerichtet.").small().weak());
                if ui.small_button("Einstellungen …").clicked() {
                    self.settings_open = true;
                }
            });
        }
        if self.pinned() && !self.typed().trim().is_empty() {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("Entwurf angepasst – die Eingabe oben ändert ihn nicht mehr.").color(ui.visuals().hyperlink_color));
                if ui.button("Neu vorschlagen").clicked() {
                    self.propose(false);
                }
            });
        }
        self.tile_grid(ui);
    }

    /// Suggestions as a wrapping grid, two rows high (three when they would not fit into two), scrolling vertically.
    fn tile_grid(&mut self, ui: &mut egui::Ui) {
        let slots = self.slots();
        if slots.is_empty() {
            return;
        }
        let gap = ui.spacing().item_spacing;
        let cols = (((ui.available_width() + gap.x) / (TILE.x + gap.x)) as usize).max(1);
        let cell = TILE.y + gap.y + ui.text_style_height(&egui::TextStyle::Small);
        let selected = self.chosen();
        let reveal = std::mem::take(&mut self.reveal);
        let mut clicked = None;
        let rows = tile_rows(slots.len(), cols);
        egui::ScrollArea::vertical().id_salt("tiles").max_height(rows as f32 * cell + gap.y + 4.0).auto_shrink([false, true]).show(ui, |ui| {
            for row in slots.chunks(cols) {
                ui.horizontal(|ui| {
                    for slot in row {
                        ui.vertical(|ui| match slot {
                            Slot::Tile(i) => {
                                let tile = &mut self.tiles[*i];
                                if tile.picture.is_none() {
                                    tile.picture = picture(ui.ctx(), &mut self.renderer, &tile.label, &format!("tile-{i}"));
                                }
                                if let Some(texture) = &tile.picture {
                                    let r = thumbnail(ui, texture, TILE, selected == Some(*i));
                                    clicked = clicked.or(r.clicked().then_some(*i));
                                    if reveal && selected == Some(*i) {
                                        r.scroll_to_me(None);
                                    }
                                }
                                ui.small(&tile.source);
                            }
                            Slot::Pending(name) => {
                                let (area, _) = ui.allocate_exact_size(TILE, egui::Sense::hover());
                                ui.painter().rect_filled(area, 4.0, ui.visuals().widgets.inactive.weak_bg_fill);
                                ui.painter().rect_stroke(area, 4.0, ui.visuals().widgets.noninteractive.bg_stroke, egui::StrokeKind::Inside);
                                ui.put(egui::Rect::from_center_size(area.center(), egui::vec2(24.0, 24.0)), egui::Spinner::new());
                                ui.small(*name);
                            }
                        });
                    }
                });
            }
        });
        ui.label(egui::RichText::new("Pfeil hoch/runter oder Klick wählt · Enter druckt nach 2 s · ⌘S speichert als Vorlage").weak());
        if let Some(i) = clicked {
            self.choose(i);
        }
    }

    /// Ask the AI to alter the label in words.
    fn change_row(&mut self, ui: &mut egui::Ui) {
        if !self.ai_ready() {
            return;
        }
        ui.horizontal(|ui| {
            let field = ui.add(
                egui::TextEdit::singleline(&mut self.change)
                    .hint_text("Ändern lassen: „größer“, „mit Rahmen“, „anderes Symbol“…")
                    .desired_width(ui.available_width() - 100.0),
            );
            let enter = ui.input(|i| i.key_pressed(Key::Enter));
            let ready = !self.change.trim().is_empty() && self.change_job.is_none();
            let clicked = ui.add_enabled(ready, egui::Button::new("Ändern")).clicked();
            if (field.lost_focus() && enter && ready) || clicked {
                self.ask_change(ui.ctx());
            }
            if self.change_job.is_some() {
                ui.spinner();
            }
        });
    }

    /// The corner handle of the selected object under `p` (label points), if it has handles.
    fn handle_at(&self, p: egui::Pos2, unit: f32) -> Option<Corner> {
        let o = self.selected.and_then(|i| self.label.objects.get(i)).filter(|o| edit::turns_squarely(o))?;
        Corner::ALL.into_iter().find(|c| c.of(edit::visual(o)).distance(p) * unit < HANDLE_PX)
    }

    /// Start dragging at `origin` (label points): a corner of the selected object, else the
    /// object under the pointer, which becomes the selection.
    fn grab_at(&mut self, origin: egui::Pos2, unit: f32, canvas: (f32, f32)) {
        self.grab = None;
        let corner = self.handle_at(origin, unit);
        if corner.is_none() {
            self.selected = edit::pick(&self.label.objects, origin, SNAP_PX / unit);
        }
        if let Some((i, o)) = self.selected.and_then(|i| Some((i, self.label.objects.get(i)?))) {
            let others = self.label.objects.iter().enumerate().filter(|(j, _)| *j != i).map(|(_, o)| edit::visual(o));
            self.grab = Some(Grab { corner, start: edit::visual(o), origin, targets: Targets::new(canvas, others) });
        }
    }

    /// Move or resize the grabbed object to where the pointer is now, snapping unless ⌘ or Alt is held.
    fn drag_to(&mut self, pointer: egui::Pos2, unit: f32, snapping: bool) {
        let (Some(grab), Some(i)) = (&self.grab, self.selected) else { return };
        let Some(o) = self.label.objects.get_mut(i) else { return };
        let delta = pointer - grab.origin;
        let none = Targets::none();
        let (targets, tol) = if snapping { (&grab.targets, SNAP_PX / unit) } else { (&none, 0.0) };
        let (rect, guides) = match grab.corner {
            Some(c) => edit::snap_corner(edit::drag_corner(grab.start, c, c.of(grab.start) + delta), c, targets, tol),
            None => edit::snap_move(grab.start.translate(delta), targets, tol),
        };
        edit::set_visual(o, rect);
        self.guides = guides;
    }

    /// The keys the canvas answers to while it has the focus.
    fn canvas_keys(&mut self, ui: &egui::Ui) {
        let action = ui.input_mut(|i| {
            let mut step = |key, shift, mm: egui::Vec2| i.consume_key(if shift { Modifiers::SHIFT } else { Modifiers::NONE }, key).then_some(KeyAction::Nudge(mm));
            for (key, dir) in [(Key::ArrowLeft, egui::vec2(-1.0, 0.0)), (Key::ArrowRight, egui::vec2(1.0, 0.0)), (Key::ArrowUp, egui::vec2(0.0, -1.0)), (Key::ArrowDown, egui::vec2(0.0, 1.0))] {
                if let Some(a) = step(key, true, dir * 5.0).or_else(|| step(key, false, dir * 0.5)) {
                    return Some(a);
                }
            }
            if i.consume_key(Modifiers::COMMAND, Key::D) {
                Some(KeyAction::Duplicate)
            } else if i.consume_key(Modifiers::NONE, Key::Delete) || i.consume_key(Modifiers::NONE, Key::Backspace) {
                Some(KeyAction::Delete)
            } else if i.consume_key(Modifiers::SHIFT, Key::Tab) {
                Some(KeyAction::Next(false))
            } else {
                i.consume_key(Modifiers::NONE, Key::Tab).then_some(KeyAction::Next(true))
            }
        });
        if let Some(action) = action {
            self.apply_key(action);
        }
    }

    fn canvas(&mut self, ui: &mut egui::Ui) {
        // Placeholders are shown filled once a value is typed.
        let shown = self.label.filled(&self.values, &today());
        if self.rendered.as_ref() != Some(&shown) {
            match self.renderer.render(&drawable(&shown)) {
                Ok(bitmap) => {
                    let image = egui::ColorImage::from_gray([bitmap.width as usize, bitmap.height as usize], &bitmap.pixels);
                    self.preview = Some(ui.ctx().load_texture("preview", image, egui::TextureOptions::LINEAR));
                }
                Err(e) => self.fail(format!("{e:#}")),
            }
            self.rendered = Some(shown);
        }
        let Some(texture) = &self.preview else { return };
        let size = texture.size_vec2();
        let pager = if self.pages.len() > 1 { 56.0 } else { 0.0 };
        // Room for the dimension lines: above the label and (as wide as the text) to its left.
        let (dim_top, dim_left) = (34.0, 72.0);
        let room = egui::vec2(ui.available_width() - 24.0 - 2.0 * dim_left, (ui.available_height() - 210.0 - pager - dim_top).max(90.0));
        // A flag shows the whole piece of tape: this half, the wrap around the rod and the second half.
        let gap = self.label.flag_gap().map(|g| g * PX_PER_PT);
        let along = self.label.fold == Fold::Vertical;
        let whole = match gap {
            Some(g) if along => egui::vec2(2.0 * size.x + g, size.y),
            Some(g) => egui::vec2(size.x, 2.0 * size.y + g),
            None => size,
        };
        let scale = (room.x / whole.x).min(room.y / whole.y).min(1.0);
        let (area, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), whole.y * scale + 24.0 + dim_top), egui::Sense::hover());
        let id = egui::Id::new(CANVAS_ID);
        let response = ui.interact(area, id, egui::Sense::click_and_drag());
        let whole_rect = egui::Rect::from_center_size(area.center() + egui::vec2(0.0, dim_top / 2.0), whole * scale);
        let rect = egui::Rect::from_min_size(whole_rect.min, size * scale);
        let canvas_pt = self.renderer.canvas_pt(&self.label).ok();
        let focused = response.has_focus();
        let painter = ui.painter();
        painter.rect_filled(whole_rect.expand(6.0), 8.0, egui::Color32::WHITE);
        painter.rect_stroke(whole_rect.expand(6.0), 8.0, ui.visuals().widgets.noninteractive.bg_stroke, egui::StrokeKind::Outside);
        painter.image(texture.id(), rect, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), egui::Color32::WHITE);
        if gap.is_some() {
            // The second half as it is printed (below the first: upside down), faded because it is not edited here.
            let second = egui::Rect::from_min_size(whole_rect.max - size * scale, size * scale);
            let uv = if along { egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)) } else { egui::Rect::from_min_max(egui::pos2(1.0, 1.0), egui::pos2(0.0, 0.0)) };
            painter.image(texture.id(), second, uv, egui::Color32::WHITE);
            painter.rect_filled(second, 0.0, egui::Color32::from_white_alpha(150));
            let wrap = if along {
                egui::Rect::from_min_max(rect.right_top(), second.left_bottom())
            } else {
                egui::Rect::from_min_max(rect.left_bottom(), second.right_top())
            };
            painter.rect_filled(wrap, 0.0, egui::Color32::from_gray(228));
            let fold = if along { [wrap.center_top(), wrap.center_bottom()] } else { [wrap.left_center(), wrap.right_center()] };
            painter.extend(egui::Shape::dashed_line(&fold, egui::Stroke::new(1.0, egui::Color32::from_gray(110)), 5.0, 4.0));
            let galley = painter.layout_no_wrap("Stab".into(), egui::FontId::proportional(12.0), egui::Color32::from_gray(90));
            if galley.size().x + 4.0 < wrap.width() && galley.size().y + 8.0 < wrap.height() {
                painter.galley(wrap.center() - galley.size() / 2.0 - egui::vec2(0.0, if along { 0.0 } else { galley.size().y / 2.0 + 3.0 }), galley, egui::Color32::from_gray(90));
            }
        }
        if focused {
            painter.rect_stroke(whole_rect.expand(6.0), 8.0, egui::Stroke::new(1.5, BLUE.gamma_multiply(0.5)), egui::StrokeKind::Outside);
        }

        // Screen points per label point.
        let unit = scale * PX_PER_PT;
        let to_label = |p: egui::Pos2| ((p - rect.min) / unit).to_pos2();
        let to_screen = |p: egui::Pos2| rect.min + p.to_vec2() * unit;
        if response.drag_started() || response.clicked() {
            if let Some(origin) = ui.input(|i| i.pointer.press_origin()).or(response.interact_pointer_pos()).map(to_label) {
                let canvas = self.renderer.canvas_pt(&self.label).unwrap_or((200.0, 70.0));
                if !response.clicked() {
                    self.grab_at(origin, unit, canvas);
                } else if self.handle_at(origin, unit).is_none() {
                    self.selected = edit::pick(&self.label.objects, origin, SNAP_PX / unit);
                }
            }
            response.request_focus();
        }
        if response.dragged() {
            if let Some(pos) = response.interact_pointer_pos() {
                let snapping = ui.input(|i| !i.modifiers.command && !i.modifiers.alt);
                self.drag_to(to_label(pos), unit, snapping);
            }
        } else {
            self.grab = None;
            self.guides.clear();
        }
        if focused {
            // Arrows and Tab belong to the canvas here, not to moving the focus.
            ui.memory_mut(|m| m.set_focus_lock_filter(id, egui::EventFilter { tab: true, horizontal_arrows: true, vertical_arrows: true, escape: false }));
            if !ui.ctx().text_edit_focused() {
                self.canvas_keys(ui);
            }
        }

        let painter = ui.painter();
        let selected = self.selected.and_then(|i| self.label.objects.get(i));
        if let Some(o) = selected {
            let r = egui::Rect::from_min_max(to_screen(edit::visual(o).min), to_screen(edit::visual(o).max));
            painter.rect_stroke(r, 0.0, egui::Stroke::new(1.0, BLUE), egui::StrokeKind::Outside);
            if edit::turns_squarely(o) {
                for c in Corner::ALL {
                    let at = c.of(r);
                    painter.rect_filled(egui::Rect::from_center_size(at, egui::vec2(9.0, 9.0)), 2.0, egui::Color32::WHITE);
                    painter.rect_stroke(egui::Rect::from_center_size(at, egui::vec2(9.0, 9.0)), 2.0, egui::Stroke::new(1.5, BLUE), egui::StrokeKind::Inside);
                }
            }
            let hovered = response.hover_pos().and_then(|p| self.handle_at(to_label(p), unit));
            let corner = self.grab.as_ref().and_then(|g| g.corner).or(hovered);
            if let Some(c) = corner {
                ui.ctx().set_cursor_icon(match c {
                    Corner::NorthWest | Corner::SouthEast => egui::CursorIcon::ResizeNwSe,
                    Corner::NorthEast | Corner::SouthWest => egui::CursorIcon::ResizeNeSw,
                });
            }
        }
        let line = egui::Stroke::new(1.5, GUIDE);
        for g in &self.guides {
            let (a, b) = if g.vertical {
                (egui::pos2(to_screen(egui::pos2(g.at, 0.0)).x, rect.top()), egui::pos2(to_screen(egui::pos2(g.at, 0.0)).x, rect.bottom()))
            } else {
                (egui::pos2(rect.left(), to_screen(egui::pos2(0.0, g.at)).y), egui::pos2(rect.right(), to_screen(egui::pos2(0.0, g.at)).y))
            };
            painter.line_segment([a, b], line);
        }
        if let Some(canvas) = canvas_pt {
            dimension_lines(ui, rect, canvas);
            let long = edit::long_side(self.label.orientation, canvas);
            let line = edit::size_line(self.media(), canvas, self.label.printed_long(long));
            ui.vertical_centered(|ui| ui.label(egui::RichText::new(line).size(14.0)));
        }
        self.pager(ui);
    }

    /// The countdown and messages, in a strip of fixed height at the bottom of the centre area.
    fn status_strip(&mut self, ui: &mut egui::Ui) {
        let mut cancel = false;
        ui.scope(|ui| {
            if let Some(armed) = &self.armed {
                let secs = armed.deadline.saturating_duration_since(Instant::now()).as_secs_f32().ceil() as u32;
                egui::Frame::new().fill(egui::Color32::from_rgb(200, 90, 0)).corner_radius(6.0).inner_margin(egui::Margin::symmetric(10, 4)).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new(format!("Druckt in {secs} s …")).heading().strong().color(egui::Color32::WHITE));
                        cancel = ui.button("Abbrechen (Esc)").clicked();
                        ui.label(egui::RichText::new("Enter druckt sofort").color(egui::Color32::WHITE));
                    });
                });
            } else if self.printing.is_some() {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(egui::RichText::new("Druckt …").heading());
                });
            } else if let Some(notice) = &self.notice {
                let mut close = false;
                ui.horizontal(|ui| {
                    let text = if notice.error {
                        let (dot, _) = ui.allocate_exact_size(egui::vec2(16.0, 16.0), egui::Sense::hover());
                        ui.painter().circle_filled(dot.center(), 8.0, RED);
                        ui.painter().text(dot.center(), egui::Align2::CENTER_CENTER, "!", egui::FontId::proportional(12.0), egui::Color32::WHITE);
                        egui::RichText::new(&notice.text).color(ui.visuals().error_fg_color)
                    } else {
                        egui::RichText::new(&notice.text)
                    };
                    let r = ui.label(text);
                    if let Some(detail) = &notice.detail {
                        r.on_hover_text(detail);
                    }
                    close = notice.error && ui.small_button("Schließen").clicked();
                });
                if close {
                    self.notice = None;
                }
            }
        });
        if cancel {
            self.cancel_print("Druck abgebrochen");
        }
    }

    /// The placeholder fields of the template, and the lines of a series while nothing is
    /// selected; the text of a selected object is edited in the inspector.
    fn editor(&mut self, ui: &mut egui::Ui) {
        // Enter prints; Shift+Enter is a new line.
        let newline = KeyboardShortcut::new(Modifiers::SHIFT, Key::Enter);
        let enter = ui.input(|i| {
            i.modifiers.is_none() && i.events.iter().any(|e| matches!(e, egui::Event::Key { key: Key::Enter, pressed: true, repeat: false, .. }))
        });
        let mut print = false;
        let fields = self.label.fields();
        for (i, field) in fields.iter().enumerate() {
            ui.label(field);
            let value = self.values.entry(field.clone()).or_default();
            let rows = if self.series && i == 0 { 5 } else { 1 };
            let r = ui.add(egui::TextEdit::multiline(value).id(value_id(field)).desired_rows(rows).desired_width(f32::INFINITY).return_key(newline));
            if self.focus_text && i == 0 {
                r.request_focus();
                self.focus_text = false;
            }
            print |= enter && r.has_focus();
        }
        let target = self.shown_text().filter(|_| self.selected.is_none());
        if target.is_none() && fields.is_empty() {
            self.focus_text = false;
        }
        if let Some(Kind::Text { text, .. }) = target.and_then(|i| self.label.objects.get_mut(i)).map(|o| &mut o.kind) {
            ui.horizontal(|ui| {
                let title = if fields.is_empty() { "Text auf dem Etikett (Shift+Enter: neue Zeile)" } else { "Vorlagentext" };
                ui.label(title).on_hover_text("{datum} wird beim Drucken zum heutigen Datum.\nÄnderungen hier gelten als Entwurf: die Eingabe oben überschreibt sie nicht mehr.");
                ui.label(egui::RichText::new("{datum} = heutiges Datum").weak());
            });
            let id = egui::Id::new(LABEL_TEXT);
            let r = ui.add(egui::TextEdit::multiline(text).id(id).desired_rows(2).desired_width(f32::INFINITY).return_key(newline));
            if self.focus_text {
                r.request_focus();
                // Select all, so typing replaces the template's text.
                let mut state = egui::TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
                let end = egui::text::CCursor::new(text.chars().count());
                state.cursor.set_char_range(Some(egui::text::CCursorRange::two(egui::text::CCursor::new(0), end)));
                state.store(ui.ctx(), id);
                self.focus_text = false;
            }
            print |= enter && r.has_focus();
        }
        if print {
            self.request_print(ui.ctx());
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.poll_printer(ui.ctx());
        self.poll_print();
        self.poll_apple(ui.ctx());
        self.poll_ai(ui.ctx());
        self.poll_update(ui.ctx());
        if self.armed.is_some() && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            self.cancel_print("Druck abgebrochen");
        }
        self.tick_print(ui.ctx());
        if let Some(n) = self.notice.as_ref().filter(|n| !n.error) {
            match NOTICE_TTL.checked_sub(n.at.elapsed()) {
                Some(left) => ui.ctx().request_repaint_after(left),
                None => self.notice = None,
            }
        }
        // egui reports no paste event for pictures, but it does report the key release.
        let command = ui.input(|i| i.modifiers.command);
        let released = ui.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Key { key: Key::V, pressed: false, .. })));
        if released && (command || self.command_down) {
            self.paste();
        }
        self.command_down = command;
        let dropped: Vec<PathBuf> = ui.input(|i| i.raw.dropped_files.iter().filter_map(|f| f.path.clone()).collect());
        for file in dropped {
            self.open_file(&file);
        }
        self.shortcuts(ui);
        self.settings_window(ui.ctx());
        self.update_banner(ui);

        egui::Panel::left("templates").default_size(200.0).show(ui, |ui| self.side_panel(ui));
        egui::Panel::right("properties").default_size(PANEL_WIDTH).show(ui, |ui| {
            // The margin keeps the content clear of the floating scroll bar.
            egui::ScrollArea::vertical().show(ui, |ui| egui::Frame::new().inner_margin(egui::Margin { right: 8, ..Default::default() }).show(ui, |ui| self.properties_panel(ui)));
        });
        egui::Panel::bottom("status").exact_size(STATUS_HEIGHT).resizable(false).show(ui, |ui| self.status_strip(ui));
        egui::CentralPanel::default().show(ui, |ui| {
            self.compose(ui);
            ui.separator();
            self.canvas(ui);
            self.print_row(ui);
            self.change_row(ui);
            self.editor(ui);
        });
        let dragging = ui.input(|i| i.pointer.any_down() || i.pointer.any_released());
        self.track(dragging, Instant::now());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Mutex, PoisonError};

    /// What the fake printer received. Printing runs on a worker thread, so this is shared
    /// between tests; each one looks only at labels with its own marker text.
    static SENT: Mutex<Vec<(Label, u32)>> = Mutex::new(Vec::new());
    /// Held by a test to keep `slow` waiting.
    static GATE: Mutex<()> = Mutex::new(());

    fn fake(_: &mut Renderer, label: &Label, copies: u32, _: Cut) -> anyhow::Result<String> {
        SENT.lock().unwrap_or_else(PoisonError::into_inner).push((label.clone(), copies));
        Ok(String::new())
    }

    fn slow(renderer: &mut Renderer, label: &Label, copies: u32, cut: Cut) -> anyhow::Result<String> {
        drop(GATE.lock().unwrap_or_else(PoisonError::into_inner));
        fake(renderer, label, copies, cut)
    }

    fn all_text(label: &Label) -> String {
        label.objects.iter().filter_map(|o| if let Kind::Text { text, .. } = &o.kind { Some(text.as_str()) } else { None }).collect::<Vec<_>>().join(" ")
    }

    fn sent(marker: &str) -> Vec<(Label, u32)> {
        SENT.lock().unwrap_or_else(PoisonError::into_inner).iter().filter(|(l, _)| all_text(l).contains(marker)).cloned().collect()
    }

    /// Block until the print thread has answered, then handle the answer like the UI does.
    fn wait(app: &mut App) {
        let printed = app.printing.as_ref().expect("a print is running").recv_timeout(Duration::from_secs(30)).expect("print result");
        app.print_done(printed);
    }

    fn app(name: &str) -> App {
        let dir = std::env::temp_dir().join(format!("ol-gui-{name}-{}", std::process::id()));
        let mut app = App::with(Library::new(dir), fake);
        app.settings = Settings::default(); // no AI in tests
        app
    }

    fn press(key: Key, pressed: bool, modifiers: Modifiers) -> egui::Event {
        egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers }
    }

    fn enter() -> egui::Event {
        press(Key::Enter, true, Modifiers::NONE)
    }

    fn frame(ctx: &egui::Context, modifiers: Modifiers, events: Vec<egui::Event>, mut body: impl FnMut(&mut egui::Ui)) {
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 700.0));
        let input = egui::RawInput { events, modifiers, screen_rect: Some(screen), ..Default::default() };
        let _ = ctx.run_ui(input, |ui| body(ui));
    }

    fn text_of(label: &Label) -> &str {
        match &label.objects[0].kind {
            Kind::Text { text, .. } => text,
            _ => "",
        }
    }

    /// Run the top input line for a frame.
    fn compose(ctx: &egui::Context, app: &mut App, events: Vec<egui::Event>) {
        frame(ctx, Modifiers::NONE, events, |ui| app.compose(ui));
    }

    #[test]
    fn a_flag_splits_a_strip_in_the_middle_or_doubles_its_length() {
        let mut app = app("flag");
        app.input = "Tomate".into();
        let strip = Format { orientation: Orientation::Portrait, length: None, flag: None, fold: Fold::Vertical };
        app.change_format("62", strip);
        let plain = app.renderer.canvas_pt(&app.label).unwrap();
        // Side by side on a strip: each half is half of what the 6 mm rod leaves, the tape no longer.
        app.change_format("62", Format { flag: Some(17.0), ..strip });
        let half = app.renderer.canvas_pt(&app.label).unwrap();
        assert!((half.0 - (plain.0 - 17.0 * std::f32::consts::PI) / 2.0).abs() < 0.01 && half.1 == plain.1);
        assert!(app.label.objects.iter().all(|o| o.x + o.w <= half.0 + 0.5), "the draft fits the half");
        assert!(app.tiles.iter().all(|t| (t.label.flag, t.label.fold) == (Some(17.0), Fold::Vertical)));
        let whole = app.renderer.render_print(&app.label).unwrap();
        assert!((whole.width as f32 - plain.0 * PX_PER_PT).abs() <= 2.0 && app.label.printed_long(half.1) == half.1);
        // One above the other: full width, twice the height and the wrap.
        app.change_format("62", Format { flag: Some(17.0), fold: Fold::Horizontal, ..strip });
        let full = app.renderer.canvas_pt(&app.label).unwrap();
        assert_eq!(full.0, plain.0);
        assert!(app.label.printed_long(full.1) > 2.0 * full.1);
        // The narrow roll leaves less for the rod, a die-cut label makes no flag.
        app.change_format("29", Format { flag: Some(17.0), ..strip });
        assert!(app.label.flag.unwrap() < 11.0 && app.label.validate().is_ok());
        app.change_format("29x90", Format { flag: Some(17.0), ..strip });
        assert_eq!(app.label.flag, None);
    }

    #[test]
    fn format_changes_resize_a_draft_and_re_propose_typed_text() {
        let mut app = app("format");
        app.change_format("62", Format::standard(media("62").unwrap()));
        assert_eq!((app.label.orientation, app.label.media.as_str()), (Orientation::Portrait, "62"));
        assert!(edit::to_mm(app.label.length.unwrap()) <= 25.0, "a fresh label on endless tape is a strip");
        app.input = "eSun PLA+ black".into();
        app.input_changed();
        let strip = app.label.length.unwrap();
        // A fixed height is kept by every suggestion.
        app.change_format("62", Format { orientation: Orientation::Portrait, length: Some(edit::to_pt(30.0)), flag: None, fold: Default::default() });
        assert!(app.tiles.iter().all(|t| t.source.starts_with("Vorlage") || t.label.length == Some(edit::to_pt(30.0))));
        assert_ne!(app.label.length, Some(strip));
        // A hand-made draft with several objects is scaled, not replaced.
        two_objects(&mut app);
        let before = app.label.objects.clone();
        let old = app.renderer.canvas_pt(&app.label).unwrap();
        app.change_format("62", Format { orientation: Orientation::Landscape, length: Some(edit::to_pt(100.0)), flag: None, fold: Default::default() });
        let new = app.renderer.canvas_pt(&app.label).unwrap();
        assert_eq!(app.label.objects.len(), before.len());
        assert!((app.label.objects[0].w - before[0].w * new.0 / old.0).abs() < 0.1);
        assert_eq!(app.label.orientation, Orientation::Landscape);
        // The roll's choice is remembered.
        assert_eq!(app.settings.format("62").orientation, Orientation::Landscape);
    }

    #[test]
    fn typing_replaces_template_text_and_enter_prints() {
        let mut app = app("editor");
        app.show(new_label("29x90"), "Gläser".into());
        app.selected = Some(0);
        let ctx = egui::Context::default();
        let none = Modifiers::NONE;
        let run = |app: &mut App, modifiers, events| frame(&ctx, modifiers, events, |ui| app.properties(ui));
        run(&mut app, none, vec![]);
        run(&mut app, none, vec![egui::Event::Text("Apfelmus".into())]);
        assert_eq!(text_of(&app.label), "Apfelmus");
        run(&mut app, Modifiers::SHIFT, vec![press(Key::Enter, true, Modifiers::SHIFT)]);
        assert_eq!(text_of(&app.label), "Apfelmus\n");
        assert!(app.armed.is_none(), "Shift+Enter must not print");
        run(&mut app, none, vec![press(Key::Enter, false, none), egui::Event::Text("2026".into())]);
        run(&mut app, none, vec![enter()]);
        assert!(app.armed.is_some() && sent("2026").is_empty(), "Enter only starts the countdown");
        run(&mut app, none, vec![press(Key::Enter, false, none), enter()]);
        wait(&mut app);
        let printed = sent("2026");
        assert_eq!(printed.len(), 1);
        assert_eq!(text_of(&printed[0].0), "Apfelmus\n2026");
    }

    #[test]
    fn typing_offers_labels_and_enter_prints_the_chosen_one() {
        let mut app = app("compose");
        let ctx = egui::Context::default();
        compose(&ctx, &mut app, vec![]);
        compose(&ctx, &mut app, vec![egui::Event::Text("Erdbeermarmelade, heute".into())]);
        assert!(app.tiles.len() >= 4);
        let down = |ctx: &egui::Context, app: &mut App| {
            compose(ctx, app, vec![press(Key::ArrowDown, true, Modifiers::NONE)]);
            compose(ctx, app, vec![press(Key::ArrowDown, false, Modifiers::NONE)]);
        };
        down(&ctx, &mut app);
        assert_eq!(app.chosen(), Some(1));
        assert_eq!(app.label, app.tiles[1].label);
        down(&ctx, &mut app);
        assert_eq!(app.chosen(), Some(2));
        compose(&ctx, &mut app, vec![press(Key::ArrowUp, true, Modifiers::NONE)]);
        assert_eq!(app.chosen(), Some(1));
        compose(&ctx, &mut app, vec![press(Key::Enter, true, Modifiers::NONE)]);
        assert!(app.armed.is_some() && sent("Erdbeermarmelade").is_empty());
        compose(&ctx, &mut app, vec![press(Key::Enter, false, Modifiers::NONE), enter()]);
        wait(&mut app);
        let printed = sent("Erdbeermarmelade");
        assert_eq!(printed.len(), 1);
        assert!(matches!(&printed[0].0.objects[0].kind, Kind::Text { text, .. } if text == "Erdbeermarmelade"));
        assert!(matches!(&printed[0].0.objects[1].kind, Kind::Text { text, .. } if !text.contains('{')), "date is filled in");
    }

    #[test]
    fn only_up_and_down_pick_tiles_and_placeholders_are_skipped() {
        let mut app = app("arrows");
        app.settings.ai_base_url = "http://localhost:1/v1".into();
        app.settings.ai_model = "m".into();
        let ctx = egui::Context::default();
        compose(&ctx, &mut app, vec![]);
        compose(&ctx, &mut app, vec![egui::Event::Text("Marmeladenglas".into())]);
        assert!(app.slots().iter().any(|s| matches!(s, Slot::Pending(_))), "the AI is still expected");
        assert_eq!(app.chosen(), Some(0));
        // Left and right belong to the text cursor.
        for key in [Key::ArrowRight, Key::ArrowLeft] {
            compose(&ctx, &mut app, vec![press(key, true, Modifiers::NONE)]);
            assert_eq!(app.chosen(), Some(0));
        }
        // Down walks every tile, then stays on the last one instead of entering a placeholder.
        for _ in 0..app.tiles.len() + 2 {
            compose(&ctx, &mut app, vec![press(Key::ArrowDown, true, Modifiers::NONE)]);
            compose(&ctx, &mut app, vec![press(Key::ArrowDown, false, Modifiers::NONE)]);
        }
        assert_eq!(app.chosen(), Some(app.tiles.len() - 1));
        compose(&ctx, &mut app, vec![press(Key::ArrowUp, true, Modifiers::NONE)]);
        assert_eq!(app.chosen(), Some(app.tiles.len() - 2));
    }

    #[test]
    fn countdown_sends_when_time_is_up_and_resets_copies() {
        let mut app = app("countdown");
        let ctx = egui::Context::default();
        app.input = "Kiste x6".into();
        app.input_changed();
        assert_eq!((app.copies, app.typed()), (6, "Kiste"));
        app.request_print(&ctx);
        app.tick_print(&ctx);
        assert!(sent("Kiste").is_empty(), "still counting");
        app.armed.as_mut().unwrap().deadline = Instant::now();
        app.tick_print(&ctx);
        assert!(app.armed.is_none());
        wait(&mut app);
        assert_eq!(sent("Kiste").len(), 1);
        assert_eq!(sent("Kiste")[0].1, 6);
        assert_eq!(app.copies, 1);
        assert!(matches!(&app.notice, Some(n) if !n.error));
        // The quantity is gone from the input line, so typing on keeps one copy.
        assert_eq!(app.input, "Kiste");
        app.input.push_str("nlager");
        app.input_changed();
        assert_eq!(app.copies, 1);
    }

    #[test]
    fn a_failed_print_keeps_quantity_and_says_how_far_it_got() {
        fn broken(_: &mut Renderer, _: &Label, _: u32, _: Cut) -> anyhow::Result<String> {
            anyhow::bail!("Papier alle")
        }
        let mut app = app("failed");
        app.printer = broken;
        let ctx = egui::Context::default();
        app.input = "Defekt x4".into();
        app.input_changed();
        app.request_print(&ctx);
        app.flush_print(&ctx);
        wait(&mut app);
        assert_eq!((app.input.as_str(), app.copies), ("Defekt x4", 4));
        assert!(matches!(&app.notice, Some(n) if n.error && n.text.contains("Papier alle") && n.text.contains("0 von 1")));
        assert!(app.history.is_empty());
    }

    #[test]
    fn printing_runs_in_the_background_and_ignores_requests_meanwhile() {
        let mut app = app("async");
        app.printer = slow;
        let ctx = egui::Context::default();
        app.label = Label::text("29x90", "Asynchron").unwrap();
        let gate = GATE.lock().unwrap_or_else(PoisonError::into_inner);
        app.flush_print(&ctx);
        assert!(app.printing.is_some());
        app.poll_print();
        assert!(app.printing.is_some() && sent("Asynchron").is_empty(), "the window is not waiting for the printer");
        app.request_print(&ctx);
        assert!(app.armed.is_none(), "a second request is ignored while printing");
        drop(gate);
        wait(&mut app);
        assert_eq!(sent("Asynchron").len(), 1);
        assert!(app.printing.is_none() && matches!(&app.notice, Some(n) if !n.error));
    }

    #[test]
    fn printed_labels_land_in_the_history_with_their_copies() {
        let mut app = app("history");
        let ctx = egui::Context::default();
        assert!(app.history.is_empty());
        app.label = Label::text("29x90", "Chronik Eins").unwrap();
        app.copies = 3;
        app.flush_print(&ctx);
        wait(&mut app);
        app.label = Label::text("29x90", "Chronik Zwei").unwrap();
        app.flush_print(&ctx);
        wait(&mut app);
        let on_disk = history::recent(&app.library);
        assert_eq!(app.history, on_disk);
        assert_eq!(on_disk.len(), 2);
        assert_eq!((history::title(&on_disk[0].label), on_disk[0].copies), ("Chronik Zwei".into(), 1));
        assert_eq!((history::title(&on_disk[1].label), on_disk[1].copies), ("Chronik Eins".into(), 3));
    }

    #[test]
    fn again_from_the_history_goes_through_the_countdown() {
        let mut app = app("again");
        let ctx = egui::Context::default();
        app.label = Label::text("29x90", "Nochmal Ding").unwrap();
        app.copies = 2;
        app.flush_print(&ctx);
        wait(&mut app);
        app.tab = Tab::History;
        app.new_blank();
        frame(&ctx, Modifiers::NONE, vec![], |ui| app.history_panel(ui));
        assert_eq!(app.input, "");
        app.open_entry(0, false, &ctx);
        assert!(app.armed.is_none() && app.name.is_empty() && !app.pinned());
        assert_eq!(text_of(&app.label), "Nochmal Ding");
        app.new_blank();
        app.open_entry(0, true, &ctx);
        assert_eq!((app.copies, text_of(&app.label)), (2, "Nochmal Ding"));
        assert!(app.armed.is_some() && sent("Nochmal Ding").len() == 1, "armed, not yet sent again");
    }

    #[test]
    fn multi_page_pdf_prints_every_page_or_only_the_current_one() {
        let mut app = app("pages");
        let ctx = egui::Context::default();
        let pages: Vec<Label> = (1..=3).map(|i| Label::text("29x90", &format!("Mehrseitig {i}")).unwrap()).collect();
        app.load_pages(pages);
        app.copies = 2;
        app.goto_page(1);
        assert_eq!(text_of(&app.label), "Mehrseitig 2");
        app.flush_print(&ctx);
        wait(&mut app);
        let texts: Vec<_> = sent("Mehrseitig").iter().map(|(l, c)| (all_text(l), *c)).collect();
        assert_eq!(texts, [("Mehrseitig 1".to_string(), 2), ("Mehrseitig 2".into(), 2), ("Mehrseitig 3".into(), 2)]);
        assert_eq!(app.history.len(), 3);

        app.only_page = true;
        app.copies = 1;
        app.goto_page(2);
        app.flush_print(&ctx);
        wait(&mut app);
        let texts: Vec<_> = sent("Mehrseitig").iter().skip(3).map(|(l, c)| (all_text(l), *c)).collect();
        assert_eq!(texts, [("Mehrseitig 3".to_string(), 1)]);

        // Anything else loaded takes the pages away.
        app.show(new_label("29x90"), String::new());
        assert!(app.pages.is_empty() && !app.only_page);
    }

    #[test]
    fn shortcuts_switch_tabs_start_new_labels_and_print() {
        let mut app = app("shortcuts");
        let ctx = egui::Context::default();
        let command = Modifiers::COMMAND;
        let press_command = |app: &mut App, key| frame(&ctx, command, vec![press(key, true, command)], |ui| app.shortcuts(ui));
        press_command(&mut app, Key::Num2);
        assert!(app.tab == Tab::History);
        press_command(&mut app, Key::F);
        assert!(app.tab == Tab::Templates && app.focus_search);
        press_command(&mut app, Key::Num2);
        press_command(&mut app, Key::Num1);
        assert!(app.tab == Tab::Templates);
        app.input = "alt".into();
        app.focus_input = false;
        press_command(&mut app, Key::N);
        assert!(app.input.is_empty() && app.focus_input);
        press_command(&mut app, Key::P);
        assert!(app.armed.is_some());
    }

    #[test]
    fn cancel_and_edits_stop_the_countdown() {
        let mut app = app("cancel");
        let ctx = egui::Context::default();
        app.input = "Kistchen".into();
        app.input_changed();
        app.request_print(&ctx);
        app.cancel_print("Druck abgebrochen");
        app.request_print(&ctx);
        assert!(app.armed.is_some());
        app.cancel_print("Druck abgebrochen");
        assert!(app.armed.is_none());
        // A label changed during the countdown is not sent.
        app.request_print(&ctx);
        app.armed.as_mut().unwrap().deadline = Instant::now();
        app.label.objects[0].x += 1.0;
        app.tick_print(&ctx);
        assert!(app.armed.is_none() && app.printing.is_none() && sent("Kistchen").is_empty());
        // A missing printer blocks the countdown.
        app.printer_ok = Some(false);
        app.request_print(&ctx);
        assert!(app.armed.is_none() && matches!(&app.notice, Some(n) if n.error));
    }

    #[test]
    fn hand_edits_pin_the_draft_until_proposed_again() {
        let mut app = app("pin");
        let ctx = egui::Context::default();
        compose(&ctx, &mut app, vec![]);
        compose(&ctx, &mut app, vec![egui::Event::Text("Apfelmus".into())]);
        assert!(!app.pinned());
        assert_eq!(app.label, app.tiles[0].label);
        // Edit by hand: the next keystroke above must not replace it.
        if let Kind::Text { text, .. } = &mut app.label.objects[0].kind {
            *text = "Eigener Text".into();
        }
        assert!(app.pinned());
        compose(&ctx, &mut app, vec![egui::Event::Text("sauce".into())]);
        assert_eq!(text_of(&app.label), "Eigener Text");
        assert_eq!(app.input, "Apfelmussauce");
        assert!(app.tiles.iter().any(|t| matches!(&t.label.objects[0].kind, Kind::Text { text, .. } if text.contains("Apfelmussauce"))));
        // Choosing a tile, or asking again, takes the suggestion back.
        app.propose(false);
        assert!(!app.pinned());
        assert!(text_of(&app.label).contains("Apfelmussauce"));
        if let Kind::Text { text, .. } = &mut app.label.objects[0].kind {
            *text = "Wieder eigen".into();
        }
        app.choose(0);
        assert!(!app.pinned());
    }

    #[test]
    fn chosen_layout_stays_chosen_while_typing() {
        let mut app = app("stable");
        app.input = "Erdbeermarmelade, heute".into();
        app.input_changed();
        let at = app.tiles.iter().position(|t| t.source == "Rahmen").unwrap();
        app.choose(at);
        for typed in ["Erdbeermarmelade, heute e", "Erdbeermarmelade, heute eingekocht", "Apfel"] {
            app.input = typed.into();
            app.input_changed();
            let i = app.chosen().unwrap();
            assert_eq!(app.tiles[i].source, "Rahmen", "{typed}");
            assert_eq!(app.label, app.tiles[i].label);
        }
        // Tiles from a slower source slot in behind the earlier ones without moving the pick.
        let label = app.label.clone();
        app.tiles.push(Tile::new("KI 1".into(), AI, label.clone()));
        app.tiles.push(Tile::new("Apple: Rahmen".into(), APPLE, label));
        app.settle();
        let ranks: Vec<_> = app.tiles.iter().map(|t| t.rank).collect();
        assert!(ranks.is_sorted());
        assert_eq!(app.tiles[app.chosen().unwrap()].source, "Rahmen");
    }

    #[test]
    fn ai_trouble_is_reported_once() {
        let mut app = app("ai-down");
        let e = anyhow::anyhow!("KI-Endpunkt nicht erreichbar: http://x/v1: os error 61");
        app.ai_failed(&e);
        let first = app.notice.take().unwrap();
        assert!(first.error && !first.text.contains("http") && first.detail.unwrap().contains("os error"));
        app.ai_failed(&e);
        assert!(app.notice.is_none(), "not again on the next pause in typing");
        app.ai_down = false;
        app.ai_failed(&e);
        assert!(app.notice.is_some());
    }

    #[test]
    fn saving_without_a_name_never_overwrites() {
        let dir = std::env::temp_dir().join(format!("ol-gui-save-{}", std::process::id()));
        let mut app = App::with(Library::new(&dir), fake);
        app.input = "Kiste, Dachboden".into();
        app.save();
        app.name.clear();
        app.save();
        assert_eq!(app.templates, ["Kiste", "Kiste 2"]);
        std::fs::remove_dir_all(dir).unwrap();
    }
    /// Two texts, the second (small, at the right) selected.
    fn two_objects(app: &mut App) {
        let kind = new_label("29x90").objects.remove(0).kind;
        app.add_object(Object { x: 150.0, y: 30.0, w: 20.0, h: 20.0, rotation: 0.0, kind });
        app.label.objects[0].w = 100.0;
        app.label.objects[0].h = 20.0;
        app.quiet();
    }

    fn typed(app: &mut App, text: &str) {
        if let Kind::Text { text: t, .. } = &mut app.label.objects[0].kind {
            *t = text.into();
        }
    }

    fn text_label(lines: &str, bold: bool) -> Label {
        let mut label = new_label("29x90");
        if let Kind::Text { text, bold: b, .. } = &mut label.objects[0].kind {
            *text = lines.into();
            *b = bold;
        }
        label
    }

    fn looks(renderer: &mut Renderer, label: &Label) -> Bitmap {
        renderer.render(label).unwrap()
    }

    #[test]
    fn shifted_layouts_are_alike_by_structure() {
        let canvas = (240.0, 70.0);
        let symbol = |x: f32, size: f32| Object { x, y: 4.0, w: size, h: size, rotation: 0.0, kind: Kind::Symbol { font: symbols::FONT.into(), code: 7 } };
        let make = |symbol_x: f32, size: f32, text: &str, bold: bool| {
            let mut label = text_label(text, bold);
            label.objects[0].x = 40.0;
            label.objects[0].w = 150.0;
            label.objects.push(symbol(symbol_x, size));
            label
        };
        let base = make(4.0, 30.0, "Zucker", false);
        let mut shifted = make(10.0, 36.0, " Zucker ", true);
        shifted.objects[0].x = 50.0;
        assert!(structure_alike(&base, &shifted, canvas), "small shifts, sizes and bold do not matter");
        let mut framed = shifted.clone();
        framed.objects.push(Object { x: 1.0, y: 1.0, w: 230.0, h: 60.0, rotation: 0.0, kind: Kind::rect(1.5, 4.0) });
        assert!(!structure_alike(&base, &framed, canvas), "an added frame is different");
        assert!(!structure_alike(&base, &make(4.0, 30.0, "Salz", false), canvas), "other text is different");
        assert!(!structure_alike(&base, &make(120.0, 30.0, "Zucker", false), canvas), "a symbol far away is different");
        let mut other = base.clone();
        other.orientation = Orientation::Portrait;
        assert!(!structure_alike(&base, &other, canvas), "orientation counts");
        let framed_with = |style, fill| {
            let mut l = base.clone();
            l.objects.push(Object { x: 1.0, y: 1.0, w: 230.0, h: 60.0, rotation: 0.0, kind: Kind::Rect { stroke: 1.5, radius: 4.0, style, fill, shape: Default::default() } });
            l
        };
        assert!(structure_alike(&framed_with(LineStyle::Solid, false), &framed_with(LineStyle::Solid, false), canvas));
        assert!(!structure_alike(&framed_with(LineStyle::Solid, false), &framed_with(LineStyle::Dashed, false), canvas), "line style counts");
        assert!(!structure_alike(&framed_with(LineStyle::Solid, false), &framed_with(LineStyle::Solid, true), canvas), "fill counts");
        assert!(!same_finish(&framed_with(LineStyle::Solid, false), &framed_with(LineStyle::Dotted, false)));
        let mut inverted = base.clone();
        if let Kind::Text { invert, .. } = &mut inverted.objects[0].kind {
            *invert = true;
        }
        assert!(!structure_alike(&base, &inverted, canvas), "inverted text is different");
        let line = |style| {
            let mut l = base.clone();
            l.objects.push(Object { x: 4.0, y: 50.0, w: 200.0, h: 2.0, rotation: 0.0, kind: Kind::Line { stroke: 1.0, style } });
            l
        };
        assert!(structure_alike(&line(LineStyle::Solid), &line(LineStyle::Solid), canvas));
        assert!(!structure_alike(&line(LineStyle::Solid), &line(LineStyle::Dashed), canvas), "a line's style counts");
    }

    #[test]
    fn new_lines_are_valid_selected_and_named() {
        let mut app = app("line");
        let canvas = app.renderer.canvas_pt(&app.label).unwrap();
        app.add_object(new_line(canvas));
        assert_eq!(app.selected, Some(app.label.objects.len() - 1));
        assert!(app.label.validate().is_ok());
        let o = &app.label.objects[app.selected.unwrap()];
        assert!(matches!(o.kind, Kind::Line { .. }) && o.w > o.h && o.x + o.w <= canvas.0);
        assert_eq!(object_name(o), "Linie");
        assert_eq!(object_name(&app.label.objects[0]).split(':').next(), Some("Text"));
        assert_eq!(tile_rows(10, 5), 2);
        assert_eq!(tile_rows(11, 5), 3);
    }

    #[test]
    fn tile_names_tell_styles_apart() {
        let base = text_label("Sekt", false);
        let with = |kind: Kind| {
            let mut l = base.clone();
            l.objects.push(Object { x: 1.0, y: 1.0, w: 200.0, h: 40.0, rotation: 0.0, kind });
            l
        };
        let rect = |style, fill| Kind::Rect { stroke: 1.5, radius: 0.0, style, fill, shape: Shape::Rect };
        assert_eq!(describe(&with(rect(LineStyle::Double, false))), "KI: Doppelrahmen");
        assert_eq!(describe(&with(rect(LineStyle::Dashed, false))), "KI: gestrichelter Rahmen");
        assert_eq!(describe(&with(rect(LineStyle::Solid, true))), "KI: Fläche");
        assert_eq!(describe(&with(Kind::Line { stroke: 1.0, style: LineStyle::Solid })), "KI: Linie");
        assert_eq!(describe(&with(Kind::Line { stroke: 1.0, style: LineStyle::Dotted })), "KI: gepunktete Linie");
        let mut inverted = base.clone();
        if let Kind::Text { invert, underline, .. } = &mut inverted.objects[0].kind {
            (*invert, *underline) = (true, true);
        }
        assert_eq!(describe(&inverted), "KI: Weiß auf Schwarz + unterstrichen");
    }

    #[test]
    fn codes_are_named_told_apart_and_never_break_the_preview() {
        let code = |data: &str, symbology| Object { x: 4.0, y: 4.0, w: 60.0, h: 60.0, rotation: 0.0, kind: Kind::Code { data: data.into(), symbology } };
        assert_eq!(object_name(&code("x", Symbology::Qr)), "QR-Code");
        assert_eq!(object_name(&code("x", Symbology::Code128)), "Code 128");
        assert_eq!(object_name(&code("x", Symbology::Ean13)), "EAN-13");
        let with = |o: Object| {
            let mut l = text_label("Sekt", false);
            l.objects.push(o);
            l
        };
        assert_eq!(describe(&with(code("x", Symbology::Qr))), "KI: QR-Code");
        assert_eq!(describe(&with(code("x", Symbology::Code128))), "KI: Strichcode");
        let (a, b) = (with(code("https://a.de", Symbology::Qr)), with(code("https://a.de", Symbology::Code128)));
        assert!(!same_finish(&a, &b) && same_finish(&a, &a));
        let canvas = (230.0, 70.0);
        assert!(structure_alike(&a, &a, canvas) && !structure_alike(&a, &b, canvas));
        assert!(!structure_alike(&a, &with(code("https://b.de", Symbology::Qr)), canvas));
        // An undrawable code shows as a dashed box, a good one stays.
        let bad = with(code("12345", Symbology::Ean13));
        assert!(matches!(drawable(&bad).objects[1].kind, Kind::Rect { style: LineStyle::Dashed, .. }));
        assert!(app("code-preview").renderer.render(&drawable(&bad)).is_ok());
        assert_eq!(drawable(&a), a);
    }

    #[test]
    fn numbers_continue_across_labels_and_after_the_print() {
        let mut app = app("numbering");
        let ctx = egui::Context::default();
        // The menu entries are all automatic fields, none becomes an input field.
        for (_, placeholder) in FIELDS {
            let l = Label::text("29x90", placeholder).unwrap();
            assert!(l.fields().is_empty(), "{placeholder}");
        }
        assert!(FIELDS.iter().any(|(_, p)| *p == "{nr}"));
        let mut label = Label::text("29x90", "Zähler {nr}").unwrap();
        label.numbering = crate::model::Numbering { start: 10, step: 5, digits: 0 };
        app.label = label;
        app.copies = 3;
        app.series = true;
        app.label.objects[0].kind = Kind::Text { text: "Zähler {nr}\nZähler {nr}".into(), font: "Helvetica".into(), bold: true, italic: false, size: 24.0, auto_fit: true, align: Align::Center, invert: false, underline: false, valign: VAlign::Middle, line_spacing: 1.0, spacing: 0.0 };
        app.selected = Some(0);
        let jobs = app.jobs();
        assert_eq!(jobs.len(), 2);
        assert_eq!((jobs[0].numbering.start, jobs[1].numbering.start), (10, 10 + 3 * 5), "the second line continues after three copies");
        assert!(all_text(&jobs[0]).contains("{nr}"), "numbered at print time");
        app.flush_print(&ctx);
        wait(&mut app);
        let got: Vec<_> = sent("Zähler").iter().map(|(l, c)| (l.numbering.start, *c)).collect();
        assert_eq!(got, [(10, 3), (25, 3)]);
        assert_eq!(app.label.numbering.start, 10 + 6 * 5, "the next print continues");
        assert!(app.notice.as_ref().is_some_and(|n| n.text.contains("nächste Nummer: 40")), "{:?}", app.notice.as_ref().map(|n| &n.text));
    }

    #[test]
    fn front_and_back_follow_the_selection_and_are_one_undo_step() {
        let mut app = app("order");
        two_objects(&mut app);
        let (first, second) = (app.label.objects[0].clone(), app.label.objects[1].clone());
        app.selected = Some(0);
        app.quiet();
        app.move_selected(true);
        app.track(false, Instant::now());
        assert_eq!((app.label.objects[0].clone(), app.label.objects[1].clone()), (second.clone(), first.clone()));
        assert_eq!(app.selected, Some(1), "the selection follows the object");
        app.move_selected(false);
        app.track(false, Instant::now() + Duration::from_secs(5));
        assert_eq!((app.selected, app.label.objects[0].clone()), (Some(0), first.clone()));
        app.undo();
        assert_eq!((app.label.objects[0].clone(), app.selected), (second.clone(), Some(1)));
        app.undo();
        assert_eq!((app.label.objects[0].clone(), app.selected), (first, Some(0)));
    }

    #[test]
    fn the_cut_choice_reaches_the_printer_and_the_history() {
        static CUTS: Mutex<Vec<(String, Cut)>> = Mutex::new(Vec::new());
        fn cutting(_: &mut Renderer, label: &Label, _: u32, cut: Cut) -> anyhow::Result<String> {
            CUTS.lock().unwrap_or_else(PoisonError::into_inner).push((all_text(label), cut));
            Ok(String::new())
        }
        let mut app = app("cut");
        app.printer = cutting;
        let ctx = egui::Context::default();
        assert_eq!(app.cut, Cut::Each, "the default is cutting after each label");
        app.label = Label::text("29x90", "Schnitt A").unwrap();
        app.copies = 4;
        app.cut = Cut::End;
        app.flush_print(&ctx);
        wait(&mut app);
        app.label = Label::text("29x90", "Schnitt B").unwrap();
        app.cut = Cut::Each;
        app.flush_print(&ctx);
        wait(&mut app);
        let got: Vec<_> = CUTS.lock().unwrap_or_else(PoisonError::into_inner).clone();
        assert_eq!(got, [("Schnitt A".to_string(), Cut::End), ("Schnitt B".into(), Cut::Each)]);
        let on_disk = history::recent(&app.library);
        assert_eq!((on_disk[1].cut, on_disk[0].cut), (Cut::End, Cut::Each));
        // Printing an entry again brings its cutting back.
        app.open_entry(1, true, &ctx);
        assert_eq!((app.cut, app.copies), (Cut::End, 4));
    }

    #[test]
    fn image_options_make_designs_different() {
        let image = |mode, invert| {
            let mut l = text_label("Sekt", false);
            l.objects.push(Object { x: 1.0, y: 1.0, w: 40.0, h: 40.0, rotation: 0.0, kind: Kind::Image { file: "a.png".into(), mode, invert } });
            l
        };
        let (base, photo, inverted) = (image(ImageMode::Auto, false), image(ImageMode::Photo, false), image(ImageMode::Auto, true));
        let canvas = (230.0, 70.0);
        for other in [&photo, &inverted] {
            assert!(!same_finish(&base, other) && !structure_alike(&base, other, canvas));
        }
        assert!(same_finish(&base, &base.clone()) && structure_alike(&base, &base.clone(), canvas));
    }

    #[test]
    fn ellipses_are_named_and_differ_from_frames() {
        let frame = |shape, style, fill| Object { x: 1.0, y: 1.0, w: 100.0, h: 60.0, rotation: 0.0, kind: Kind::Rect { stroke: 1.5, radius: 0.0, style, fill, shape } };
        assert_eq!(object_name(&frame(Shape::Ellipse, LineStyle::Solid, false)), "Ellipse");
        assert_eq!(object_name(&frame(Shape::Rect, LineStyle::Solid, false)), "Rahmen");
        let with = |o: Object| {
            let mut l = text_label("Sekt", false);
            l.objects.push(o);
            l
        };
        for (style, fill, name) in [(LineStyle::Solid, false, "Ellipse"), (LineStyle::Dashed, false, "gestrichelte Ellipse"), (LineStyle::Double, false, "doppelte Ellipse"), (LineStyle::Solid, true, "gefüllte Ellipse")] {
            assert_eq!(describe(&with(frame(Shape::Ellipse, style, fill))), format!("KI: {name}"));
        }
        let (a, b) = (with(frame(Shape::Rect, LineStyle::Solid, false)), with(frame(Shape::Ellipse, LineStyle::Solid, false)));
        assert!(!same_finish(&a, &b) && !structure_alike(&a, &b, (230.0, 70.0)));
        assert!(same_finish(&b, &b.clone()) && structure_alike(&b, &b.clone(), (230.0, 70.0)));
    }

    #[test]
    fn text_layout_options_make_designs_different() {
        let base = text_label("Sekt", false);
        let changed = |f: fn(&mut Kind)| {
            let mut l = base.clone();
            f(&mut l.objects[0].kind);
            l
        };
        let top = changed(|k| if let Kind::Text { valign, .. } = k { *valign = VAlign::Top });
        let loose = changed(|k| if let Kind::Text { line_spacing, .. } = k { *line_spacing = 1.5 });
        let spaced = changed(|k| if let Kind::Text { spacing, .. } = k { *spacing = 3.0 });
        let canvas = (230.0, 70.0);
        for other in [&top, &loose, &spaced] {
            assert!(!same_finish(&base, other) && !structure_alike(&base, other, canvas));
        }
        assert_eq!(describe(&top), "KI: Text oben");
        assert_eq!(describe(&spaced), "KI: gesperrt");
        assert_eq!(describe(&loose), "KI: mehr Zeilenabstand");
        assert!(same_finish(&base, &base.clone()));
    }

    #[test]
    fn pictures_that_show_nothing_new_are_alike() {
        let mut r = app("alike").renderer;
        let plain = looks(&mut r, &text_label("Erdbeermarmelade", false));
        assert!(alike(&plain, &looks(&mut r, &text_label("Erdbeermarmelade", true))), "bold alone is no news");
        let mut framed = text_label("Erdbeermarmelade", false);
        framed.objects.push(Object { x: 1.0, y: 1.0, w: 200.0, h: 40.0, rotation: 0.0, kind: Kind::rect(1.5, 4.0) });
        assert!(!alike(&plain, &looks(&mut r, &framed)), "a frame is different");
        assert!(!alike(&plain, &looks(&mut r, &text_label("Erdbeermarmelade\n2026", false))), "an extra line is different");
        let mut symbol = text_label("Erdbeermarmelade", false);
        symbol.objects[0].x = 40.0;
        symbol.objects[0].w = 150.0;
        symbol.objects.push(Object { x: 4.0, y: 4.0, w: 30.0, h: 30.0, rotation: 0.0, kind: Kind::Symbol { font: symbols::FONT.into(), code: symbols::SYMBOLS[0].0 } });
        assert!(!alike(&plain, &looks(&mut r, &symbol)), "a symbol is different");
    }

    #[test]
    fn ai_tiles_are_named_by_content_and_duplicates_dropped() {
        let mut app = app("ai-names");
        app.tiles.push(Tile::new("Vorlage x".into(), LAYOUT, text_label("Erdbeermarmelade", false)));
        let mut framed = text_label("Erdbeermarmelade", false);
        framed.objects.push(Object { x: 1.0, y: 1.0, w: 200.0, h: 40.0, rotation: 0.0, kind: Kind::rect(1.5, 4.0) });
        assert_eq!(describe(&framed), "KI: Rahmen");
        assert_eq!(describe(&text_label("a", false)), "KI: Text");
        assert_eq!(describe(&text_label("a\nb", false)), "KI: zwei Zeilen");
        let mut both = framed.clone();
        both.objects.push(Object { x: 4.0, y: 4.0, w: 30.0, h: 30.0, rotation: 0.0, kind: Kind::Symbol { font: symbols::FONT.into(), code: symbols::SYMBOLS[0].0 } });
        assert_eq!(describe(&both), "KI: Symbol + Rahmen");
        for label in [text_label("Erdbeermarmelade", true), framed.clone(), framed.clone(), text_label("Erdbeermarmelade\n2026", false)] {
            let name = describe(&label);
            app.offer(|tiles| unique_name(tiles, name), AI, label);
        }
        let names: Vec<&str> = app.tiles.iter().map(|t| t.source.as_str()).collect();
        assert_eq!(names, ["Vorlage x", "KI: Rahmen", "KI: zwei Zeilen"], "the bold copy and the second frame are dropped");
        app.offer(|tiles| unique_name(tiles, "KI: Rahmen".into()), AI, text_label("a\nb\nc", false));
        assert_eq!(app.tiles.last().unwrap().source, "KI: Rahmen 2");
    }

    #[test]
    fn nothing_is_selected_until_clicked_and_the_text_field_follows() {
        let mut app = app("no-selection");
        assert_eq!((app.selected, app.shown_text()), (None, None));
        app.input = "Erdbeermarmelade".into();
        app.input_changed();
        assert_eq!((app.selected, app.shown_text()), (None, None), "adopting a suggestion selects nothing");
        app.choose(0);
        assert_eq!(app.selected, None);
        app.apply_key(KeyAction::Delete);
        app.apply_key(KeyAction::Nudge(egui::vec2(1.0, 0.0)));
        assert_eq!(app.selected, None);
        app.selected = Some(0);
        assert_eq!(app.shown_text(), Some(0));
        let mut framed = text_label("x", false);
        framed.objects.push(Object { x: 1.0, y: 1.0, w: 20.0, h: 20.0, rotation: 0.0, kind: Kind::rect(1.5, 4.0) });
        app.show(framed, String::new());
        app.selected = Some(1);
        assert_eq!(app.shown_text(), None, "a frame has no text field");
        app.show(new_label("29x90"), String::new());
        assert_eq!(app.selected, None);
        app.series = true;
        assert_eq!(app.shown_text(), Some(0), "a series needs the field for its lines");
    }

    #[test]
    fn a_drag_is_one_undo_step() {
        let mut app = app("undo-drag");
        two_objects(&mut app);
        let (before, t) = (app.label.clone(), Instant::now());
        app.grab_at(egui::pos2(160.0, 40.0), 1.0, (237.0, 73.0));
        for dx in [1.0, 5.0, 12.0] {
            app.drag_to(egui::pos2(160.0 + dx, 40.0), 1.0, false);
            app.track(true, t);
        }
        app.track(false, t);
        let moved = app.label.clone();
        assert_eq!(moved.objects[1].x, 162.0);
        app.undo();
        assert_eq!(app.label, before);
        app.undo();
        assert_eq!(app.label, before, "nothing older to go back to");
        app.redo();
        assert_eq!(app.label, moved);
    }

    #[test]
    fn typing_is_one_step_per_pause() {
        let mut app = app("undo-typing");
        let t = Instant::now();
        let original = text_of(&app.label).to_string();
        for (n, ms) in [0u64, 200, 400, 600].into_iter().enumerate() {
            typed(&mut app, &"x".repeat(n + 1));
            app.track(false, t + Duration::from_millis(ms));
        }
        // A pause longer than a second starts a new step.
        typed(&mut app, "xxxxx neu");
        app.track(false, t + Duration::from_millis(2500));
        app.undo();
        assert_eq!(text_of(&app.label), "xxxx");
        app.undo();
        assert_eq!(text_of(&app.label), original);
        app.redo();
        app.redo();
        assert_eq!(text_of(&app.label), "xxxxx neu");
    }

    #[test]
    fn undoing_an_adopted_tile_restores_the_label_and_the_draft_state() {
        let mut app = app("undo-adopt");
        app.input = "Apfelmus".into();
        app.input_changed();
        app.quiet();
        let (before, preferred) = (app.label.clone(), app.preferred.clone());
        app.choose(1);
        app.track(false, Instant::now());
        assert_ne!(app.label, before);
        // A hand edit pins the draft; undoing it unpins again.
        typed(&mut app, "Eigen");
        app.track(false, Instant::now() + Duration::from_secs(5));
        assert!(app.pinned());
        app.undo();
        assert!(!app.pinned() && app.label == app.tiles[1].label);
        app.undo();
        assert_eq!((&app.label, &app.preferred, app.pinned()), (&before, &preferred, false));
        app.redo();
        app.redo();
        assert_eq!(text_of(&app.label), "Eigen");
        assert!(app.pinned());
    }

    #[test]
    fn undo_stops_a_running_countdown_and_the_stack_is_capped() {
        let mut app = app("undo-cap");
        let (ctx, t) = (egui::Context::default(), Instant::now());
        for n in 0..UNDO_STEPS + 20 {
            app.label.objects[0].x = n as f32;
            app.track(false, t + Duration::from_secs(2 * n as u64));
        }
        assert_eq!(app.edits.len(), UNDO_STEPS);
        app.request_print(&ctx);
        app.undo();
        app.tick_print(&ctx);
        assert!(app.armed.is_none() && app.printing.is_none(), "a changed label is not printed");
    }

    #[test]
    fn command_z_and_shift_command_z_undo_and_redo_in_the_label_text() {
        let mut app = app("undo-keys");
        app.selected = Some(0);
        let ctx = egui::Context::default();
        let none = Modifiers::NONE;
        let run = |app: &mut App, modifiers, events| {
            frame(&ctx, modifiers, events, |ui| {
                app.shortcuts(ui);
                app.properties(ui);
                app.track(false, Instant::now());
            })
        };
        app.focus_text = true;
        run(&mut app, none, vec![]);
        let original = text_of(&app.label).to_string();
        run(&mut app, none, vec![egui::Event::Text("Neu".into())]);
        assert_eq!(text_of(&app.label), "Neu");
        let command = Modifiers::COMMAND;
        run(&mut app, command, vec![press(Key::Z, true, command)]);
        assert_eq!(text_of(&app.label), original, "the field shows the restored text");
        let both = Modifiers::COMMAND | Modifiers::SHIFT;
        run(&mut app, both, vec![press(Key::Z, true, both)]);
        assert_eq!(text_of(&app.label), "Neu");
    }

    #[test]
    fn the_input_line_keeps_its_own_undo() {
        let mut app = app("undo-input");
        let ctx = egui::Context::default();
        compose(&ctx, &mut app, vec![]);
        assert!(ctx.text_edit_focused() && !app.owns_undo(&ctx));
    }

    #[test]
    fn corners_resize_from_that_corner_and_edges_snap() {
        let mut app = app("corners");
        two_objects(&mut app);
        let frame_of = |app: &App| edit::visual(&app.label.objects[1]);
        let canvas = (237.84, 73.44);
        app.grab_at(egui::pos2(170.0, 50.0), 1.0, canvas);
        app.drag_to(egui::pos2(180.0, 58.0), 1.0, false);
        assert_eq!(frame_of(&app), egui::Rect::from_min_max(egui::pos2(150.0, 30.0), egui::pos2(180.0, 58.0)));
        app.grab_at(egui::pos2(150.0, 30.0), 1.0, canvas);
        app.drag_to(egui::pos2(140.0, 25.0), 1.0, false);
        assert_eq!(frame_of(&app), egui::Rect::from_min_max(egui::pos2(140.0, 25.0), egui::pos2(180.0, 58.0)));

        // The centre of the object meets the centre of the label.
        let o = &mut app.label.objects[1];
        (o.x, o.y, o.w, o.h) = (150.0, 30.0, 20.0, 20.0);
        app.grab_at(egui::pos2(160.0, 40.0), 1.0, canvas);
        app.drag_to(egui::pos2(160.0 - 39.0, 40.0), 1.0, true);
        assert!((frame_of(&app).center().x - canvas.0 / 2.0).abs() < 1e-3);
        assert!(app.guides.contains(&Guide { vertical: true, at: canvas.0 / 2.0 }));
        // ⌘ or Alt turns it off.
        app.drag_to(egui::pos2(160.0 - 39.0, 40.0), 1.0, false);
        assert!((frame_of(&app).center().x - 121.0).abs() < 1e-3 && app.guides.is_empty());
        // The left edge meets the right edge of the text (100).
        app.drag_to(egui::pos2(160.0 - 48.0, 40.0), 1.0, true);
        assert_eq!(frame_of(&app).min.x, 100.0);
    }

    #[test]
    fn sideways_objects_resize_in_their_turned_box() {
        let mut app = app("sideways");
        two_objects(&mut app);
        app.label.objects[1].rotation = 90.0;
        (app.label.objects[1].x, app.label.objects[1].w) = (140.0, 40.0);
        // Visual box: 20 wide, 40 high, centred on (160, 40).
        app.grab_at(egui::pos2(170.0, 60.0), 1.0, (237.84, 73.44));
        app.drag_to(egui::pos2(180.0, 70.0), 1.0, false);
        let o = &app.label.objects[1];
        assert_eq!(edit::visual(o), egui::Rect::from_min_max(egui::pos2(150.0, 20.0), egui::pos2(180.0, 70.0)));
        assert_eq!((o.w, o.h), (50.0, 30.0));
    }

    #[test]
    fn nudge_delete_duplicate_and_tab_act_on_the_selection() {
        let mut app = app("keys-actions");
        two_objects(&mut app);
        app.apply_key(KeyAction::Nudge(egui::vec2(5.0, -0.5)));
        let o = &app.label.objects[1];
        assert!((o.x - (150.0 + edit::to_pt(5.0))).abs() < 1e-4 && (o.y - (30.0 - edit::to_pt(0.5))).abs() < 1e-4);
        app.apply_key(KeyAction::Duplicate);
        assert_eq!((app.label.objects.len(), app.selected), (3, Some(2)));
        assert!(app.label.objects[2].x > app.label.objects[1].x);
        app.apply_key(KeyAction::Next(true));
        assert_eq!(app.selected, Some(0));
        app.apply_key(KeyAction::Next(false));
        assert_eq!(app.selected, Some(2));
        app.apply_key(KeyAction::Delete);
        app.selected = Some(0);
        app.apply_key(KeyAction::Delete);
        assert_eq!(app.label.objects.len(), 1);
        app.apply_key(KeyAction::Delete);
        assert_eq!(app.label.objects.len(), 1, "the last object stays");
    }

    #[test]
    fn canvas_keys_work_with_the_focus_on_the_canvas_but_not_in_a_text_field() {
        let mut app = app("keys-focus");
        two_objects(&mut app);
        let ctx = egui::Context::default();
        let none = Modifiers::NONE;
        let key = |app: &mut App, modifiers, events| {
            frame(&ctx, modifiers, events, |ui| {
                app.canvas(ui);
                app.properties(ui);
            })
        };
        app.focus_text = true;
        key(&mut app, none, vec![]);
        key(&mut app, none, vec![]);
        assert!(ctx.text_edit_focused());
        let before = app.label.clone();
        for event in [press(Key::ArrowRight, true, none), press(Key::Delete, true, none), press(Key::D, true, Modifiers::COMMAND)] {
            key(&mut app, event_modifiers(&event), vec![event]);
        }
        assert_eq!((&app.label, app.selected), (&before, Some(1)), "a text field keeps the keys");

        ctx.memory_mut(|m| m.request_focus(egui::Id::new(CANVAS_ID)));
        key(&mut app, none, vec![]);
        key(&mut app, none, vec![]);
        assert!(!ctx.text_edit_focused());
        let x = app.label.objects[1].x;
        key(&mut app, none, vec![press(Key::ArrowRight, true, none)]);
        assert!((app.label.objects[1].x - (x + edit::to_pt(0.5))).abs() < 1e-4);
        let shift = Modifiers::SHIFT;
        key(&mut app, shift, vec![press(Key::ArrowRight, true, shift)]);
        assert!((app.label.objects[1].x - (x + edit::to_pt(5.5))).abs() < 1e-4);
        let command = Modifiers::COMMAND;
        key(&mut app, command, vec![press(Key::D, true, command)]);
        assert_eq!((app.label.objects.len(), app.selected), (3, Some(2)));
        key(&mut app, none, vec![press(Key::Tab, true, none)]);
        assert_eq!(app.selected, Some(0));
        key(&mut app, none, vec![press(Key::Delete, true, none)]);
        assert_eq!(app.label.objects.len(), 2);
    }

    /// Click the middle of `area` the way a mouse does, one event per frame.
    fn click_at(ctx: &egui::Context, at: egui::Pos2, mut body: impl FnMut(&mut egui::Ui)) {
        let button = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        for events in [vec![egui::Event::PointerMoved(at)], vec![button(true)], vec![button(false)]] {
            frame(ctx, Modifiers::NONE, events, &mut body);
        }
    }

    #[test]
    fn the_settings_command_opens_the_window() {
        let mut app = app("settings");
        let ctx = egui::Context::default();
        assert!(!app.settings_open);
        app.run_command(&ctx, Command::Settings);
        assert!(app.settings_open);
        frame(&ctx, Modifiers::NONE, vec![], |ui| app.settings_window(ui.ctx()));
        assert!(app.settings_open, "showing the window keeps it open");
    }

    #[test]
    fn the_object_list_selects_and_a_second_click_deselects() {
        let mut app = app("object-list");
        two_objects(&mut app);
        app.selected = None;
        app.pick(0);
        assert_eq!(app.selected, Some(0));
        app.pick(1);
        assert_eq!(app.selected, Some(1));
        app.pick(1);
        assert_eq!(app.selected, None);
        // A click on a row reports as a click.
        let ctx = egui::Context::default();
        let o = app.label.objects[0].clone();
        let mut at = egui::Pos2::ZERO;
        let mut clicked = false;
        frame(&ctx, Modifiers::NONE, vec![], |ui| at = ui.cursor().min);
        click_at(&ctx, at + egui::vec2(40.0, 10.0), |ui| clicked |= object_row(ui, &o, false).clicked());
        assert!(clicked);
        // Esc deselects, but not while a text field has the focus.
        app.selected = Some(1);
        frame(&ctx, Modifiers::NONE, vec![press(Key::Escape, true, Modifiers::NONE)], |ui| app.shortcuts(ui));
        assert_eq!(app.selected, None);
        frame(&ctx, Modifiers::NONE, vec![], |ui| {
            app.objects_section(ui);
            app.properties(ui);
        });
    }

    #[test]
    fn the_object_buttons_reorder_duplicate_and_delete() {
        let mut app = app("object-tools");
        two_objects(&mut app);
        let (first, second) = (app.label.objects[0].clone(), app.label.objects[1].clone());
        app.selected = Some(0);
        app.object_action(ObjectAction::Front);
        assert_eq!((app.label.objects[1].clone(), app.selected), (first.clone(), Some(1)));
        app.object_action(ObjectAction::Back);
        assert_eq!((app.label.objects[0].clone(), app.selected), (first.clone(), Some(0)));
        app.object_action(ObjectAction::Duplicate);
        assert_eq!((app.label.objects.len(), app.selected), (3, Some(2)));
        app.object_action(ObjectAction::Delete);
        app.object_action(ObjectAction::Delete);
        assert_eq!(app.label.objects.len(), 1);
        app.object_action(ObjectAction::Delete);
        assert_eq!(app.label.objects.len(), 1, "the last object stays");
        assert_eq!(app.label.objects[0], first);
        assert_ne!(first, second);
    }

    #[test]
    fn rotation_buttons_set_the_angle() {
        let ctx = egui::Context::default();
        let mut rotation = 0.0;
        let (mut at, mut width) = (egui::Pos2::ZERO, 0.0);
        frame(&ctx, Modifiers::NONE, vec![], |ui| {
            at = ui.cursor().min;
            width = ui.available_width();
            rotation_row(ui, &mut rotation);
        });
        for (cell, degrees) in [(3, 270.0), (1, 90.0), (2, 180.0), (0, 0.0)] {
            click_at(&ctx, at + egui::vec2(width * (cell as f32 + 0.5) / 4.0, 13.0), |ui| rotation_row(ui, &mut rotation));
            assert_eq!(rotation, degrees);
        }
    }

    fn event_modifiers(event: &egui::Event) -> Modifiers {
        match event {
            egui::Event::Key { modifiers, .. } => *modifiers,
            _ => Modifiers::NONE,
        }
    }
}
