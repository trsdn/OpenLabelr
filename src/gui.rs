//! One window: templates left, label in the middle, properties and print right.

use crate::library::Library;
use crate::model::{media, today, Align, Kind, Label, Object, Orientation, MEDIA, PX_PER_PT};
use crate::ops;
use crate::render::Renderer;
use crate::settings::{self, Settings};
use eframe::egui::{self, Key, KeyboardShortcut, Modifiers};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc;

pub fn run() -> anyhow::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([1100.0, 640.0]).with_min_inner_size([860.0, 480.0]),
        ..Default::default()
    };
    eframe::run_native("OpenLabelr", options, Box::new(|_| Ok(Box::new(App::new()))))
        .map_err(|e| anyhow::anyhow!("Fenster konnte nicht geöffnet werden: {e}"))
}

type Printer = fn(&mut Renderer, &Label, u32) -> anyhow::Result<String>;

struct App {
    printer: Printer,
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
    message: String,
    preview: Option<egui::TextureHandle>,
    /// What the preview was rendered from.
    rendered: Option<Label>,
    focus_text: bool,
    delete_armed: bool,
    prompt: String,
    ai_job: Option<mpsc::Receiver<anyhow::Result<Label>>>,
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
        App {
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
            message: String::new(),
            preview: None,
            rendered: None,
            focus_text: true,
            delete_armed: false,
            prompt: String::new(),
            ai_job: None,
            ai_key: String::new(),
            resizing: false,
        }
    }

    fn show(&mut self, label: Label, name: String) {
        self.label = label;
        self.name = name;
        self.values.clear();
        self.selected = self.label.objects.iter().position(|o| matches!(o.kind, Kind::Text { .. })).unwrap_or(0);
        self.series = false;
        self.focus_text = true;
        self.delete_armed = false;
    }

    fn report<T>(&mut self, result: anyhow::Result<T>) -> Option<T> {
        result.map_err(|e| self.message = format!("{e:#}")).ok()
    }

    fn save(&mut self) {
        if self.name.trim().is_empty() {
            self.message = "Bitte rechts einen Namen für die Vorlage eingeben".into();
            return;
        }
        let result = self.library.save(&self.name, &self.label);
        if let Some(name) = self.report(result) {
            self.message = format!("„{name}“ gespeichert");
            self.templates = self.library.list();
            // Reload: pictures now point into the library.
            if let Ok(label) = self.library.load(&name) {
                self.label = label;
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

    fn print(&mut self) {
        let jobs = self.jobs();
        if jobs.is_empty() {
            self.message = "Nichts zu drucken".into();
            return;
        }
        for (i, job) in jobs.iter().enumerate() {
            if let Err(e) = (self.printer)(&mut self.renderer, job, self.copies) {
                self.message = format!("{e:#} ({i} von {} gedruckt)", jobs.len());
                return;
            }
        }
        self.message = format!("{} Etikett(en) an den Drucker geschickt", jobs.len() * self.copies as usize);
    }

    fn open_file(&mut self, path: &Path) {
        let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        if ext == "lbx" {
            let result = ops::import_lbx(&self.library, &self.renderer, path);
            if let Some((name, warnings)) = self.report(result) {
                self.templates = self.library.list();
                if let Ok(label) = self.library.load(&name) {
                    self.show(label, name.clone());
                }
                self.message = if warnings.is_empty() { format!("„{name}“ importiert") } else { format!("„{name}“: {}", warnings.join("; ")) };
            }
        } else {
            let result = ops::image_label(&self.library, path, &self.label.media);
            if let Some(label) = self.report(result) {
                self.show(label, String::new());
                self.message = "Bild übernommen – Enter bzw. Knopf druckt".into();
            }
        }
    }

    fn templates_panel(&mut self, ui: &mut egui::Ui) {
        ui.add(egui::TextEdit::singleline(&mut self.search).hint_text("Suchen"));
        ui.horizontal(|ui| {
            if ui.button("+ Neu").clicked() {
                self.show(new_label(&self.label.media), String::new());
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
            for name in self.templates.iter().filter(|n| n.to_lowercase().contains(&needle)) {
                if ui.selectable_label(*name == self.name, name).clicked() {
                    chosen = Some(name.clone());
                }
            }
        });
        if let Some(name) = chosen {
            let result = self.library.load(&name);
            if let Some(label) = self.report(result) {
                self.show(label, name);
                self.message.clear();
            }
        }
    }

    fn properties_panel(&mut self, ui: &mut egui::Ui) {
        ui.label("Medium");
        let current = media(&self.label.media).map(|m| m.title).unwrap_or("?");
        egui::ComboBox::from_id_salt("media").selected_text(current).show_ui(ui, |ui| {
            for m in MEDIA {
                if ui.selectable_label(self.label.media == m.id, m.title).clicked() && self.label.media != m.id {
                    let full = self.label.objects.len() == 1;
                    self.label.media = m.id.into();
                    self.label.length = None;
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
            if before != self.label.orientation && self.label.objects.len() == 1 {
                let o = &mut self.label.objects[0];
                std::mem::swap(&mut o.w, &mut o.h);
            }
        });

        ui.separator();
        ui.horizontal(|ui| {
            let (cw, ch) = self.renderer.canvas_pt(&self.label).unwrap_or((200.0, 70.0));
            let mut add = None;
            if ui.button("+ Text").clicked() {
                add = Some(match new_label(&self.label.media).objects.remove(0).kind {
                    k @ Kind::Text { .. } => Object { x: 4.0, y: 4.0, w: cw * 0.6, h: ch * 0.4, rotation: 0.0, kind: k },
                    _ => unreachable!("a text label holds text"),
                });
            }
            if ui.button("+ Rahmen").clicked() {
                add = Some(Object { x: 1.0, y: 1.0, w: cw - 2.0, h: ch - 2.0, rotation: 0.0, kind: Kind::Rect { stroke: 1.5, radius: 4.0 } });
            }
            if ui.button("+ Bild").clicked() {
                if let Some(file) = rfd::FileDialog::new().add_filter("Bild oder PDF", &["png", "jpg", "jpeg", "bmp", "gif", "pdf"]).pick_file() {
                    let result = self.library.add_image(&file);
                    if let Some(file) = self.report(result) {
                        add = Some(Object { x: 4.0, y: 4.0, w: ch - 8.0, h: ch - 8.0, rotation: 0.0, kind: Kind::Image { file } });
                    }
                }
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
                            self.templates = self.library.list();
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
        if ui.add_sized([ui.available_width(), 34.0], egui::Button::new("Drucken  (Enter)")).clicked() {
            self.print();
        }

        ui.separator();
        ui.collapsing("KI-Einstellungen", |ui| {
            ui.label("Basis-URL (OpenAI-kompatibel)");
            ui.add(egui::TextEdit::singleline(&mut self.settings.ai_base_url).hint_text("http://localhost:11434/v1"));
            ui.label("Modell");
            ui.text_edit_singleline(&mut self.settings.ai_model);
            ui.label("API-Schlüssel (leer = unverändert)");
            ui.add(egui::TextEdit::singleline(&mut self.ai_key).password(true));
            if ui.button("Sichern").clicked() {
                let mut result = self.settings.save();
                if result.is_ok() && !self.ai_key.is_empty() {
                    result = settings::set_api_key(&self.ai_key);
                    self.ai_key.clear();
                }
                if self.report(result).is_some() {
                    self.message = "KI-Einstellungen gesichert".into();
                }
            }
        });
    }

    fn prompt_row(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            let busy = self.ai_job.is_some();
            let field = ui.add_enabled(
                !busy,
                egui::TextEdit::singleline(&mut self.prompt).hint_text("Etikett per KI beschreiben…").desired_width(ui.available_width() - 110.0),
            );
            let entered = field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            let clicked = ui.add_enabled(!busy, egui::Button::new("Erzeugen")).clicked();
            if busy {
                ui.spinner();
            }
            if (entered || clicked) && !busy && !self.prompt.trim().is_empty() {
                let (tx, rx) = mpsc::channel();
                let (settings, prompt, media_id, ctx) = (self.settings.clone(), self.prompt.clone(), self.label.media.clone(), ui.ctx().clone());
                std::thread::spawn(move || {
                    let _ = tx.send(crate::ai::generate(&settings, &prompt, &media_id));
                    ctx.request_repaint();
                });
                self.ai_job = Some(rx);
                self.message = "KI arbeitet…".into();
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
                Err(e) => self.message = format!("{e:#}"),
            }
            self.rendered = Some(shown);
        }
        let Some(texture) = &self.preview else { return };
        let size = texture.size_vec2();
        let room = egui::vec2(ui.available_width() - 24.0, (ui.available_height() - 190.0).max(120.0));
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
            ui.label(if fields.is_empty() { "Text (Shift+Enter: neue Zeile)" } else { "Vorlagentext" });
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
            self.print();
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        if let Some(job) = &self.ai_job {
            match job.try_recv() {
                Ok(result) => {
                    self.ai_job = None;
                    if let Some(label) = self.report(result) {
                        self.show(label, String::new());
                        self.message = "Vorschlag der KI – prüfen, dann Enter".into();
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.ai_job = None;
                    self.message = "KI-Anfrage abgebrochen".into();
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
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
            self.prompt_row(ui);
            ui.separator();
            self.canvas(ui);
            self.editor(ui);
            ui.label(&self.message);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    static PRINTED: Mutex<Vec<(Label, u32)>> = Mutex::new(Vec::new());

    fn fake(_: &mut Renderer, label: &Label, copies: u32) -> anyhow::Result<String> {
        PRINTED.lock().unwrap().push((label.clone(), copies));
        Ok(String::new())
    }

    fn key(modifiers: Modifiers) -> egui::Event {
        egui::Event::Key { key: Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers }
    }

    fn frame(ctx: &egui::Context, app: &mut App, modifiers: Modifiers, events: Vec<egui::Event>) {
        let input = egui::RawInput { events, modifiers, ..Default::default() };
        let _ = ctx.run_ui(input, |ui| app.editor(ui));
    }

    fn text_of(label: &Label) -> &str {
        match &label.objects[0].kind {
            Kind::Text { text, .. } => text,
            _ => "",
        }
    }

    #[test]
    fn typing_replaces_template_text_and_enter_prints() {
        let mut app = App::with(Library::new(std::env::temp_dir().join("ol-gui")), fake);
        app.show(new_label("29x90"), "Gläser".into());
        let ctx = egui::Context::default();
        let none = Modifiers::NONE;
        frame(&ctx, &mut app, none, vec![]);
        frame(&ctx, &mut app, none, vec![egui::Event::Text("Apfelmus".into())]);
        assert_eq!(text_of(&app.label), "Apfelmus");
        frame(&ctx, &mut app, Modifiers::SHIFT, vec![key(Modifiers::SHIFT)]);
        assert_eq!(text_of(&app.label), "Apfelmus\n");
        assert!(PRINTED.lock().unwrap().is_empty(), "Shift+Enter must not print");
        let release = egui::Event::Key { key: Key::Enter, physical_key: None, pressed: false, repeat: false, modifiers: none };
        frame(&ctx, &mut app, none, vec![release, egui::Event::Text("2026".into())]);
        frame(&ctx, &mut app, none, vec![key(none)]);
        let printed = PRINTED.lock().unwrap();
        assert_eq!(printed.len(), 1);
        assert_eq!(text_of(&printed[0].0), "Apfelmus\n2026");
    }
}
