//! Label model. All coordinates are points (1/72 inch) inside the printable area,
//! with the label seen the way it is read (landscape = tape runs left to right).

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const DPI: f32 = 300.0;
pub const PX_PER_PT: f32 = DPI / 72.0;

/// A roll the QL-700 can take, with sizes from the Brother PPD.
pub struct Media {
    pub id: &'static str,
    pub title: &'static str,
    pub ppd_name: &'static str,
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
    Media { id: "29x90", title: "29 × 90 mm", ppd_name: "DC03", page_width: 82.08, page_length: Some(254.64), margin_side: 4.32, margin_end: 8.4 },
    Media { id: "62x100", title: "62 × 100 mm", ppd_name: "DC07", page_width: 175.68, page_length: Some(282.96), margin_side: 4.32, margin_end: 8.4 },
    Media { id: "62x29", title: "62 × 29 mm", ppd_name: "DC06", page_width: 175.68, page_length: Some(81.84), margin_side: 4.32, margin_end: 8.4 },
    Media { id: "29", title: "29 mm Endlos", ppd_name: "29mm", page_width: 82.08, page_length: None, margin_side: 4.32, margin_end: 8.4 },
    Media { id: "62", title: "62 mm Endlos", ppd_name: "62mm", page_width: 175.68, page_length: None, margin_side: 4.32, margin_end: 8.4 },
];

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

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug, Default)]
#[serde(rename_all = "lowercase")]
pub enum Align {
    Left,
    #[default]
    Center,
    Right,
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
    },
    /// `file` is relative to the library's image folder, or an absolute path.
    Image { file: String },
    Rect {
        #[serde(default = "default_stroke")]
        stroke: f32,
        #[serde(default)]
        radius: f32,
    },
    /// One glyph of a symbol font.
    Symbol { font: String, code: u32 },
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

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct Label {
    pub media: String,
    #[serde(default)]
    pub orientation: Orientation,
    /// Fixed printable length of continuous tape; `None` follows the content.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub length: Option<f32>,
    pub objects: Vec<Object>,
}

impl Label {
    /// A label with one auto-sized text filling the printable area.
    pub fn text(media_id: &str, text: &str) -> anyhow::Result<Label> {
        let m = media(media_id)?;
        let w = m.long().unwrap_or(200.0);
        Ok(Label {
            media: m.id.into(),
            orientation: Orientation::Landscape,
            length: None,
            objects: vec![Object {
                x: 0.0,
                y: 0.0,
                w,
                h: m.cross(),
                rotation: 0.0,
                kind: Kind::Text {
                    text: text.into(),
                    font: default_font(),
                    bold: true,
                    italic: false,
                    size: default_size(),
                    auto_fit: true,
                    align: Align::Center,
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
        }
        if let Some(l) = self.length {
            anyhow::ensure!(l.is_finite() && (20.0..=2800.0).contains(&l), "Länge außerhalb 20–2800 pt");
        }
        Ok(())
    }

    /// Names of the `{placeholders}` the user can fill in (`{datum}` is automatic).
    pub fn fields(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for o in &self.objects {
            if let Kind::Text { text, .. } = &o.kind {
                for name in placeholders(text) {
                    if name != "datum" && !out.contains(&name) {
                        out.push(name);
                    }
                }
            }
        }
        out
    }

    /// Copy with placeholders replaced. Unfilled fields stay visible as `{name}`.
    pub fn filled(&self, values: &BTreeMap<String, String>, today: &str) -> Label {
        let mut label = self.clone();
        for o in &mut label.objects {
            if let Kind::Text { text, .. } = &mut o.kind {
                *text = fill(text, values, today);
            }
        }
        label
    }
}

fn placeholders(text: &str) -> Vec<String> {
    text.split('{')
        .skip(1)
        .filter_map(|rest| rest.split_once('}').map(|(name, _)| name.to_string()))
        .filter(|n| !n.is_empty() && n.chars().all(|c| c.is_alphanumeric() || c == '_'))
        .collect()
}

fn fill(text: &str, values: &BTreeMap<String, String>, today: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    // Single pass, so braces inside a value are never expanded again.
    while let Some(start) = rest.find('{') {
        out.push_str(&rest[..start]);
        let tail = &rest[start + 1..];
        match tail.split_once('}') {
            Some((name, after)) if name == "datum" => {
                out.push_str(today);
                rest = after;
            }
            Some((name, after)) if values.contains_key(name) => {
                out.push_str(&values[name]);
                rest = after;
            }
            _ => {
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
    use super::*;

    #[test]
    fn fields_exclude_date_and_duplicates() {
        let l = Label::text("29x90", "{inhalt} {datum} {inhalt} {wer}").unwrap();
        assert_eq!(l.fields(), ["inhalt", "wer"]);
    }

    #[test]
    fn filling_is_single_pass_and_keeps_unknown() {
        let values = BTreeMap::from([("a".to_string(), "{datum}".to_string())]);
        assert_eq!(fill("{a} {datum} {b} {", &values, "1.1."), "{datum} 1.1. {b} {");
    }

    #[test]
    fn json_roundtrip() {
        let l = Label::text("62", "x").unwrap();
        let back: Label = serde_json::from_str(&serde_json::to_string(&l).unwrap()).unwrap();
        assert_eq!(l, back);
    }

    #[test]
    fn die_cut_printable_size_matches_brother() {
        let m = media("29x90").unwrap();
        assert!((m.cross() - 73.44).abs() < 0.01 && (m.long().unwrap() - 237.84).abs() < 0.01);
    }
}
