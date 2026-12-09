//! One window: type what the label is for, pick a finished suggestion or edit it,
//! press Enter. Templates left, print settings right.

use crate::library::Library;
use crate::model::{media, today, Align, Kind, Label, Object, Orientation, MEDIA, PX_PER_PT};
use crate::ops;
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
const TILE: egui::Vec2 = egui::vec2(200.0, 76.0);
const BLUE: egui::Color32 = egui::Color32::from_rgb(0, 122, 255);
const RED: egui::Color32 = egui::Color32::from_rgb(220, 60, 50);
const GREEN: egui::Color32 = egui::Color32::from_rgb(40, 170, 80);

pub fn run(start: Option<String>) -> anyhow::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([1180.0, 760.0]).with_min_inner_size([900.0, 560.0]),
        ..Default::default()
    };
    eframe::run_native("OpenLabelr", options, Box::new(move |_| {
        let mut app = App::new();
        if let Some(text) = start {
            app.input = text;
            app.input_changed();
        }
        Ok(Box::new(app))
    }))
        .map_err(|e| anyhow::anyhow!("Fenster konnte nicht geöffnet werden: {e}"))
}

type Printer = fn(&mut Renderer, &Label, u32) -> anyhow::Result<String>;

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

struct Notice {
    text: String,
    /// Raw reason, shown on hover.
    detail: Option<String>,
    error: bool,
    at: Instant,
}

/// A print waiting out its countdown, with what the user saw when pressing Enter.
struct Armed {
    deadline: Instant,
    seen: (Label, BTreeMap<String, String>),
}

type Answer = mpsc::Receiver<anyhow::Result<Vec<Label>>>;

fn upload(ctx: &egui::Context, name: &str, bitmap: &Bitmap) -> egui::TextureHandle {
    let image = egui::ColorImage::from_gray([bitmap.width as usize, bitmap.height as usize], &bitmap.pixels);
    ctx.load_texture(name, image, egui::TextureOptions::LINEAR)
}

fn picture(ctx: &egui::Context, renderer: &mut Renderer, label: &Label, name: &str) -> Option<egui::TextureHandle> {
    let bitmap = renderer.render(&label.filled(&BTreeMap::new(), &today())).ok()?;
    Some(upload(ctx, name, &bitmap))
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
    if selected {
        painter.rect_stroke(rect.expand(3.0), 4.0, egui::Stroke::new(3.0, egui::Color32::from_rgb(0, 122, 255)), egui::StrokeKind::Outside);
    }
    response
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
    /// Tiles per row as last laid out, for the arrow keys.
    cols: usize,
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
    command_down: bool,
    symbol_pictures: BTreeMap<u32, egui::TextureHandle>,
    library: Library,
    renderer: Renderer,
    families: Vec<String>,
    settings: Settings,
    templates: Vec<String>,
    search: String,
    name: String,
    label: Label,
    values: BTreeMap<String, String>,
    selected: usize,
    copies: u32,
    series: bool,
    notice: Option<Notice>,
    ai_down: bool,
    armed: Option<Armed>,
    printer_ok: Option<bool>,
    printer_rx: Option<mpsc::Receiver<bool>>,
    preview: Option<egui::TextureHandle>,
    /// What the preview was rendered from.
    rendered: Option<Label>,
    focus_text: bool,
    delete_armed: bool,
    ai_key: String,
    resizing: bool,
}

fn new_label(media_id: &str) -> Label {
    Label::text(media_id, "Text").unwrap_or_else(|_| unreachable!("built-in media id"))
}

impl App {
    fn new() -> Self {
        Self::with(Library::open_default(), crate::print::print)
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
            label: new_label("29x90"),
            values: BTreeMap::new(),
            selected: 0,
            copies: 1,
            series: false,
            notice: None,
            ai_down: false,
            armed: None,
            printer_ok: None,
            printer_rx: None,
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
            cols: 3,
            reveal: false,
            typed_at: Instant::now(),
            ai_asked: String::new(),
            apple_asked: String::new(),
            apple_job: None,
            ai_job: None,
            change: String::new(),
            change_job: None,
            symbol_search: String::new(),
            command_down: false,
            symbol_pictures: BTreeMap::new(),
            ai_key: String::new(),
            resizing: false,
        };
        app.refresh();
        app
    }

    /// Reload the template list and everything derived from it.
    fn refresh(&mut self) {
        self.templates = self.library.list();
        self.stored = self.templates.iter().filter_map(|n| Some((n.clone(), self.library.load(n).ok()?))).collect();
        self.thumbnails.clear();
    }

    /// Take a label into preview and editor without moving the keyboard focus.
    fn adopt(&mut self, label: Label) {
        let focus = self.focus_text;
        self.show(label, String::new());
        self.focus_text = focus;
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
        let found = suggest::suggest(text, &self.label.media, &self.stored);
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
        !self.settings.ai_base_url.is_empty() && !self.settings.ai_model.is_empty()
    }

    fn ask_ai(&mut self, ctx: &egui::Context) {
        let (tx, rx) = mpsc::channel();
        let (settings, text, media_id, ctx) = (self.settings.clone(), self.typed().to_string(), self.label.media.clone(), ctx.clone());
        self.ai_asked = text.clone();
        std::thread::spawn(move || {
            let _ = tx.send(crate::ai::variants(&settings, &text, &media_id));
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
                        for s in suggest::from_parts(&p.title, &p.detail, crate::apple::symbol_code(&p.symbol), &self.label.media) {
                            if self.tiles.iter().all(|t| t.label != s.label) {
                                self.tiles.push(Tile::new(format!("Apple: {}", s.source), APPLE, s.label));
                            }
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
                                self.tiles.extend(labels.into_iter().enumerate().map(|(n, label)| Tile::new(format!("KI {}", n + 1), AI, label)));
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
        let untouched = self.label == new_label(&self.label.media) && self.input.is_empty();
        if untouched {
            let result = ops::image_label(&self.library, &self.library.image_dir().join(&file), &self.label.media);
            if let Some(label) = self.report(result) {
                self.show(label, String::new());
                self.focus_input = false;
            }
        } else {
            let (cw, ch) = self.renderer.canvas_pt(&self.label).unwrap_or((200.0, 70.0));
            let side = (ch.min(cw) - 8.0).max(8.0);
            self.label.objects.push(Object { x: 4.0, y: 4.0, w: side, h: side, rotation: 0.0, kind: Kind::Image { file } });
            self.selected = self.label.objects.len() - 1;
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
        self.label = label;
        self.name = name;
        self.values.clear();
        self.selected = self.label.objects.iter().position(|o| matches!(o.kind, Kind::Text { .. })).unwrap_or(0);
        self.series = false;
        self.adopted = self.label.clone();
        self.focus_text = true;
        self.delete_armed = false;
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
        }
    }

    /// The labels the print button produces: one, or one per line in series mode.
    fn jobs(&self) -> Vec<Label> {
        let date = today();
        let fields = self.label.fields();
        if !self.series {
            return vec![self.label.filled(&self.values, &date)];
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
                    self.label.filled(&values, &date)
                })
                .collect()
        } else if let Some(Kind::Text { text, .. }) = self.label.objects.get(self.selected).map(|o| &o.kind) {
            text.lines()
                .filter(|l| !l.trim().is_empty())
                .map(|line| {
                    let mut label = self.label.clone();
                    if let Kind::Text { text, .. } = &mut label.objects[self.selected].kind {
                        *text = line.into();
                    }
                    label.filled(&self.values, &date)
                })
                .collect()
        } else {
            Vec::new()
        }
    }

    /// Enter and the button: start the countdown, or send now when it already runs.
    fn request_print(&mut self) {
        if self.armed.is_some() {
            self.flush_print();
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
            self.flush_print();
        }
    }

    fn flush_print(&mut self) {
        self.armed = None;
        let jobs = self.jobs();
        if jobs.is_empty() {
            self.fail("Nichts zu drucken");
            return;
        }
        for (i, job) in jobs.iter().enumerate() {
            if let Err(e) = (self.printer)(&mut self.renderer, job, self.copies) {
                self.fail(format!("{e:#} ({i} von {} gedruckt)", jobs.len()));
                return;
            }
        }
        self.ok(format!("{} Etikett(en) an den Drucker geschickt", jobs.len() * self.copies as usize));
        self.copies = 1;
    }

    /// Ask for the printer on a thread: the check runs external tools.
    fn poll_printer(&mut self, ctx: &egui::Context) {
        let rx = self.printer_rx.get_or_insert_with(|| {
            let (tx, rx) = mpsc::channel();
            let ctx = ctx.clone();
            std::thread::spawn(move || {
                loop {
                    let ok = std::env::var_os("OPENLABELR_DRY_RUN").is_some() || crate::print::status().connected;
                    if tx.send(ok).is_err() {
                        break;
                    }
                    ctx.request_repaint();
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
        } else {
            let result = self.library.add_image(path);
            if let Some(file) = self.report(result) {
                self.place_image(file);
            }
        }
    }

    fn templates_panel(&mut self, ui: &mut egui::Ui) {
        ui.add(egui::TextEdit::singleline(&mut self.search).hint_text("Suchen"));
        ui.horizontal(|ui| {
            if ui.button("+ Neu").clicked() {
                self.show(new_label(&self.label.media), String::new());
                self.input.clear();
                self.tiles.clear();
                self.preferred.clear();
                self.focus_input = true;
                self.focus_text = false;
            }
            if ui.button("Importieren…").clicked() {
                if let Some(files) = rfd::FileDialog::new().add_filter("Vorlagen, Bilder, PDF", &["lbx", "png", "jpg", "jpeg", "bmp", "gif", "pdf"]).pick_files() {
                    for file in files {
                        self.open_file(&file);
                    }
                }
            }
        });
        ui.separator();
        let needle = self.search.to_lowercase();
        let mut chosen = None;
        egui::ScrollArea::vertical().show(ui, |ui| {
            for (name, label) in self.stored.iter().filter(|(n, _)| n.to_lowercase().contains(&needle)) {
                if !self.thumbnails.contains_key(name) {
                    if let Some(picture) = picture(ui.ctx(), &mut self.renderer, label, name) {
                        self.thumbnails.insert(name.clone(), picture);
                    }
                }
                let selected = *name == self.name;
                if let Some(texture) = self.thumbnails.get(name) {
                    if thumbnail(ui, texture, egui::vec2(ui.available_width(), 62.0), selected).clicked() {
                        chosen = Some(name.clone());
                    }
                }
                if ui.selectable_label(selected, name).clicked() {
                    chosen = Some(name.clone());
                }
                ui.add_space(6.0);
            }
        });
        if let Some(name) = chosen {
            let result = self.library.load(&name);
            if let Some(label) = self.report(result) {
                self.show(label, name);
                self.input.clear();
                self.tiles.clear();
                self.preferred.clear();
                self.focus_input = false;
                self.notice = None;
            }
        }
    }

    /// Add objects and change the selected one.
    fn adjust(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            let (cw, ch) = self.renderer.canvas_pt(&self.label).unwrap_or((200.0, 70.0));
            let mut add = None;
            let mut paste = false;
            if ui.button("+ Text").clicked() {
                add = Some(match new_label(&self.label.media).objects.remove(0).kind {
                    k @ Kind::Text { .. } => Object { x: 4.0, y: 4.0, w: cw * 0.6, h: ch * 0.4, rotation: 0.0, kind: k },
                    _ => unreachable!("a text label holds text"),
                });
            }
            if ui.button("+ Rahmen").clicked() {
                add = Some(Object { x: 1.0, y: 1.0, w: cw - 2.0, h: ch - 2.0, rotation: 0.0, kind: Kind::Rect { stroke: 1.5, radius: 4.0 } });
            }
            if ui.button("Einfügen").on_hover_text("Bild aus der Zwischenablage").clicked() {
                paste = true;
            }
            if ui.button("+ Bild").clicked() {
                if let Some(file) = rfd::FileDialog::new().add_filter("Bild oder PDF", &["png", "jpg", "jpeg", "bmp", "gif", "pdf"]).pick_file() {
                    let result = self.library.add_image(&file);
                    if let Some(file) = self.report(result) {
                        add = Some(Object { x: 4.0, y: 4.0, w: ch - 8.0, h: ch - 8.0, rotation: 0.0, kind: Kind::Image { file } });
                    }
                }
            }
            if paste {
                self.paste();
            }
            if let Some(object) = add {
                self.label.objects.push(object);
                self.selected = self.label.objects.len() - 1;
                self.focus_text = true;
            }
        });

        let mut remove = false;
        let count = self.label.objects.len();
        if let Some(o) = self.label.objects.get_mut(self.selected) {
            egui::Grid::new("geometry").num_columns(4).show(ui, |ui| {
                ui.label("X");
                ui.add(egui::DragValue::new(&mut o.x).speed(0.5));
                ui.label("Y");
                ui.add(egui::DragValue::new(&mut o.y).speed(0.5));
                ui.end_row();
                ui.label("B");
                ui.add(egui::DragValue::new(&mut o.w).range(2.0..=2800.0));
                ui.label("H");
                ui.add(egui::DragValue::new(&mut o.h).range(2.0..=2800.0));
                ui.end_row();
            });
            ui.add(egui::Slider::new(&mut o.rotation, 0.0..=270.0).step_by(90.0).text("Drehung"));
            match &mut o.kind {
                Kind::Text { font, bold, italic, size, auto_fit, align, .. } => {
                    egui::ComboBox::from_id_salt("font").width(180.0).selected_text(font.clone()).show_ui(ui, |ui| {
                        for family in &self.families {
                            ui.selectable_value(font, family.clone(), family);
                        }
                    });
                    ui.horizontal(|ui| {
                        ui.checkbox(bold, "Fett");
                        ui.checkbox(italic, "Kursiv");
                    });
                    ui.checkbox(auto_fit, "Größe automatisch");
                    if !*auto_fit {
                        ui.add(egui::DragValue::new(size).range(4.0..=400.0).suffix(" pt"));
                    }
                    ui.horizontal(|ui| {
                        ui.selectable_value(align, Align::Left, "Links");
                        ui.selectable_value(align, Align::Center, "Mitte");
                        ui.selectable_value(align, Align::Right, "Rechts");
                    });
                }
                Kind::Rect { stroke, radius } => {
                    ui.add(egui::Slider::new(stroke, 0.5..=8.0).text("Linie"));
                    ui.add(egui::Slider::new(radius, 0.0..=20.0).text("Ecken"));
                }
                Kind::Image { .. } | Kind::Symbol { .. } => {}
            }
            remove = count > 1 && ui.button("Objekt entfernen").clicked();
        }
        if remove {
            self.label.objects.remove(self.selected);
            self.selected = 0;
        }

        ui.collapsing("Symbol einfügen", |ui| self.symbol_picker(ui));
    }

    fn symbol_picker(&mut self, ui: &mut egui::Ui) {
        ui.add(egui::TextEdit::singleline(&mut self.symbol_search).hint_text("z. B. Werkzeug, Apfel"));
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
        egui::ScrollArea::vertical().id_salt("symbols").max_height(200.0).show(ui, |ui| {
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
            let (cw, ch) = self.renderer.canvas_pt(&self.label).unwrap_or((200.0, 70.0));
            let side = (ch.min(cw) - 8.0).max(8.0);
            let kind = Kind::Symbol { font: symbols::FONT.into(), code };
            self.label.objects.push(Object { x: 4.0, y: 4.0, w: side, h: side, rotation: 0.0, kind });
            self.selected = self.label.objects.len() - 1;
        }
    }

    fn printer_line(&self, ui: &mut egui::Ui) {
        let (color, text) = match self.printer_ok {
            Some(true) => (GREEN, "Drucker verbunden"),
            Some(false) => (RED, "Drucker nicht verbunden"),
            None => (egui::Color32::GRAY, "Drucker wird gesucht …"),
        };
        ui.horizontal(|ui| {
            let (dot, _) = ui.allocate_exact_size(egui::vec2(12.0, 12.0), egui::Sense::hover());
            ui.painter().circle_filled(dot.center(), 5.0, color);
            ui.label(text);
        });
    }

    fn properties_panel(&mut self, ui: &mut egui::Ui) {
        self.printer_line(ui);
        ui.separator();
        let pinned = self.pinned();
        let mut layout_changed = false;
        ui.label("Medium");
        let current = media(&self.label.media).map(|m| m.title).unwrap_or("?");
        let mut media_changed = false;
        egui::ComboBox::from_id_salt("media").selected_text(current).show_ui(ui, |ui| {
            for m in MEDIA {
                if ui.selectable_label(self.label.media == m.id, m.title).clicked() && self.label.media != m.id {
                    let full = self.label.objects.len() == 1;
                    self.label.media = m.id.into();
                    self.label.length = None;
                    media_changed = true;
                    layout_changed = true;
                    // A single object keeps filling the label.
                    if full {
                        let long = m.long().unwrap_or(200.0);
                        let o = &mut self.label.objects[0];
                        (o.x, o.y) = (0.0, 0.0);
                        (o.w, o.h) = match self.label.orientation {
                            Orientation::Landscape => (long, m.cross()),
                            Orientation::Portrait => (m.cross(), long),
                        };
                    }
                }
            }
        });
        ui.horizontal(|ui| {
            let before = self.label.orientation;
            ui.radio_value(&mut self.label.orientation, Orientation::Landscape, "Quer");
            ui.radio_value(&mut self.label.orientation, Orientation::Portrait, "Hoch");
            if before != self.label.orientation {
                layout_changed = true;
                if self.label.objects.len() == 1 {
                    let o = &mut self.label.objects[0];
                    std::mem::swap(&mut o.w, &mut o.h);
                }
            }
        });

        // Medium and orientation are not edits of the draft.
        if layout_changed && !pinned {
            self.adopted = self.label.clone();
        }
        if media_changed && !self.input.is_empty() {
            self.propose(pinned);
        }

        ui.separator();
        egui::CollapsingHeader::new("Anpassen").show(ui, |ui| self.adjust(ui));

        ui.separator();
        ui.label("Vorlage");
        ui.add(egui::TextEdit::singleline(&mut self.name).hint_text("Name"));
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
                            self.show(new_label(&self.label.media), String::new());
                        }
                    } else {
                        self.delete_armed = true;
                    }
                }
            }
        });

        ui.separator();
        ui.horizontal(|ui| {
            ui.label("Anzahl");
            ui.add(egui::DragValue::new(&mut self.copies).range(1..=crate::print::MAX_COPIES));
        });
        ui.checkbox(&mut self.series, "Serie: je Zeile ein Etikett");
        let waiting = self.armed.is_some();
        let connected = self.printer_ok != Some(false);
        let text = if waiting {
            "Abbrechen  (Esc)"
        } else if connected {
            "Drucken  (Enter)"
        } else {
            "Drucker nicht verbunden"
        };
        let clicked = ui.add_enabled(connected, egui::Button::new(text).min_size(egui::vec2(ui.available_width(), 34.0))).clicked();
        if !connected {
            ui.small("QL-700 einschalten und per USB anschließen.");
        }
        if clicked {
            if waiting {
                self.cancel_print("Druck abgebrochen");
            } else {
                self.request_print();
            }
        }

        ui.separator();
        ui.collapsing("KI-Einstellungen", |ui| {
            if crate::apple::installed() {
                let mut on = !self.settings.apple_off;
                if ui.checkbox(&mut on, "Apple Intelligence (auf diesem Mac)").changed() {
                    self.settings.apple_off = !on;
                    let result = self.settings.save();
                    self.report(result);
                }
            }
            ui.label("Basis-URL (OpenAI-kompatibel)");
            ui.add(egui::TextEdit::singleline(&mut self.settings.ai_base_url).hint_text("http://localhost:11434/v1"));
            ui.label("Modell");
            ui.text_edit_singleline(&mut self.settings.ai_model);
            ui.label("API-Schlüssel (leer = unverändert)");
            ui.add(egui::TextEdit::singleline(&mut self.ai_key).password(true));
            let mut automatic = !self.settings.ai_manual;
            ui.checkbox(&mut automatic, "Schon beim Tippen vorschlagen");
            self.settings.ai_manual = !automatic;
            if ui.button("Sichern").clicked() {
                let mut result = self.settings.save();
                if result.is_ok() && !self.ai_key.is_empty() {
                    result = settings::set_api_key(&self.ai_key);
                    self.ai_key.clear();
                }
                if self.report(result).is_some() {
                    self.ok("KI-Einstellungen gesichert");
                }
            }
        });
    }

    /// Arrow keys walk the grid while the input line has focus.
    fn arrow_keys(&mut self, ui: &egui::Ui) {
        let (dx, dy) = ui.input_mut(|i| {
            if !i.modifiers.is_none() {
                return (0, 0);
            }
            let mut pressed = |key| i.consume_key(Modifiers::NONE, key) as isize;
            (pressed(Key::ArrowRight) - pressed(Key::ArrowLeft), pressed(Key::ArrowDown) - pressed(Key::ArrowUp))
        });
        let slots = self.slots();
        let current = self.chosen();
        let Some(mut at) = slots.iter().position(|s| matches!(s, Slot::Tile(i) if Some(*i) == current)) else { return };
        let step = if dx != 0 { dx } else { dy * self.cols as isize };
        if step == 0 {
            return;
        }
        // Skip places still waiting for their answer.
        loop {
            let next = at as isize + step;
            let Some(slot) = usize::try_from(next).ok().and_then(|n| slots.get(n)) else { return };
            at = next as usize;
            if let Slot::Tile(i) = slot {
                self.choose(*i);
                self.reveal = true;
                return;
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
            }
            if field.lost_focus() && enter && !self.input.trim().is_empty() {
                self.request_print();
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
        if self.pinned() && !self.typed().trim().is_empty() {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("Entwurf angepasst – die Eingabe oben ändert ihn nicht mehr.").color(BLUE));
                if ui.button("Neu vorschlagen").clicked() {
                    self.propose(false);
                }
            });
        }
        self.tile_grid(ui);
    }

    /// Suggestions as a wrapping grid, two rows high, scrolling vertically.
    fn tile_grid(&mut self, ui: &mut egui::Ui) {
        let slots = self.slots();
        if slots.is_empty() {
            return;
        }
        let gap = ui.spacing().item_spacing;
        let cols = (((ui.available_width() + gap.x) / (TILE.x + gap.x)) as usize).max(1);
        self.cols = cols;
        let cell = TILE.y + gap.y + ui.text_style_height(&egui::TextStyle::Small);
        let selected = self.chosen();
        let reveal = std::mem::take(&mut self.reveal);
        let mut clicked = None;
        egui::ScrollArea::vertical().id_salt("tiles").max_height(2.0 * cell + gap.y + 4.0).auto_shrink([false, true]).show(ui, |ui| {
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
                                ui.painter().rect_filled(area, 4.0, ui.visuals().faint_bg_color);
                                ui.put(egui::Rect::from_center_size(area.center(), egui::vec2(24.0, 24.0)), egui::Spinner::new());
                                ui.small(*name);
                            }
                        });
                    }
                });
            }
        });
        ui.small("Pfeiltasten oder Klick wählen · Enter druckt nach 2 s · ⌘S speichert als Vorlage");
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
                    .desired_width(ui.available_width() - 30.0),
            );
            let enter = ui.input(|i| i.key_pressed(Key::Enter));
            if field.lost_focus() && enter && !self.change.trim().is_empty() && self.change_job.is_none() {
                self.ask_change(ui.ctx());
            }
            if self.change_job.is_some() {
                ui.spinner();
            }
        });
    }

    fn canvas(&mut self, ui: &mut egui::Ui) {
        // Placeholders are shown filled once a value is typed.
        let shown = self.label.filled(&self.values, &today());
        if self.rendered.as_ref() != Some(&shown) {
            match self.renderer.render(&shown) {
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
        let room = egui::vec2(ui.available_width() - 24.0, (ui.available_height() - 190.0).max(90.0));
        let scale = (room.x / size.x).min(room.y / size.y).min(1.0);
        let (area, response) = ui.allocate_exact_size(egui::vec2(ui.available_width(), size.y * scale + 24.0), egui::Sense::click_and_drag());
        let rect = egui::Rect::from_center_size(area.center(), size * scale);
        let painter = ui.painter();
        painter.rect_filled(rect.expand(6.0), 8.0, egui::Color32::WHITE);
        painter.image(texture.id(), rect, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), egui::Color32::WHITE);

        // Screen points per label point.
        let unit = scale * PX_PER_PT;
        let boxed = |o: &Object| egui::Rect::from_min_size(rect.min + egui::vec2(o.x, o.y) * unit, egui::vec2(o.w, o.h) * unit);
        if let Some(pos) = response.interact_pointer_pos() {
            if response.drag_started() || response.clicked() {
                let origin = ui.input(|i| i.pointer.press_origin()).unwrap_or(pos);
                let on_handle = self.label.objects.get(self.selected).is_some_and(|o| boxed(o).max.distance(origin) < 12.0);
                self.resizing = on_handle;
                if !on_handle {
                    if let Some(i) = self.label.objects.iter().rposition(|o| boxed(o).contains(origin)) {
                        self.selected = i;
                    }
                }
            }
            if response.dragged() {
                let delta = response.drag_delta() / unit;
                if let Some(o) = self.label.objects.get_mut(self.selected) {
                    if self.resizing {
                        o.w = (o.w + delta.x).max(4.0);
                        o.h = (o.h + delta.y).max(4.0);
                    } else {
                        o.x += delta.x;
                        o.y += delta.y;
                    }
                }
            }
        }
        if self.label.objects.len() > 1 {
            if let Some(o) = self.label.objects.get(self.selected) {
                let r = boxed(o);
                painter.rect_stroke(r, 0.0, egui::Stroke::new(1.0, egui::Color32::from_rgb(0, 122, 255)), egui::StrokeKind::Outside);
                painter.circle_filled(r.max, 5.0, egui::Color32::from_rgb(0, 122, 255));
            }
        }
    }

    /// One fixed-height place for the countdown and for messages, so nothing jumps.
    fn status_strip(&mut self, ui: &mut egui::Ui) {
        let mut cancel = false;
        ui.allocate_ui(egui::vec2(ui.available_width(), 38.0), |ui| {
            ui.set_min_height(38.0);
            if let Some(armed) = &self.armed {
                let secs = armed.deadline.saturating_duration_since(Instant::now()).as_secs_f32().ceil() as u32;
                egui::Frame::new().fill(egui::Color32::from_rgb(200, 90, 0)).corner_radius(6.0).inner_margin(egui::Margin::symmetric(10, 4)).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new(format!("Druckt in {secs} s …")).heading().strong().color(egui::Color32::WHITE));
                        cancel = ui.button("Abbrechen (Esc)").clicked();
                        ui.label(egui::RichText::new("Enter druckt sofort").color(egui::Color32::WHITE));
                    });
                });
            } else if let Some(notice) = &self.notice {
                let mut close = false;
                ui.horizontal(|ui| {
                    let text = if notice.error {
                        let (dot, _) = ui.allocate_exact_size(egui::vec2(16.0, 16.0), egui::Sense::hover());
                        ui.painter().circle_filled(dot.center(), 8.0, RED);
                        ui.painter().text(dot.center(), egui::Align2::CENTER_CENTER, "!", egui::FontId::proportional(12.0), egui::Color32::WHITE);
                        egui::RichText::new(&notice.text).color(RED)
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

    /// Text of the selected object, or the placeholder fields of the template.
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
            let r = ui.add(egui::TextEdit::multiline(value).desired_rows(rows).desired_width(f32::INFINITY).return_key(newline));
            if self.focus_text && i == 0 {
                r.request_focus();
                self.focus_text = false;
            }
            print |= enter && r.has_focus();
        }
        if let Some(Kind::Text { text, .. }) = self.label.objects.get_mut(self.selected).map(|o| &mut o.kind) {
            ui.horizontal(|ui| {
                let title = if fields.is_empty() { "Text auf dem Etikett (Shift+Enter: neue Zeile)" } else { "Vorlagentext" };
                ui.label(title).on_hover_text("{datum} wird beim Drucken zum heutigen Datum.\nÄnderungen hier gelten als Entwurf: die Eingabe oben überschreibt sie nicht mehr.");
                ui.small("{datum} = heutiges Datum");
            });
            let id = egui::Id::new("label-text");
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
            self.request_print();
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.poll_printer(ui.ctx());
        self.poll_apple(ui.ctx());
        self.poll_ai(ui.ctx());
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
        if ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::S)) {
            self.save();
        }

        egui::Panel::left("templates").default_size(200.0).show(ui, |ui| self.templates_panel(ui));
        egui::Panel::right("properties").default_size(250.0).show(ui, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| self.properties_panel(ui));
        });
        egui::CentralPanel::default().show(ui, |ui| {
            self.compose(ui);
            ui.separator();
            self.canvas(ui);
            self.status_strip(ui);
            self.change_row(ui);
            self.editor(ui);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    thread_local! {
        /// What the fake printer received; every test runs on its own thread.
        static SENT: RefCell<Vec<(Label, u32)>> = const { RefCell::new(Vec::new()) };
    }

    fn fake(_: &mut Renderer, label: &Label, copies: u32) -> anyhow::Result<String> {
        SENT.with(|s| s.borrow_mut().push((label.clone(), copies)));
        Ok(String::new())
    }

    fn sent() -> Vec<(Label, u32)> {
        SENT.with(|s| s.borrow().clone())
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
    fn typing_replaces_template_text_and_enter_prints() {
        let mut app = app("editor");
        app.show(new_label("29x90"), "Gläser".into());
        let ctx = egui::Context::default();
        let none = Modifiers::NONE;
        let run = |app: &mut App, modifiers, events| frame(&ctx, modifiers, events, |ui| app.editor(ui));
        run(&mut app, none, vec![]);
        run(&mut app, none, vec![egui::Event::Text("Apfelmus".into())]);
        assert_eq!(text_of(&app.label), "Apfelmus");
        run(&mut app, Modifiers::SHIFT, vec![press(Key::Enter, true, Modifiers::SHIFT)]);
        assert_eq!(text_of(&app.label), "Apfelmus\n");
        assert!(app.armed.is_none(), "Shift+Enter must not print");
        run(&mut app, none, vec![press(Key::Enter, false, none), egui::Event::Text("2026".into())]);
        run(&mut app, none, vec![enter()]);
        assert!(app.armed.is_some() && sent().is_empty(), "Enter only starts the countdown");
        run(&mut app, none, vec![press(Key::Enter, false, none), enter()]);
        let printed = sent();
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
        compose(&ctx, &mut app, vec![press(Key::ArrowRight, true, Modifiers::NONE)]);
        assert_eq!(app.chosen(), Some(1));
        assert_eq!(app.label, app.tiles[1].label);
        // Down moves a whole row, if there is one.
        let below = 1 + app.cols;
        compose(&ctx, &mut app, vec![press(Key::ArrowRight, false, Modifiers::NONE), press(Key::ArrowDown, true, Modifiers::NONE)]);
        assert_eq!(app.chosen(), Some(if below < app.tiles.len() { below } else { 1 }));
        compose(&ctx, &mut app, vec![press(Key::ArrowDown, false, Modifiers::NONE), press(Key::ArrowUp, true, Modifiers::NONE)]);
        assert_eq!(app.chosen(), Some(1));
        compose(&ctx, &mut app, vec![press(Key::Enter, true, Modifiers::NONE)]);
        assert!(app.armed.is_some() && sent().is_empty());
        compose(&ctx, &mut app, vec![press(Key::Enter, false, Modifiers::NONE), enter()]);
        let printed = sent();
        assert_eq!(printed.len(), 1);
        assert!(matches!(&printed[0].0.objects[0].kind, Kind::Text { text, .. } if text == "Erdbeermarmelade"));
        assert!(matches!(&printed[0].0.objects[1].kind, Kind::Text { text, .. } if !text.contains('{')), "date is filled in");
    }

    #[test]
    fn countdown_sends_when_time_is_up_and_resets_copies() {
        let mut app = app("countdown");
        let ctx = egui::Context::default();
        app.input = "Kiste x6".into();
        app.input_changed();
        assert_eq!((app.copies, app.typed()), (6, "Kiste"));
        app.request_print();
        app.tick_print(&ctx);
        assert!(sent().is_empty(), "still counting");
        app.armed.as_mut().unwrap().deadline = Instant::now();
        app.tick_print(&ctx);
        assert_eq!(sent().len(), 1);
        assert_eq!(sent()[0].1, 6);
        assert_eq!(app.copies, 1);
        assert!(app.armed.is_none());
        assert!(matches!(&app.notice, Some(n) if !n.error));
    }

    #[test]
    fn cancel_and_edits_stop_the_countdown() {
        let mut app = app("cancel");
        let ctx = egui::Context::default();
        app.input = "Kiste".into();
        app.input_changed();
        app.request_print();
        app.cancel_print("Druck abgebrochen");
        app.request_print();
        assert!(app.armed.is_some());
        app.cancel_print("Druck abgebrochen");
        assert!(app.armed.is_none());
        // A label changed during the countdown is not sent.
        app.request_print();
        app.armed.as_mut().unwrap().deadline = Instant::now();
        app.label.objects[0].x += 1.0;
        app.tick_print(&ctx);
        assert!(app.armed.is_none() && sent().is_empty());
        // A missing printer blocks the countdown.
        app.printer_ok = Some(false);
        app.request_print();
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
}
