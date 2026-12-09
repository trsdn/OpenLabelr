//! Finished labels for a typed line: from existing templates and built-in layouts.

use crate::model::{default_font, media, Align, Kind, Label, Object, Orientation};
use crate::symbols;

pub struct Suggestion {
    pub source: String,
    pub label: Label,
}

/// A trailing " x6" or " ×6" (1 to 99) is a quantity, not label text.
pub fn quantity(input: &str) -> (&str, Option<u32>) {
    let input = input.trim_end();
    let Some((head, tail)) = input.rsplit_once(char::is_whitespace) else { return (input, None) };
    let count = tail
        .strip_prefix(['x', 'X', '×'])
        .filter(|d| d.chars().all(|c| c.is_ascii_digit()))
        .and_then(|d| d.parse().ok())
        .filter(|n| (1..=crate::print::MAX_COPIES).contains(n));
    match count {
        Some(n) => (head.trim_end(), Some(n)),
        None => (input, None),
    }
}

/// "Erdbeermarmelade, heute eingekocht" -> title and detail; "heute" becomes the date.
pub fn split(input: &str) -> (String, String) {
    let input = input.trim();
    let (title, detail) = input.split_once('\n').or_else(|| input.split_once(", ")).unwrap_or((input, ""));
    (title.trim().into(), dated(detail))
}

fn dated(text: &str) -> String {
    let words: Vec<_> = text.split(' ').map(|w| if w.eq_ignore_ascii_case("heute") { "{datum}" } else { w }).collect();
    words.join(" ").trim().into()
}

/// Layouts for fields a model has already sorted out; `symbol` goes first.
pub fn from_parts(title: &str, detail: &str, symbol: Option<u32>, media_id: &str) -> Vec<Suggestion> {
    let (title, detail) = (title.trim(), dated(detail));
    let codes = symbol.map(|c| vec![c]).unwrap_or_else(|| symbols::find(&format!("{title} {detail}")));
    let mut all = layouts(media_id, title, &detail, &codes).unwrap_or_default();
    all.retain(|s| s.source != "Groß");
    all.sort_by_key(|s| !s.source.starts_with("Mit Symbol"));
    all.truncate(2);
    all
}

fn text(x: f32, y: f32, w: f32, h: f32, content: &str, bold: bool, align: Align) -> Object {
    Object {
        x,
        y,
        w,
        h,
        rotation: 0.0,
        kind: Kind::Text { text: content.into(), font: default_font(), bold, italic: false, size: 24.0, auto_fit: true, align },
    }
}

fn layouts(media_id: &str, title: &str, detail: &str, codes: &[u32]) -> anyhow::Result<Vec<Suggestion>> {
    let m = media(media_id)?;
    let h = m.cross();
    // Endless tape gets a length that suits the amount of text.
    let longest = title.chars().count().max(detail.chars().count()) as f32;
    let w = m.long().unwrap_or((longest * h * 0.34).clamp(110.0, 600.0));
    let length = m.page_length.is_none().then_some(w);
    let make = |source: &str, objects: Vec<Object>| Suggestion {
        source: source.into(),
        label: Label { media: m.id.into(), orientation: Orientation::Landscape, length, objects },
    };
    let below = if detail.is_empty() { "{datum}" } else { detail };
    let pad = 4.0;

    let mut all = vec![make(
        "Groß",
        vec![text(pad, 2.0, w - 2.0 * pad, h - 4.0, &if detail.is_empty() { title.into() } else { format!("{title}\n{detail}") }, true, Align::Center)],
    )];
    all.push(make(
        "Mit Zeile",
        vec![
            text(pad, 2.0, w - 2.0 * pad, h * 0.62, title, true, Align::Center),
            text(pad, h * 0.68, w - 2.0 * pad, h * 0.27, below, false, Align::Center),
        ],
    ));
    for (n, &code) in codes.iter().take(2).enumerate() {
        let icon = (h - 8.0).min(w * 0.3);
        let left = icon + 3.0 * pad;
        let mut objects = vec![Object {
            x: pad,
            y: (h - icon) / 2.0,
            w: icon,
            h: icon,
            rotation: 0.0,
            kind: Kind::Symbol { font: symbols::FONT.into(), code },
        }];
        if detail.is_empty() {
            objects.push(text(left, 4.0, w - left - pad, h - 8.0, title, true, Align::Left));
        } else {
            objects.push(text(left, 3.0, w - left - pad, h * 0.6, title, true, Align::Left));
            objects.push(text(left, h * 0.66, w - left - pad, h * 0.28, detail, false, Align::Left));
        }
        // Sources identify tiles, so the second symbol layout needs its own name.
        all.push(make(&if n == 0 { "Mit Symbol".into() } else { format!("Mit Symbol {}", n + 1) }, objects));
    }
    all.push(make(
        "Rahmen",
        vec![
            Object { x: 1.0, y: 1.0, w: w - 2.0, h: h - 2.0, rotation: 0.0, kind: Kind::Rect { stroke: 2.0, radius: 6.0 } },
            text(10.0, 8.0, w - 20.0, h - 16.0, &if detail.is_empty() { title.into() } else { format!("{title}\n{detail}") }, true, Align::Center),
        ],
    ));
    Ok(all)
}

fn words(s: &str) -> Vec<String> {
    s.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| w.chars().count() >= 3).map(String::from).collect()
}

/// Replace the most prominent text of a template.
fn with_text(label: &Label, new: &str) -> Option<Label> {
    let mut label = label.clone();
    let target = label
        .objects
        .iter_mut()
        .filter(|o| matches!(o.kind, Kind::Text { .. }))
        .max_by(|a, b| (a.w * a.h).total_cmp(&(b.w * b.h)))?;
    if let Kind::Text { text, auto_fit, .. } = &mut target.kind {
        *text = new.into();
        *auto_fit = true;
    }
    Some(label)
}

/// Templates whose name or text shares a word with the input.
fn from_templates(input: &str, templates: &[(String, Label)]) -> Vec<Suggestion> {
    let typed = words(input);
    let mut out = Vec::new();
    for (name, label) in templates {
        // "gläser Apfelmus": template name first, the rest is the new text.
        let rest = input
            .trim()
            .char_indices()
            .nth(name.chars().count())
            .filter(|(at, c)| c.is_whitespace() && input.trim()[..*at].to_lowercase() == name.to_lowercase())
            .map(|(at, _)| input.trim()[at..].trim());
        if let Some(label) = rest.and_then(|r| with_text(label, r)) {
            out.insert(0, Suggestion { source: format!("Vorlage {name}"), label });
            continue;
        }
        let mut theirs = words(name);
        for o in &label.objects {
            if let Kind::Text { text, .. } = &o.kind {
                theirs.extend(words(text));
            }
        }
        if typed.iter().any(|t| theirs.iter().any(|w| w.starts_with(t.as_str()))) {
            out.push(Suggestion { source: format!("Vorlage {name}"), label: label.clone() });
        }
    }
    out.truncate(3);
    out
}

/// Everything that can be offered at once, without the AI.
pub fn suggest(input: &str, media_id: &str, templates: &[(String, Label)]) -> Vec<Suggestion> {
    let (title, detail) = split(input);
    if title.is_empty() {
        return Vec::new();
    }
    let mut out = from_templates(input, templates);
    out.extend(layouts(media_id, &title, &detail, &symbols::find(&format!("{title} {detail}"))).unwrap_or_default());
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::Renderer;

    #[test]
    fn splits_title_and_today() {
        assert_eq!(split("Apfelmus, heute eingekocht"), ("Apfelmus".into(), "{datum} eingekocht".into()));
        assert_eq!(split(" Kiste "), ("Kiste".into(), String::new()));
    }

    #[test]
    fn trailing_quantity_is_not_label_text() {
        assert_eq!(quantity("Apfelmus x6"), ("Apfelmus", Some(6)));
        assert_eq!(quantity("Apfelmus, heute ×12 "), ("Apfelmus, heute", Some(12)));
        assert_eq!(quantity("Kiste X99"), ("Kiste", Some(99)));
        for plain in ["Apfelmus x0", "Apfelmus x100", "Apfelmus x", "x6", "Apfelmus6 x6x", "Apfelmus x+6", "Axt x 6", "Max"] {
            assert_eq!(quantity(plain), (plain, None), "{plain}");
        }
    }

    #[test]
    fn every_layout_renders_on_every_medium() {
        let mut renderer = Renderer::new(std::env::temp_dir());
        for m in crate::model::MEDIA {
            let all = suggest("Erdbeermarmelade, heute", m.id, &[]);
            assert!(all.len() >= 4, "{}", m.id);
            for s in all {
                renderer.render(&s.label).unwrap();
            }
        }
        assert!(suggest("  ", "29x90", &[]).is_empty());
    }

    #[test]
    fn template_name_prefix_fills_the_template() {
        let templates = vec![("Gläser".to_string(), Label::text("29x90", "alt").unwrap())];
        let first = &suggest("gläser Apfelmus", "29x90", &templates)[0];
        assert_eq!(first.source, "Vorlage Gläser");
        assert!(matches!(&first.label.objects[0].kind, Kind::Text { text, .. } if text == "Apfelmus"));
        // A word that only appears in the template offers it unchanged.
        assert_eq!(suggest("alt", "29x90", &templates)[0].source, "Vorlage Gläser");
    }
}
