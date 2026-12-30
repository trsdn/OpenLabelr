//! Label model. All coordinates are points (1/72 inch) inside the printable area,
//! with the label seen the way it is read (landscape = tape runs left to right).

use chrono::Datelike;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const DPI: f32 = 300.0;
pub const PX_PER_PT: f32 = DPI / 72.0;

/// A roll the QL-700 can take, with Brother's page sizes in points.
pub struct Media {
    pub id: &'static str,
    pub title: &'static str,
    pub page_width: f32,
    /// Page length of die-cut labels, `None` for continuous tape.
    pub page_length: Option<f32>,
    pub margin_side: f32,
    pub margin_end: f32,
}

impl Media {
    /// Printable size across the tape.
    pub fn cross(&self) -> f32 {
        self.page_width - 2.0 * self.margin_side
    }
    /// Printable size along the tape (die-cut only).
    pub fn long(&self) -> Option<f32> {
        self.page_length.map(|l| l - 2.0 * self.margin_end)
    }
}

pub const MEDIA: &[Media] = &[
    Media { id: "29x90", title: "29 × 90 mm", page_width: 82.08, page_length: Some(254.64), margin_side: 4.32, margin_end: 8.4 },
    Media { id: "62x100", title: "62 × 100 mm", page_width: 175.68, page_length: Some(282.96), margin_side: 4.32, margin_end: 8.4 },
    Media { id: "62x29", title: "62 × 29 mm", page_width: 175.68, page_length: Some(81.84), margin_side: 4.32, margin_end: 8.4 },
    Media { id: "29", title: "29 mm Endlos", page_width: 82.08, page_length: None, margin_side: 4.32, margin_end: 8.4 },
    Media { id: "62", title: "62 mm Endlos", page_width: 175.68, page_length: None, margin_side: 4.32, margin_end: 8.4 },
];

/// Shortest piece of endless tape the QL-700 cuts (12.7 mm).
pub const MIN_TAPE_PT: f32 = 36.0;

impl Media {
    pub fn endless(&self) -> bool {
        self.page_length.is_none()
    }

    /// The orientation a label gets without a choice: a strip across endless tape, the long side along die-cut labels.
    pub fn default_orientation(&self) -> Orientation {
        if self.endless() { Orientation::Portrait } else { Orientation::Landscape }
    }

}

/// How a label sits on the roll: its orientation and, on endless tape, the fixed length
/// along the tape (`None` lets the program pick one that suits the text).
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Format {
    pub orientation: Orientation,
    pub length: Option<f32>,
    /// A flag on endless tape: thickness of the rod it is folded around, see `Label::flag`.
    pub flag: Option<f32>,
    /// Where a flag is folded.
    pub fold: Fold,
}

impl Format {
    /// Strip on endless tape (text across the roll), long side along the tape on die-cut labels; automatic length.
    pub fn standard(m: &Media) -> Format {
        Format { orientation: m.default_orientation(), length: None, flag: None, fold: Fold::default() }
    }

    /// Whether the halves of a flag follow each other along the tape (which then gets longer)
    /// instead of sharing its width.
    pub fn flag_along(&self) -> bool {
        self.flag.is_some() && (self.orientation == Orientation::Landscape) == (self.fold == Fold::Vertical)
    }

    /// Room across the tape for the label: all of it, or for a flag that shares the width half of
    /// what the wrap around the rod leaves.
    pub fn cross(&self, m: &Media) -> f32 {
        match self.flag {
            Some(rod) if m.endless() && !self.flag_along() => (m.cross() - rod * std::f32::consts::PI) / 2.0,
            _ => m.cross(),
        }
    }

    /// Canvas (width, height as read) for a length along the tape; die-cut labels ignore `long`.
    pub fn canvas(&self, m: &Media, long: f32) -> (f32, f32) {
        let long = m.long().unwrap_or(long.clamp(MIN_TAPE_PT, 2800.0));
        match self.orientation {
            Orientation::Landscape => (long, self.cross(m)),
            Orientation::Portrait => (self.cross(m), long),
        }
    }

    /// The thickest rod that leaves each half of a flag sharing the tape's width `MIN_HALF_PT`.
    pub fn max_rod(&self, m: &Media) -> f32 {
        if self.flag_along() || self.flag.is_none() { MAX_ROD_PT } else { ((m.cross() - 2.0 * MIN_HALF_PT) / std::f32::consts::PI).clamp(0.0, MAX_ROD_PT) }
    }

    pub fn of(label: &Label) -> Format {
        Format { orientation: label.orientation, length: label.length, flag: label.flag, fold: label.fold }
    }
}

pub fn media(id: &str) -> anyhow::Result<&'static Media> {
    MEDIA.iter().find(|m| m.id == id).ok_or_else(|| {
        let known: Vec<_> = MEDIA.iter().map(|m| m.id).collect();
        anyhow::anyhow!("unbekanntes Medium „{id}“ (bekannt: {})", known.join(", "))
    })
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug, Default)]
#[serde(rename_all = "lowercase")]
pub enum Orientation {
    #[default]
    Landscape,
    Portrait,
}

/// The fold of a flag, as the label is read: `Vertical` puts the halves side by side (the rod
/// stands upright, both read upright), `Horizontal` one above the other (the rod lies flat,
/// the second half is printed upside down).
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug, Default)]
#[serde(rename_all = "lowercase")]
pub enum Fold {
    #[default]
    Vertical,
    Horizontal,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug, Default)]
#[serde(rename_all = "lowercase")]
pub enum Align {
    Left,
    #[default]
    Center,
    Right,
}

/// How the stroke of a frame or line is drawn.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug, Default)]
#[serde(rename_all = "lowercase")]
pub enum LineStyle {
    #[default]
    Solid,
    Dashed,
    Dotted,
    Double,
}

/// Kind of a printed code.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug, Default)]
#[serde(rename_all = "lowercase")]
pub enum Symbology {
    #[default]
    Qr,
    Code128,
    Ean13,
}

/// Where text sits in its box.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug, Default)]
#[serde(rename_all = "lowercase")]
pub enum VAlign {
    Top,
    #[default]
    Middle,
    Bottom,
}

/// Outline of a frame.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug, Default)]
#[serde(rename_all = "lowercase")]
pub enum Shape {
    #[default]
    Rect,
    Ellipse,
}

/// How a picture becomes black and white.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug, Default)]
#[serde(rename_all = "lowercase")]
pub enum ImageMode {
    /// Line art gets a clean threshold, anything with mid greys is dithered.
    #[default]
    Auto,
    Line,
    Photo,
}

fn is_auto_mode(m: &ImageMode) -> bool {
    *m == ImageMode::Auto
}
fn is_rect(s: &Shape) -> bool {
    *s == Shape::Rect
}
fn is_middle(v: &VAlign) -> bool {
    *v == VAlign::Middle
}
fn is_one(v: &f32) -> bool {
    *v == 1.0
}
fn is_zero(v: &f32) -> bool {
    *v == 0.0
}
fn one_f() -> f32 {
    1.0
}
fn is_qr(s: &Symbology) -> bool {
    *s == Symbology::Qr
}
fn is_solid(s: &LineStyle) -> bool {
    *s == LineStyle::Solid
}
fn is_false(b: &bool) -> bool {
    !*b
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Kind {
    Text {
        text: String,
        #[serde(default = "default_font")]
        font: String,
        #[serde(default)]
        bold: bool,
        #[serde(default)]
        italic: bool,
        /// Font size in points. With `auto_fit` this is ignored.
        #[serde(default = "default_size")]
        size: f32,
        #[serde(default = "yes")]
        auto_fit: bool,
        #[serde(default)]
        align: Align,
        /// White text on a black box (corner radius 3 pt).
        #[serde(default, skip_serializing_if = "is_false")]
        invert: bool,
        #[serde(default, skip_serializing_if = "is_false")]
        underline: bool,
        /// Vertical position of the text block in the box.
        #[serde(default, skip_serializing_if = "is_middle")]
        valign: VAlign,
        /// Line height factor, 0.7–2.0.
        #[serde(default = "one_f", skip_serializing_if = "is_one")]
        line_spacing: f32,
        /// Extra space between letters in points, -1 to 10.
        #[serde(default, skip_serializing_if = "is_zero")]
        spacing: f32,
    },
    /// `file` is relative to the library's image folder, or an absolute path.
    Image {
        file: String,
        #[serde(default, skip_serializing_if = "is_auto_mode")]
        mode: ImageMode,
        /// Black and white swapped.
        #[serde(default, skip_serializing_if = "is_false")]
        invert: bool,
    },
    Rect {
        #[serde(default = "default_stroke")]
        stroke: f32,
        #[serde(default)]
        radius: f32,
        #[serde(default, skip_serializing_if = "is_solid")]
        style: LineStyle,
        /// Filled black instead of an outline.
        #[serde(default, skip_serializing_if = "is_false")]
        fill: bool,
        /// `ellipse` ignores `radius`; a circle is an ellipse with `w == h`.
        #[serde(default, skip_serializing_if = "is_rect")]
        shape: Shape,
    },
    /// A straight line along the longer side of the box, centred in it.
    Line {
        #[serde(default = "default_stroke")]
        stroke: f32,
        #[serde(default, skip_serializing_if = "is_solid")]
        style: LineStyle,
    },
    /// One glyph of a symbol font.
    Symbol { font: String, code: u32 },
    /// A QR code or barcode; `data` takes the same placeholders as text.
    Code {
        data: String,
        #[serde(default, skip_serializing_if = "is_qr")]
        symbology: Symbology,
    },
}

impl Kind {
    pub fn image(file: String) -> Kind {
        Kind::Image { file, mode: ImageMode::Auto, invert: false }
    }

    /// A plain outline frame.
    pub fn rect(stroke: f32, radius: f32) -> Kind {
        Kind::Rect { stroke, radius, style: LineStyle::Solid, fill: false, shape: Shape::Rect }
    }
}

pub fn default_font() -> String {
    "Helvetica".into()
}
fn default_size() -> f32 {
    24.0
}
fn default_stroke() -> f32 {
    1.5
}
fn yes() -> bool {
    true
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct Object {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    /// Clockwise degrees around the centre of the box.
    #[serde(default)]
    pub rotation: f32,
    #[serde(flatten)]
    pub kind: Kind,
}

/// How `{nr}` counts over the printed labels.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug)]
pub struct Numbering {
    #[serde(default = "one")]
    pub start: i64,
    #[serde(default = "one")]
    pub step: i64,
    /// Zero padding; 0 = none.
    #[serde(default)]
    pub digits: u8,
}

impl Default for Numbering {
    fn default() -> Self {
        Numbering { start: 1, step: 1, digits: 0 }
    }
}

/// Thickest rod a flag can go around (40 mm) and the one assumed without a choice (6 mm).
pub const MAX_ROD_PT: f32 = 113.4;
pub const DEFAULT_ROD_PT: f32 = 17.0;
/// Narrowest half of a flag that shares the tape's width (7 mm).
pub const MIN_HALF_PT: f32 = 20.0;

/// Height of an automatic strip across the roll: 15 mm for one line, 24 mm for two, 8 mm more for each further line (in points).
pub fn strip_height(lines: usize) -> f32 {
    let mm = if lines <= 1 { 15.0 } else { 24.0 + 8.0 * (lines - 2) as f32 };
    (mm * 72.0 / 25.4_f32).min(400.0)
}

fn one() -> i64 {
    1
}
fn is_default<T: Default + PartialEq>(v: &T) -> bool {
    *v == T::default()
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct Label {
    pub media: String,
    #[serde(default)]
    pub orientation: Orientation,
    /// Fixed printable length of continuous tape; `None` follows the content.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub length: Option<f32>,
    /// A flag on endless tape: the label is printed twice with blank tape between, folded around
    /// a rod and stuck back to back so both sides read the same. The value is the rod's thickness.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flag: Option<f32>,
    /// Where the flag is folded; `objects` always describe one half.
    #[serde(default, skip_serializing_if = "is_default")]
    pub fold: Fold,
    #[serde(default, skip_serializing_if = "is_default")]
    pub numbering: Numbering,
    pub objects: Vec<Object>,
}

impl Label {
    /// A label with one auto-sized text filling the printable area.
    pub fn text(media_id: &str, text: &str) -> anyhow::Result<Label> {
        Label::text_in(media_id, Format::standard(media(media_id)?), text)
    }

    /// Like `text`, in a given format; automatic length on endless tape is a strip of 15 mm (one line).
    pub fn text_in(media_id: &str, format: Format, text: &str) -> anyhow::Result<Label> {
        let m = media(media_id)?;
        let lines = text.lines().count().max(1);
        let long = format.length.unwrap_or(if format.orientation == Orientation::Portrait { strip_height(lines) } else { 200.0 });
        let (w, h) = format.canvas(m, long);
        Ok(Label {
            media: m.id.into(),
            orientation: format.orientation,
            length: m.endless().then_some(if format.orientation == Orientation::Portrait { h } else { w }).filter(|_| format.length.is_some() || format.orientation == Orientation::Portrait),
            flag: format.flag.filter(|_| m.endless()),
            fold: format.fold,
            numbering: Numbering::default(),
            objects: vec![Object {
                x: 0.0,
                y: 0.0,
                w,
                h,
                rotation: 0.0,
                kind: Kind::Text {
                    text: text.into(),
                    font: default_font(),
                    bold: true,
                    italic: false,
                    size: default_size(),
                    auto_fit: true,
                    align: Align::Center,
                    invert: false,
                    underline: false,
                    valign: VAlign::Middle,
                    line_spacing: 1.0,
                    spacing: 0.0,
                },
            }],
        })
    }

    pub fn validate(&self) -> anyhow::Result<()> {
        media(&self.media)?;
        anyhow::ensure!(!self.objects.is_empty(), "Etikett ohne Objekte");
        for o in &self.objects {
            let finite = [o.x, o.y, o.w, o.h, o.rotation].iter().all(|v| v.is_finite());
            anyhow::ensure!(finite && o.w > 0.0 && o.h > 0.0 && o.w < 3000.0 && o.h < 3000.0, "ungültige Objektgröße");
            match o.kind {
                Kind::Rect { stroke, radius, .. } => {
                    anyhow::ensure!((0.5..=8.0).contains(&stroke), "Linienstärke außerhalb 0,5–8 pt");
                    anyhow::ensure!((0.0..=500.0).contains(&radius), "Eckenradius außerhalb 0–500 pt");
                }
                Kind::Line { stroke, .. } => anyhow::ensure!((0.5..=8.0).contains(&stroke), "Linienstärke außerhalb 0,5–8 pt"),
                Kind::Text { line_spacing, spacing, .. } => {
                    anyhow::ensure!((0.7..=2.0).contains(&line_spacing), "Zeilenabstand außerhalb 0,7–2,0");
                    anyhow::ensure!((-1.0..=10.0).contains(&spacing), "Zeichenabstand außerhalb -1 bis 10 pt");
                }
                Kind::Code { ref data, symbology } if placeholders(data).is_empty() => {
                    if let Some(problem) = crate::code::problem(data, symbology, o.w, o.h) {
                        anyhow::bail!("{problem}");
                    }
                }
                _ => {}
            }
        }
        let n = &self.numbering;
        anyhow::ensure!(n.start.abs() <= 1_000_000_000 && n.step != 0 && n.step.abs() <= 1_000_000, "Nummerierung: Start höchstens ±1 Mrd., Schritt 1 bis 1 Mio. (nicht 0)");
        anyhow::ensure!(n.digits <= 12, "Nummerierung: höchstens 12 Stellen");
        if let Some(l) = self.length {
            anyhow::ensure!(l.is_finite() && (20.0..=2800.0).contains(&l), "Länge außerhalb 20–2800 pt");
        }
        if let Some(rod) = self.flag {
            anyhow::ensure!(media(&self.media)?.endless(), "Eine Fahne gibt es nur auf Endlosrollen (29, 62)");
            anyhow::ensure!(rod.is_finite() && (0.0..=MAX_ROD_PT).contains(&rod), "Stabdicke außerhalb 0–40 mm");
            let format = Format::of(self);
            anyhow::ensure!(format.cross(media(&self.media)?) >= MIN_HALF_PT - 0.01, "Stab zu dick für diese Rolle: neben ihm bleiben je Hälfte weniger als 7 mm (höchstens {:.1} mm)", format.max_rod(media(&self.media)?) * 25.4 / 72.0);
        }
        Ok(())
    }

    /// Blank tape between the two halves of a flag: once around the rod.
    pub fn flag_gap(&self) -> Option<f32> {
        self.flag.map(|rod| rod * std::f32::consts::PI)
    }

    /// Tape printed for a canvas of length `long`: a flag folded across the tape is two halves
    /// and the wrap between them, one that shares the width needs no more.
    pub fn printed_long(&self, long: f32) -> f32 {
        self.flag_gap().filter(|_| Format::of(self).flag_along()).map_or(long, |gap| 2.0 * long + gap)
    }

    /// Names of the `{placeholders}` the user can fill in (`{datum}`, `{nr}` and the like are automatic).
    pub fn fields(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for text in self.texts() {
            for name in placeholders(text) {
                if !is_auto(&name) && !out.contains(&name) {
                    out.push(name);
                }
            }
        }
        out
    }

    /// Every text that takes placeholders: text objects and code content.
    fn texts(&self) -> impl Iterator<Item = &String> {
        self.objects.iter().filter_map(|o| match &o.kind {
            Kind::Text { text, .. } => Some(text),
            Kind::Code { data, .. } => Some(data),
            _ => None,
        })
    }

    /// True when a text contains `{nr}`.
    pub fn uses_nr(&self) -> bool {
        self.texts().any(|t| placeholders(t).iter().any(|n| n == "nr"))
    }

    fn map_texts(&self, f: impl Fn(&str) -> String) -> Label {
        let mut label = self.clone();
        for o in &mut label.objects {
            if let Kind::Text { text, .. } | Kind::Code { data: text, .. } = &mut o.kind {
                *text = f(text);
            }
        }
        label
    }

    /// Copy with placeholders replaced, `{nr}` by the first number. Unfilled fields stay visible as `{name}`.
    pub fn filled(&self, values: &BTreeMap<String, String>, today: &str) -> Label {
        let first = self.numbering.format(0);
        self.map_texts(|t| fill(t, values, Some(today), Some(&first)))
    }

    /// Like `filled`, but `{nr}` stays for `numbered`, so each printed copy gets its own number.
    pub fn filled_open(&self, values: &BTreeMap<String, String>, today: &str) -> Label {
        self.map_texts(|t| fill(t, values, Some(today), None))
    }

    /// Copy with `{nr}` replaced by the number of printed copy `index` (0 = first); the rest stays.
    pub fn numbered(&self, index: u32) -> Label {
        let nr = self.numbering.format(index);
        self.map_texts(|t| fill(t, &BTreeMap::new(), None, Some(&nr)))
    }
}

impl Numbering {
    /// The number of printed copy `index`, zero padded.
    pub fn format(&self, index: u32) -> String {
        let n = self.start.saturating_add(self.step.saturating_mul(index as i64));
        format!("{n:0width$}", width = self.digits as usize)
    }
}

/// `{datum}` is 0 days, `{datum+30}` 30, `{datum-7}` -7.
fn day_offset(name: &str) -> Option<i64> {
    let rest = name.strip_prefix("datum")?;
    if rest.is_empty() {
        return Some(0);
    }
    let mut chars = rest.chars();
    let (sign, digits) = (chars.next()?, chars.as_str());
    let n: i64 = digits.parse().ok().filter(|_| digits.len() <= 4 && digits.chars().all(|c| c.is_ascii_digit()))?;
    match sign {
        '+' => Some(n),
        '-' => Some(-n),
        _ => None,
    }
}

/// Placeholders the program fills itself.
fn is_auto(name: &str) -> bool {
    day_offset(name).is_some() || matches!(name, "zeit" | "jahr" | "monat" | "kw" | "nr")
}

fn placeholders(text: &str) -> Vec<String> {
    text.split('{')
        .skip(1)
        .filter_map(|rest| rest.split_once('}').map(|(name, _)| name.to_string()))
        .filter(|n| !n.is_empty() && (n.chars().all(|c| c.is_alphanumeric() || c == '_') || is_auto(n)))
        .collect()
}

/// The value of an automatic placeholder; `None` when it cannot be told (no date given, or not automatic).
fn auto_value(name: &str, today: Option<&str>, nr: Option<&str>) -> Option<String> {
    if name == "nr" {
        return nr.map(str::to_string);
    }
    if name == "zeit" {
        return today.map(|_| chrono::Local::now().format("%H:%M").to_string());
    }
    let date = chrono::NaiveDate::parse_from_str(today?, "%d.%m.%Y").ok()?;
    match name {
        "jahr" => Some(date.format("%Y").to_string()),
        "monat" => Some(date.format("%m").to_string()),
        "kw" => Some(date.iso_week().week().to_string()),
        _ => Some(date.checked_add_signed(chrono::Duration::try_days(day_offset(name)?)?)?.format("%d.%m.%Y").to_string()),
    }
}

fn fill(text: &str, values: &BTreeMap<String, String>, today: Option<&str>, nr: Option<&str>) -> String {
    let mut out = String::new();
    let mut rest = text;
    // Single pass, so braces inside a value are never expanded again.
    while let Some(start) = rest.find('{') {
        out.push_str(&rest[..start]);
        let tail = &rest[start + 1..];
        let found = tail.split_once('}').and_then(|(name, after)| {
            let value = if name == "datum" {
                today.map(str::to_string)
            } else if is_auto(name) {
                auto_value(name, today, nr)
            } else {
                values.get(name).cloned()
            };
            value.map(|v| (v, after))
        });
        match found {
            Some((value, after)) => {
                out.push_str(&value);
                rest = after;
            }
            None => {
                out.push('{');
                rest = tail;
            }
        }
    }
    out.push_str(rest);
    out
}

pub fn today() -> String {
    chrono::Local::now().format("%d.%m.%Y").to_string()
}

#[cfg(test)]
mod tests {
    #[test]
    fn odd_date_placeholders_are_left_alone() {
        for name in ["datumä", "datum€5", "datum+", "datum+x", "datum+99999"] {
            assert_eq!(super::day_offset(name), None, "{name}");
        }
        assert_eq!(super::day_offset("datum-7"), Some(-7));
    }

    use super::*;

    #[test]
    fn fields_exclude_date_and_duplicates() {
        let l = Label::text("29x90", "{inhalt} {datum} {inhalt} {wer}").unwrap();
        assert_eq!(l.fields(), ["inhalt", "wer"]);
    }

    #[test]
    fn filling_is_single_pass_and_keeps_unknown() {
        let values = BTreeMap::from([("a".to_string(), "{datum}".to_string())]);
        assert_eq!(fill("{a} {datum} {b} {", &values, Some("1.1."), None), "{datum} 1.1. {b} {");
    }

    #[test]
    fn json_roundtrip() {
        let l = Label::text("62", "x").unwrap();
        let back: Label = serde_json::from_str(&serde_json::to_string(&l).unwrap()).unwrap();
        assert_eq!(l, back);
    }

    #[test]
    fn old_json_loads_and_stays_compact() {
        let old = r#"{"media":"62","objects":[{"type":"rect","x":0,"y":0,"w":50,"h":20,"stroke":2,"radius":3},
            {"type":"text","x":0,"y":0,"w":50,"h":20,"text":"a"}]}"#;
        let l: Label = serde_json::from_str(old).unwrap();
        assert_eq!(l.objects[0].kind, Kind::rect(2.0, 3.0));
        let out = serde_json::to_string(&l).unwrap();
        for new in ["style", "fill", "invert", "underline"] {
            assert!(!out.contains(new), "{new}: {out}");
        }
    }

    #[test]
    fn new_options_roundtrip_and_validate() {
        let json = r#"{"media":"62","objects":[{"type":"rect","x":0,"y":0,"w":50,"h":20,"style":"double","fill":true},
            {"type":"line","x":0,"y":0,"w":50,"h":4,"stroke":3,"style":"dotted"},
            {"type":"text","x":0,"y":0,"w":50,"h":20,"text":"a","invert":true,"underline":true}]}"#;
        let l: Label = serde_json::from_str(json).unwrap();
        l.validate().unwrap();
        assert_eq!(l, serde_json::from_str(&serde_json::to_string(&l).unwrap()).unwrap());
        for bad in [r#"{"type":"line","stroke":0.1}"#, r#"{"type":"line","stroke":9}"#, r#"{"type":"rect","stroke":20}"#, r#"{"type":"rect","radius":-1}"#] {
            let j = format!(r#"{{"media":"62","objects":[{{"x":0,"y":0,"w":9,"h":9,{}}}]}}"#, &bad[1..bad.len() - 1]);
            assert!(serde_json::from_str::<Label>(&j).unwrap().validate().is_err(), "{bad}");
        }
    }

    #[test]
    fn codes_roundtrip_stay_compact_and_validate_in_german() {
        let json = r#"{"media":"29x90","objects":[{"type":"code","x":0,"y":0,"w":60,"h":60,"data":"https://example.org"},
            {"type":"code","x":0,"y":0,"w":200,"h":40,"data":"4006381333931","symbology":"ean13"}]}"#;
        let l: Label = serde_json::from_str(json).unwrap();
        l.validate().unwrap();
        assert!(matches!(&l.objects[0].kind, Kind::Code { symbology: Symbology::Qr, .. }));
        let out = serde_json::to_string(&l).unwrap();
        assert_eq!(out.matches("symbology").count(), 1, "{out}");
        assert_eq!(l, serde_json::from_str(&out).unwrap());
        let bad = |kind: &str| {
            let j = format!(r#"{{"media":"29x90","objects":[{{"type":"code","x":0,"y":0,{kind}}}]}}"#);
            serde_json::from_str::<Label>(&j).unwrap().validate().unwrap_err().to_string()
        };
        assert!(bad(r#""w":200,"h":40,"data":"12345","symbology":"ean13""#).contains("EAN-13"));
        assert!(bad(r#""w":200,"h":40,"data":"4006381333932","symbology":"ean13""#).contains("Prüfziffer"));
        assert!(bad(r#""w":200,"h":40,"data":"Größe","symbology":"code128""#).contains("ASCII"));
        assert!(bad(&format!(r#""w":60,"h":60,"data":"{}""#, "x".repeat(501))).contains("zu lang"));
        assert!(bad(r#""w":5,"h":5,"data":"https://example.org""#).contains("Code passt nicht in den Kasten"));
        // Placeholders are only known once filled.
        let open = r#"{"media":"29x90","objects":[{"type":"code","x":0,"y":0,"w":200,"h":40,"data":"{nummer}","symbology":"ean13"}]}"#;
        let l: Label = serde_json::from_str(open).unwrap();
        l.validate().unwrap();
        assert_eq!(l.fields(), ["nummer"]);
        let values = BTreeMap::from([("nummer".to_string(), "4006381333931".to_string())]);
        assert!(matches!(&l.filled(&values, "1.1.2026").objects[0].kind, Kind::Code { data, .. } if data == "4006381333931"));
    }

    #[test]
    fn automatic_fields_count_days_and_roll_over() {
        let none = BTreeMap::new();
        let f = |text: &str, today: &str| fill(text, &none, Some(today), None);
        assert_eq!(f("{datum+1}", "31.12.2025"), "01.01.2026");
        assert_eq!(f("{datum+30}|{datum-7}", "15.03.2026"), "14.04.2026|08.03.2026");
        assert_eq!(f("{datum+2}", "28.02.2024"), "01.03.2024", "leap year");
        assert_eq!(f("{datum-1}", "01.03.2025"), "28.02.2025");
        assert_eq!(f("{datum+365}", "10.12.2026"), "10.12.2027");
        assert_eq!(f("{jahr} {monat} {kw}", "05.03.2026"), "2026 03 10");
        assert_eq!(f("{kw}", "29.12.2025"), "1", "ISO week of the next year");
        assert_eq!(f("{kw}", "01.01.2021"), "53");
        let time = f("um {zeit}", "05.03.2026");
        let (head, clock) = time.split_at(3);
        assert_eq!(head, "um ");
        assert!(clock.len() == 5 && clock.as_bytes()[2] == b':' && clock.chars().filter(|c| c.is_ascii_digit()).count() == 4, "{clock}");
        // Odd forms stay as typed; without a date nothing is guessed.
        assert_eq!(f("{datum+}{datum*3}{datum+99999}{Datum}", "05.03.2026"), "{datum+}{datum*3}{datum+99999}{Datum}");
        assert_eq!(fill("{datum+1} {jahr}", &none, None, None), "{datum+1} {jahr}");
        let l = Label::text("29x90", "{inhalt} {datum+30} {zeit} {nr} {jahr} {monat} {kw} {datum-7} {wer}").unwrap();
        assert_eq!(l.fields(), ["inhalt", "wer"]);
        assert!(l.uses_nr() && !Label::text("29x90", "{datum}").unwrap().uses_nr());
    }

    #[test]
    fn numbers_count_per_copy_and_old_labels_are_unaffected() {
        let n = Numbering { start: 7, step: 3, digits: 4 };
        assert_eq!((n.format(0), n.format(2)), ("0007".to_string(), "0013".to_string()));
        assert_eq!(Numbering { start: 1, step: 1, digits: 0 }.format(11), "12");
        assert_eq!(Numbering { start: 5, step: -2, digits: 0 }.format(3), "-1");
        let mut l = Label::text("29x90", "Nr {nr}/{datum}").unwrap();
        l.numbering = n;
        let values = BTreeMap::new();
        assert!(matches!(&l.filled(&values, "1.2.2026").objects[0].kind, Kind::Text { text, .. } if text == "Nr 0007/1.2.2026"));
        let open = l.filled_open(&values, "1.2.2026");
        assert!(matches!(&open.objects[0].kind, Kind::Text { text, .. } if text == "Nr {nr}/1.2.2026"));
        assert!(matches!(&open.numbered(2).objects[0].kind, Kind::Text { text, .. } if text == "Nr 0013/1.2.2026"));
        // A date in a value is not expanded in the second pass.
        let tricky = BTreeMap::from([("a".to_string(), "{datum+1}".to_string())]);
        let l2 = Label::text("29x90", "{a} {nr}").unwrap().filled_open(&tricky, "01.01.2026");
        assert!(matches!(&l2.numbered(0).objects[0].kind, Kind::Text { text, .. } if text == "{datum+1} 1"));
        // Old JSON has no numbering, saves without it, and validates the new one.
        let old = r#"{"media":"62","objects":[{"type":"text","x":0,"y":0,"w":50,"h":20,"text":"a {datum}"}]}"#;
        let l: Label = serde_json::from_str(old).unwrap();
        assert_eq!(l.numbering, Numbering::default());
        assert!(!serde_json::to_string(&l).unwrap().contains("numbering"));
        let with: Label = serde_json::from_str(&old.replace(r#""objects""#, r#""numbering":{"start":100,"digits":3},"objects""#)).unwrap();
        assert_eq!(with.numbering, Numbering { start: 100, step: 1, digits: 3 });
        assert!(serde_json::to_string(&with).unwrap().contains(r#""numbering":{"start":100,"step":1,"digits":3}"#));
        for bad in [r#"{"step":0}"#, r#"{"digits":13}"#, r#"{"start":2000000000}"#] {
            let j = old.replace(r#""objects""#, &format!(r#""numbering":{bad},"objects""#));
            assert!(serde_json::from_str::<Label>(&j).unwrap().validate().is_err(), "{bad}");
        }
    }

    #[test]
    fn text_layout_options_stay_compact_and_are_range_checked() {
        let old = r#"{"media":"62","objects":[{"type":"text","x":0,"y":0,"w":50,"h":20,"text":"a"}]}"#;
        let l: Label = serde_json::from_str(old).unwrap();
        let out = serde_json::to_string(&l).unwrap();
        for new in ["valign", "line_spacing", "spacing"] {
            assert!(!out.contains(new), "{new}: {out}");
        }
        let json = old.replace(r#""text":"a""#, r#""text":"a","valign":"bottom","line_spacing":1.5,"spacing":2.5"#);
        let l: Label = serde_json::from_str(&json).unwrap();
        l.validate().unwrap();
        assert!(matches!(&l.objects[0].kind, Kind::Text { valign: VAlign::Bottom, line_spacing, spacing, .. } if *line_spacing == 1.5 && *spacing == 2.5));
        assert_eq!(l, serde_json::from_str(&serde_json::to_string(&l).unwrap()).unwrap());
        for bad in [r#""line_spacing":0.5"#, r#""line_spacing":2.5"#, r#""spacing":-2"#, r#""spacing":11"#] {
            let j = old.replace(r#""text":"a""#, &format!(r#""text":"a",{bad}"#));
            assert!(serde_json::from_str::<Label>(&j).unwrap().validate().is_err(), "{bad}");
        }
    }

    #[test]
    fn shape_is_optional_and_compact() {
        let old = r#"{"media":"62","objects":[{"type":"rect","x":0,"y":0,"w":50,"h":20,"stroke":2}]}"#;
        let l: Label = serde_json::from_str(old).unwrap();
        assert!(!serde_json::to_string(&l).unwrap().contains("shape"));
        let round = old.replace(r#""stroke":2"#, r#""stroke":2,"shape":"ellipse","style":"dashed""#);
        let l: Label = serde_json::from_str(&round).unwrap();
        l.validate().unwrap();
        assert!(matches!(l.objects[0].kind, Kind::Rect { shape: Shape::Ellipse, style: LineStyle::Dashed, .. }));
        assert_eq!(l, serde_json::from_str(&serde_json::to_string(&l).unwrap()).unwrap());
        assert!(serde_json::from_str::<Label>(&old.replace(r#""stroke":2"#, r#""shape":"star""#)).is_err());
    }

    #[test]
    fn image_options_are_optional_and_compact() {
        let old = r#"{"media":"62","objects":[{"type":"image","x":0,"y":0,"w":50,"h":20,"file":"a.png"}]}"#;
        let l: Label = serde_json::from_str(old).unwrap();
        assert_eq!(l.objects[0].kind, Kind::image("a.png".into()));
        let out = serde_json::to_string(&l).unwrap();
        assert!(!out.contains("mode") && !out.contains("invert"), "{out}");
        let json = old.replace(r#""file":"a.png""#, r#""file":"a.png","mode":"photo","invert":true"#);
        let l: Label = serde_json::from_str(&json).unwrap();
        assert!(matches!(&l.objects[0].kind, Kind::Image { mode: ImageMode::Photo, invert: true, .. }));
        assert_eq!(l, serde_json::from_str(&serde_json::to_string(&l).unwrap()).unwrap());
    }

    #[test]
    fn die_cut_printable_size_matches_brother() {
        let m = media("29x90").unwrap();
        assert!((m.cross() - 73.44).abs() < 0.01 && (m.long().unwrap() - 237.84).abs() < 0.01);
    }
}
