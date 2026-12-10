//! Finished labels for a typed line: from existing templates and built-in layouts.

use crate::model::{default_font, media, Align, Kind, Label, LineStyle, Object, Orientation};
use crate::symbols;

pub struct Suggestion {
    pub source: String,
    pub label: Label,
}

/// A copy count: digits or a number word, 1 to the print limit.
fn copies(word: &str) -> Option<u32> {
    let n = word.parse().ok().or_else(|| crate::numbers::cardinal(word));
    n.filter(|n| (1..=crate::print::MAX_COPIES).contains(n))
}

/// A trailing quantity is not label text: " x6", " ×6", " mal sechs", " mal 6", " x sechs",
/// " sechs mal", " 6 mal", " sechsmal" (1 to 99).
pub fn quantity(input: &str) -> (&str, Option<u32>) {
    let input = input.trim_end();
    let Some((head, tail)) = input.rsplit_once(char::is_whitespace) else { return (input, None) };
    let head = head.trim_end();
    let prefixed = tail
        .strip_prefix(['x', 'X', '×'])
        .filter(|d| d.chars().all(|c| c.is_ascii_digit()))
        .and_then(|d| d.parse().ok())
        .filter(|n| (1..=crate::print::MAX_COPIES).contains(n));
    if let Some(n) = prefixed {
        return (head, Some(n));
    }
    let attached = tail.len().checked_sub(3).filter(|at| tail.is_char_boundary(*at) && tail[*at..].eq_ignore_ascii_case("mal")).and_then(|at| copies(&tail[..at]));
    if let Some(n) = attached {
        return (head, Some(n));
    }
    let Some((rest, before)) = head.rsplit_once(char::is_whitespace).map(|(r, b)| (r.trim_end(), b)) else { return (input, None) };
    let found = if before.eq_ignore_ascii_case("mal") || (matches!(before, "x" | "X" | "×") && !tail.chars().all(|c| c.is_ascii_digit())) {
        copies(tail)
    } else if tail.eq_ignore_ascii_case("mal") {
        copies(before)
    } else {
        None
    };
    match found {
        Some(n) => (rest, Some(n)),
        None => (input, None),
    }
}

/// "Erdbeermarmelade, heute eingekocht" -> title and detail; "heute" becomes the date.
pub fn split(input: &str) -> (String, String) {
    let input = input.trim();
    let (title, detail) = input.split_once('\n').or_else(|| input.split_once(", ")).unwrap_or((input, ""));
    (crate::numbers::digits(title.trim()), dated(&crate::numbers::digits(detail)))
}

fn dated(text: &str) -> String {
    let words: Vec<_> = text.split(' ').map(|w| if w.eq_ignore_ascii_case("heute") { "{datum}" } else { w }).collect();
    words.join(" ").trim().into()
}

/// Layouts for fields a model has already sorted out; `symbol` goes first.
pub fn from_parts(title: &str, detail: &str, symbol: Option<u32>, media_id: &str) -> Vec<Suggestion> {
    let (title, detail) = (crate::numbers::digits(title.trim()), dated(&crate::numbers::digits(detail)));
    let codes = symbol.map(|c| vec![c]).unwrap_or_else(|| symbols::find(&format!("{title} {detail}")));
    let mut all = layouts(media_id, &title, &detail, &codes).unwrap_or_default();
    all.retain(|s| s.source != "Groß" && s.source != "Mit Symbol 2");
    all.sort_by_key(|s| s.source != "Mit Symbol");
    all.truncate(2);
    all
}

/// One built-in layout by name, filled with the given parts.
pub fn layout(media_id: &str, name: &str, title: &str, detail: &str, symbol: Option<u32>) -> Option<Label> {
    let codes: Vec<u32> = symbol.into_iter().collect();
    layouts(media_id, title, &dated(detail), &codes).ok()?.into_iter().find(|s| s.source == name).map(|s| s.label)
}

fn text(x: f32, y: f32, w: f32, h: f32, content: &str, bold: bool, align: Align) -> Object {
    styled(x, y, w, h, content, bold, align, false)
}

/// White on a black box.
fn inverted(x: f32, y: f32, w: f32, h: f32, content: &str, bold: bool, align: Align) -> Object {
    styled(x, y, w, h, content, bold, align, true)
}

fn styled(x: f32, y: f32, w: f32, h: f32, content: &str, bold: bool, align: Align, invert: bool) -> Object {
    Object {
        x,
        y,
        w,
        h,
        rotation: 0.0,
        kind: Kind::Text { text: content.into(), font: default_font(), bold, italic: false, size: 24.0, auto_fit: true, align, invert, underline: false },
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

    let both = if detail.is_empty() { title.into() } else { format!("{title}\n{detail}") };
    let rect = |x: f32, y: f32, w: f32, h: f32, stroke: f32, radius: f32, style: LineStyle| Object {
        x,
        y,
        w,
        h,
        rotation: 0.0,
        kind: Kind::Rect { stroke, radius, style, fill: false },
    };
    let symbol = |x: f32, size: f32, code: u32| Object {
        x,
        y: (h - size) / 2.0,
        w: size,
        h: size,
        rotation: 0.0,
        kind: Kind::Symbol { font: symbols::FONT.into(), code },
    };

    let mut all = vec![make("Groß", vec![text(pad, 2.0, w - 2.0 * pad, h - 4.0, &both, true, Align::Center)])];
    all.push(make(
        "Mit Zeile",
        vec![
            text(pad, 2.0, w - 2.0 * pad, h * 0.62, title, true, Align::Center),
            text(pad, h * 0.68, w - 2.0 * pad, h * 0.27, below, false, Align::Center),
        ],
    ));
    let icon = (h - 8.0).min(w * 0.3);
    let left = icon + 3.0 * pad;
    for (n, &code) in codes.iter().take(2).enumerate() {
        let mut objects = vec![symbol(pad, icon, code)];
        if detail.is_empty() {
            objects.push(text(left, 4.0, w - left - pad, h - 8.0, title, true, Align::Left));
        } else {
            objects.push(text(left, 3.0, w - left - pad, h * 0.6, title, true, Align::Left));
            objects.push(text(left, h * 0.66, w - left - pad, h * 0.28, detail, false, Align::Left));
        }
        // Sources identify tiles, so the second symbol layout needs its own name.
        if n == 0 {
            all.push(make("Mit Symbol", objects));
        } else {
            all.push(make("Mit Symbol 2", objects));
        }
    }
    all.push(make(
        "Rahmen",
        vec![rect(1.0, 1.0, w - 2.0, h - 2.0, 2.0, 6.0, LineStyle::Solid), text(10.0, 8.0, w - 20.0, h - 16.0, &both, true, Align::Center)],
    ));
    all.push(make("Invertiert", vec![inverted(1.0, 1.0, w - 2.0, h - 2.0, &both, true, Align::Center)]));
    if !detail.is_empty() {
        all.push(make(
            "Banner",
            vec![inverted(1.0, 1.0, w - 2.0, h * 0.56, title, true, Align::Center), text(pad, h * 0.62, w - 2.0 * pad, h * 0.34, detail, false, Align::Center)],
        ));
    }
    let rule = |y: f32| Object { x: pad, y, w: w - 2.0 * pad, h: 4.0, rotation: 0.0, kind: Kind::Line { stroke: 1.5, style: LineStyle::Solid } };
    if detail.is_empty() {
        all.push(make("Mit Linie", vec![text(pad, 2.0, w - 2.0 * pad, h * 0.72, title, true, Align::Center), rule(h * 0.8)]));
    } else {
        all.push(make(
            "Mit Linie",
            vec![
                text(pad, 2.0, w - 2.0 * pad, h * 0.5, title, true, Align::Center),
                rule(h * 0.55),
                text(pad, h * 0.65, w - 2.0 * pad, h * 0.3, detail, false, Align::Center),
            ],
        ));
    }
    if let Some(&code) = codes.first() {
        let right = w - icon - pad;
        let mut objects = Vec::new();
        if detail.is_empty() {
            objects.push(text(pad, 4.0, right - 2.0 * pad, h - 8.0, title, true, Align::Right));
        } else {
            objects.push(text(pad, 3.0, right - 2.0 * pad, h * 0.6, title, true, Align::Right));
            objects.push(text(pad, h * 0.66, right - 2.0 * pad, h * 0.28, detail, false, Align::Right));
        }
        objects.push(symbol(right, icon, code));
        all.push(make("Symbol rechts", objects));
    }
    all.push(make(
        "Doppelrahmen",
        vec![rect(1.0, 1.0, w - 2.0, h - 2.0, 1.5, 6.0, LineStyle::Double), text(12.0, 10.0, w - 24.0, h - 20.0, &both, true, Align::Center)],
    ));
    all.push(make(
        "Gestrichelt",
        vec![rect(1.0, 1.0, w - 2.0, h - 2.0, 1.5, 4.0, LineStyle::Dashed), text(10.0, 8.0, w - 20.0, h - 16.0, &both, true, Align::Center)],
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
    fn dictated_numbers_and_quantities() {
        assert_eq!(split("sechs Flaschen Apfelsaft, dritter Mai"), ("6 Flaschen Apfelsaft".into(), "3. Mai".into()));
        assert_eq!(split("Keller\nzwanzig sechsundzwanzig"), ("Keller".into(), "2026".into()));
        assert_eq!(split("Ein Apfel, heute zwei Stück"), ("Ein Apfel".into(), "{datum} 2 Stück".into()));
        let parts = from_parts("drei Komma fünf Liter", "zwölf Prozent", None, "29x90");
        assert!(parts.iter().all(|s| s.label.objects.iter().any(|o| matches!(&o.kind, Kind::Text { text, .. } if text.contains("3,5 Liter") || text == "12 %"))));
        for (input, want) in [
            ("Apfelmus mal sechs", ("Apfelmus", 6)),
            ("Apfelmus mal 6", ("Apfelmus", 6)),
            ("Apfelmus Mal 12 ", ("Apfelmus", 12)),
            ("Apfelmus x sechs", ("Apfelmus", 6)),
            ("Apfelmus sechs mal", ("Apfelmus", 6)),
            ("Apfelmus, heute 6 mal", ("Apfelmus, heute", 6)),
            ("Apfelmus sechsmal", ("Apfelmus", 6)),
            ("Apfelmus 6mal", ("Apfelmus", 6)),
            ("Apfelmus zwölf mal", ("Apfelmus", 12)),
            ("Apfelmus neunundneunzig mal", ("Apfelmus", 99)),
        ] {
            assert_eq!(quantity(input), (want.0, Some(want.1)), "{input}");
        }
        for plain in ["mal sechs", "sechs mal", "Apfelmus mal", "Apfelmus mal hundert", "Apfelmus ein mal", "Apfelmus einmal", "Apfelmus mal null", "Apfelmus x 6", "Apfelmus Sechsmal Drei", "Normal sechs", "Apfelmus mal sechsig"] {
            assert_eq!(quantity(plain), (plain, None), "{plain}");
        }
    }

    #[test]
    fn every_layout_renders_on_every_medium() {
        let mut renderer = Renderer::new(std::env::temp_dir());
        for m in crate::model::MEDIA {
            for input in ["Erdbeermarmelade, heute", "Kiste", "Sekt, trocken", "sechs Flaschen Apfelsaft, dritter Mai"] {
                let all = suggest(input, m.id, &[]);
                assert!(all.len() >= 6, "{} {input}", m.id);
                let mut names: Vec<_> = all.iter().map(|s| s.source.as_str()).collect();
                names.sort();
                names.dedup();
                assert_eq!(names.len(), all.len(), "layout names are tile identities: {input}");
                for s in all {
                    s.label.validate().unwrap();
                    renderer.render(&s.label).unwrap();
                }
            }
            let all = suggest("Erdbeermarmelade, heute", m.id, &[]);
            let names: Vec<_> = all.iter().map(|s| s.source.as_str()).collect();
            for want in ["Groß", "Mit Zeile", "Mit Symbol", "Rahmen", "Invertiert", "Banner", "Mit Linie", "Symbol rechts", "Doppelrahmen", "Gestrichelt"] {
                assert!(names.contains(&want), "{want} on {}", m.id);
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
