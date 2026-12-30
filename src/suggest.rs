//! Finished labels for a typed line: from existing templates and built-in layouts.

use crate::model::{default_font, media, strip_height, Align, Format, Kind, Label, LineStyle, Media, Object, Orientation, Symbology};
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

/// "heute" -> {datum}, "morgen" -> {datum+1}, "in 3 Tagen" / "in 2 Wochen" -> {datum+3} / {datum+14}.
fn dated(text: &str) -> String {
    let words: Vec<&str> = text.split(' ').collect();
    let mut out: Vec<String> = Vec::new();
    let mut i = 0;
    while i < words.len() {
        let w = words[i];
        let ahead = (words.get(i + 1).and_then(|n| n.parse::<u32>().ok()), words.get(i + 2).map(|u| u.to_lowercase()));
        if w.eq_ignore_ascii_case("heute") {
            out.push("{datum}".into());
        } else if w == "morgen" {
            out.push("{datum+1}".into());
        } else if let (true, (Some(n @ 1..=999), Some(unit))) = (w.eq_ignore_ascii_case("in"), ahead)
            && let Some(days) = match unit.as_str() {
                "tag" | "tagen" => Some(n),
                "woche" | "wochen" => Some(n * 7),
                _ => None,
            }
        {
            out.push(format!("{{datum+{days}}}"));
            i += 3;
            continue;
        } else {
            out.push(w.into());
        }
        i += 1;
    }
    out.join(" ").trim().into()
}

/// Layouts for fields a model has already sorted out; `symbol` goes first.
pub fn from_parts(title: &str, detail: &str, symbol: Option<u32>, media_id: &str, format: Format) -> Vec<Suggestion> {
    let (title, detail) = (crate::numbers::digits(title.trim()), dated(&crate::numbers::digits(detail)));
    let codes = symbol.map(|c| vec![c]).unwrap_or_else(|| symbols::find(&format!("{title} {detail}")));
    let mut all = layouts(media_id, format, &title, &detail, &codes).unwrap_or_default();
    all.retain(|s| s.source != "Groß" && s.source != "Mit Symbol 2");
    all.sort_by_key(|s| s.source != "Mit Symbol");
    all.truncate(2);
    all
}

/// One built-in layout by name, filled with the given parts.
pub fn layout(media_id: &str, format: Format, name: &str, title: &str, detail: &str, symbol: Option<u32>) -> Option<Label> {
    let codes: Vec<u32> = symbol.into_iter().collect();
    layouts(media_id, format, title, &dated(detail), &codes).ok()?.into_iter().find(|s| s.source == name).map(|s| s.label)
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
        kind: Kind::Text { text: content.into(), font: default_font(), bold, italic: false, size: 24.0, auto_fit: true, align, invert, underline: false, valign: Default::default(), line_spacing: 1.0, spacing: 0.0 },
    }
}

/// The canvas (width, height as read) a format gives to this text. Endless tape keeps a fixed length;
/// "automatic" picks one that suits the text: a strip by its number of lines, a band by its longest line.
/// `extra` is room the layout needs beside the text.
pub fn canvas(m: &Media, format: Format, longest: usize, lines: usize, extra: f32) -> (f32, f32) {
    let long = format.length.unwrap_or_else(|| match format.orientation {
        Orientation::Portrait => strip_height(lines),
        Orientation::Landscape => (longest as f32 * format.cross(m) * 0.34 + extra).clamp(110.0, 600.0),
    });
    format.canvas(m, long)
}

/// The canvas of a format for a text as the layouts will see it (title and detail split off).
pub fn canvas_for(m: &Media, format: Format, text: &str) -> (f32, f32) {
    let (title, detail) = split(text);
    canvas(m, format, title.chars().count().max(detail.chars().count()), line_count(&title, &detail), 0.0)
}

/// The label of a layout on its canvas; `canvas` as returned by [`canvas`].
fn wrap(m: &Media, format: Format, (w, h): (f32, f32), source: &str, objects: Vec<Object>) -> Suggestion {
    let length = m.endless().then_some(if format.orientation == Orientation::Portrait { h } else { w });
    Suggestion { source: source.into(), label: Label { media: m.id.into(), orientation: format.orientation, length, flag: format.flag.filter(|_| m.endless()), fold: format.fold, numbering: Default::default(), objects } }
}

fn line_count(title: &str, detail: &str) -> usize {
    title.lines().count().max(1) + detail.lines().count()
}

fn layouts(media_id: &str, format: Format, title: &str, detail: &str, codes: &[u32]) -> anyhow::Result<Vec<Suggestion>> {
    let m = media(media_id)?;
    let longest = title.chars().count().max(detail.chars().count());
    let size @ (w, h) = canvas(m, format, longest, line_count(title, detail), 0.0);
    let make = |source: &str, objects: Vec<Object>| wrap(m, format, size, source, objects);
    let below = if detail.is_empty() { "{datum}" } else { detail };
    let pad = 4.0;
    // Too flat for two stacked lines of text (a strip under 16 mm): title and detail stand side by side.
    let flat = h < 46.0 && w > 2.0 * h;
    let tall = w < h;

    let both = if detail.is_empty() { title.into() } else { format!("{title}\n{detail}") };
    let rect = |x: f32, y: f32, w: f32, h: f32, stroke: f32, radius: f32, style: LineStyle| Object {
        x,
        y,
        w,
        h,
        rotation: 0.0,
        kind: Kind::Rect { stroke, radius, style, fill: false, shape: Default::default() },
    };
    let symbol = |x: f32, y: f32, size: f32, code: u32| Object { x, y, w: size, h: size, rotation: 0.0, kind: Kind::Symbol { font: symbols::FONT.into(), code } };
    // Title and detail in a box: stacked, or side by side when flat (title gets 62 % of the width).
    let duo = |x: f32, bw: f32, align: Align| -> Vec<Object> {
        if detail.is_empty() {
            vec![text(x, 4.0, bw, h - 8.0, title, true, align)]
        } else if flat {
            vec![text(x, 3.0, bw * 0.62, h - 6.0, title, true, align), text(x + bw * 0.66, 3.0, bw * 0.34, h - 6.0, detail, false, align)]
        } else {
            vec![text(x, 3.0, bw, h * 0.6, title, true, align), text(x, h * 0.66, bw, h * 0.28, detail, false, align)]
        }
    };

    let mut all = vec![make("Groß", vec![text(pad, 2.0, w - 2.0 * pad, h - 4.0, &both, true, Align::Center)])];
    if flat && !detail.is_empty() {
        all.push(make("Mit Zeile", duo(pad, w - 2.0 * pad, Align::Center)));
    } else {
        all.push(make(
            "Mit Zeile",
            vec![
                text(pad, 2.0, w - 2.0 * pad, h * 0.62, title, true, Align::Center),
                text(pad, h * 0.68, w - 2.0 * pad, h * 0.27, below, false, Align::Center),
            ],
        ));
    }
    for (n, &code) in codes.iter().take(2).enumerate() {
        let mut objects;
        if tall {
            // Symbol above, text below.
            let icon = (w - 8.0).min(h * 0.4);
            objects = vec![symbol((w - icon) / 2.0, pad, icon, code)];
            let top = icon + 2.0 * pad;
            objects.push(text(pad, top, w - 2.0 * pad, if detail.is_empty() { h - top - pad } else { (h - top) * 0.6 }, title, true, Align::Center));
            if !detail.is_empty() {
                objects.push(text(pad, top + (h - top) * 0.64, w - 2.0 * pad, (h - top) * 0.3, detail, false, Align::Center));
            }
        } else {
            let icon = (h - 8.0).min(w * 0.3);
            let left = icon + 3.0 * pad;
            objects = vec![symbol(pad, (h - icon) / 2.0, icon, code)];
            objects.extend(duo(left, w - left - pad, Align::Left));
        }
        // Sources identify tiles, so the second symbol layout needs its own name.
        all.push(make(if n == 0 { "Mit Symbol" } else { "Mit Symbol 2" }, objects));
    }
    all.push(make(
        "Rahmen",
        vec![rect(1.0, 1.0, w - 2.0, h - 2.0, 2.0, 6.0, LineStyle::Solid), text(10.0, 8.0, w - 20.0, h - 16.0, &both, true, Align::Center)],
    ));
    all.push(make("Invertiert", vec![inverted(1.0, 1.0, w - 2.0, h - 2.0, &both, true, Align::Center)]));
    if !detail.is_empty() {
        if flat {
            let box_w = (w - 2.0) * 0.55;
            all.push(make("Banner", vec![inverted(1.0, 1.0, box_w, h - 2.0, title, true, Align::Center), text(box_w + 2.0 * pad, 3.0, w - box_w - 3.0 * pad, h - 6.0, detail, false, Align::Center)]));
        } else {
            all.push(make(
                "Banner",
                vec![inverted(1.0, 1.0, w - 2.0, h * 0.56, title, true, Align::Center), text(pad, h * 0.62, w - 2.0 * pad, h * 0.34, detail, false, Align::Center)],
            ));
        }
    }
    let rule = |y: f32| Object { x: pad, y, w: w - 2.0 * pad, h: 4.0, rotation: 0.0, kind: Kind::Line { stroke: 1.5, style: LineStyle::Solid } };
    if detail.is_empty() {
        all.push(make("Mit Linie", vec![text(pad, 2.0, w - 2.0 * pad, h * 0.72, title, true, Align::Center), rule(h * 0.8)]));
    } else if flat {
        // A vertical rule between title and detail.
        let cut = w * 0.6;
        let bar = Object { x: cut - 2.0, y: 4.0, w: 4.0, h: h - 8.0, rotation: 0.0, kind: Kind::Line { stroke: 1.5, style: LineStyle::Solid } };
        all.push(make("Mit Linie", vec![text(pad, 3.0, cut - 2.0 * pad, h - 6.0, title, true, Align::Center), bar, text(cut + pad, 3.0, w - cut - 2.0 * pad, h - 6.0, detail, false, Align::Center)]));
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
        let mut objects;
        if tall {
            // Text above, symbol below.
            let icon = (w - 8.0).min(h * 0.4);
            let room = h - icon - 3.0 * pad;
            objects = vec![text(pad, pad, w - 2.0 * pad, if detail.is_empty() { room } else { room * 0.6 }, title, true, Align::Center)];
            if !detail.is_empty() {
                objects.push(text(pad, pad + room * 0.64, w - 2.0 * pad, room * 0.34, detail, false, Align::Center));
            }
            objects.push(symbol((w - icon) / 2.0, h - icon - pad, icon, code));
        } else {
            let icon = (h - 8.0).min(w * 0.3);
            let right = w - icon - pad;
            objects = duo(pad, right - 2.0 * pad, Align::Right);
            objects.push(symbol(right, (h - icon) / 2.0, icon, code));
        }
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

/// The first web address of the text (`http://`, `https://` or `www.`, the latter as https)
/// and the text without it.
fn find_url(input: &str) -> Option<(String, String)> {
    let word = input.split_whitespace().find(|w| {
        let w = w.to_lowercase();
        w.starts_with("http://") || w.starts_with("https://") || w.starts_with("www.")
    })?;
    let url = word.trim_end_matches(['.', ',', ';', ':', ')']);
    let full = if url.to_lowercase().starts_with("www.") { format!("https://{url}") } else { url.to_string() };
    let rest = input.replacen(url, "", 1).lines().map(|l| l.split_whitespace().collect::<Vec<_>>().join(" ")).filter(|l| !l.is_empty()).collect::<Vec<_>>().join("\n");
    Some((full, rest))
}

/// A QR code of the web address in the typed text, left or right, with the remaining text beside it.
fn qr_layouts(input: &str, media_id: &str, format: Format) -> Vec<Suggestion> {
    let (Some((url, rest)), Ok(m)) = (find_url(input), media(media_id)) else { return Vec::new() };
    let (mut title, detail) = split(&rest);
    if title.is_empty() {
        title = url.trim_start_matches("https://").trim_start_matches("http://").trim_end_matches('/').into();
    }
    let pad = 4.0;
    let longest = title.chars().count().max(detail.chars().count());
    // A band needs room for the code beside the text; a strip is as high as the code needs.
    let extra = format.cross(m) - 8.0 + 6.0 * pad;
    let format_h = match (format.orientation, format.length) {
        (Orientation::Portrait, None) => Format { length: Some(strip_height(line_count(&title, &detail)).max(if m.cross() < 120.0 { 120.0 } else { strip_height(2) })), ..format },
        _ => format,
    };
    let size @ (w, h) = canvas(m, format_h, longest, line_count(&title, &detail), extra);
    let make = |source: &str, objects: Vec<Object>| wrap(m, format_h, size, source, objects);
    let qr = |x: f32, y: f32, side: f32| Object { x, y, w: side, h: side, rotation: 0.0, kind: Kind::Code { data: url.clone(), symbology: Symbology::Qr } };
    let all = if w >= h && w - (h - 8.0) - 4.0 * pad >= 60.0 {
        // Wide label: code beside the text.
        let side = h - 8.0;
        let room = w - side - 4.0 * pad;
        let beside = |source: &str, code_x: f32, text_x: f32, align: Align| {
            let mut objects = vec![qr(code_x, 4.0, side)];
            if detail.is_empty() {
                objects.push(text(text_x, 4.0, room, h - 8.0, &title, true, align));
            } else {
                objects.push(text(text_x, 3.0, room, h * 0.6, &title, true, align));
                objects.push(text(text_x, h * 0.66, room, h * 0.28, &detail, false, align));
            }
            make(source, objects)
        };
        vec![beside("Mit QR-Code", pad, side + 3.0 * pad, Align::Left), beside("QR-Code rechts", w - side - pad, pad, Align::Right)]
    } else {
        // Tall label: code above or below the text.
        let side = (w - 8.0).min(h * 0.6);
        let (tw, th) = (w - 2.0 * pad, h - side - 3.0 * pad);
        let stacked = |source: &str, code_y: f32, text_y: f32| {
            let mut objects = vec![qr((w - side) / 2.0, code_y, side)];
            objects.push(text(pad, text_y, tw, if detail.is_empty() { th } else { th * 0.6 }, &title, true, Align::Center));
            if !detail.is_empty() {
                objects.push(text(pad, text_y + th * 0.64, tw, th * 0.36, &detail, false, Align::Center));
            }
            make(source, objects)
        };
        vec![stacked("Mit QR-Code", pad, side + 2.0 * pad), stacked("QR-Code unten", h - side - pad, pad)]
    };
    all.into_iter().filter(|s| s.label.validate().is_ok()).collect()
}

/// Everything that can be offered at once, without the AI. Layouts are built in `format`
/// (a fixed length stays as chosen); templates keep their own.
pub fn suggest(input: &str, media_id: &str, format: Format, templates: &[(String, Label)]) -> Vec<Suggestion> {
    let (title, detail) = split(input);
    if title.is_empty() {
        return Vec::new();
    }
    let mut out = from_templates(input, templates);
    out.extend(qr_layouts(input, media_id, format));
    out.extend(layouts(media_id, format, &title, &detail, &symbols::find(&format!("{title} {detail}"))).unwrap_or_default());
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::Renderer;

    fn std_fmt(id: &str) -> Format {
        Format::standard(media(id).unwrap())
    }

    #[test]
    fn splits_title_and_today() {
        assert_eq!(split("Apfelmus, heute eingekocht"), ("Apfelmus".into(), "{datum} eingekocht".into()));
        assert_eq!(split(" Kiste "), ("Kiste".into(), String::new()));
    }

    #[test]
    fn tomorrow_and_in_n_days_become_date_fields_in_the_detail_only() {
        assert_eq!(split("Sekt, morgen").1, "{datum+1}");
        assert_eq!(split("Sekt, in drei Tagen").1, "{datum+3}");
        assert_eq!(split("Joghurt, haltbar bis in 2 Wochen").1, "haltbar bis {datum+14}");
        assert_eq!(split("Sekt, in 1 Tag fällig").1, "{datum+1} fällig");
        // Only these exact forms, and never in the title.
        for plain in ["Sekt, übermorgen", "Sekt, in Tagen", "Sekt, in 3 Monaten", "Sekt, in 0 Tagen", "Sekt, in 3 Tagen,", "Sekt, in x Tagen"] {
            assert!(!split(plain).1.contains("{datum"), "{plain}");
        }
        assert_eq!(split("morgen"), ("morgen".into(), String::new()));
        assert_eq!(split("Sekt, heute und morgen").1, "{datum} und {datum+1}");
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
        let parts = from_parts("drei Komma fünf Liter", "zwölf Prozent", None, "29x90", std_fmt("29x90"));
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
                let all = suggest(input, m.id, Format::standard(m), &[]);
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
            let all = suggest("Erdbeermarmelade, heute", m.id, Format::standard(m), &[]);
            let names: Vec<_> = all.iter().map(|s| s.source.as_str()).collect();
            for want in ["Groß", "Mit Zeile", "Mit Symbol", "Rahmen", "Invertiert", "Banner", "Mit Linie", "Symbol rechts", "Doppelrahmen", "Gestrichelt"] {
                assert!(names.contains(&want), "{want} on {}", m.id);
            }
        }
        assert!(suggest("  ", "29x90", std_fmt("29x90"), &[]).is_empty());
    }

    #[test]
    fn a_web_address_offers_qr_layouts_and_only_then() {
        assert_eq!(find_url("Doku https://example.org/a, heute"), Some(("https://example.org/a".into(), "Doku , heute".into())));
        assert_eq!(find_url("Info www.example.de.").map(|u| u.0), Some("https://www.example.de".into()));
        assert!(find_url("Apfelmus, wwwx und httpd").is_none());
        let mut renderer = Renderer::new(std::env::temp_dir());
        for m in crate::model::MEDIA {
            let names = |input: &str| suggest(input, m.id, Format::standard(m), &[]).into_iter().map(|s| s.source).collect::<Vec<_>>();
            assert!(!names("Apfelmus, heute").iter().any(|n| n.contains("QR")));
            let all = suggest("Handbuch https://example.org/handbuch", m.id, Format::standard(m), &[]);
            let qr: Vec<_> = all.iter().filter(|s| s.source.contains("QR-Code")).collect();
            assert_eq!(qr.len(), 2, "{}", m.id);
            for s in qr {
                let code = s.label.objects.iter().find(|o| matches!(o.kind, Kind::Code { .. })).unwrap();
                assert!(matches!(&code.kind, Kind::Code { data, symbology: Symbology::Qr } if data == "https://example.org/handbuch"));
                assert!(s.label.objects.iter().any(|o| matches!(&o.kind, Kind::Text { text, .. } if text == "Handbuch")));
                renderer.render(&s.label).unwrap();
            }
            let pos: Vec<(f32, f32)> = all.iter().filter(|s| s.source.contains("QR-Code")).map(|s| (s.label.objects[0].x, s.label.objects[0].y)).collect();
            assert!(pos[0].0 < pos[1].0 || (pos[0].0 == pos[1].0 && pos[0].1 < pos[1].1), "left or top first, then right or bottom");
        }
        // A bare address is shown as text beside its code.
        let bare = suggest("https://example.org", "29x90", std_fmt("29x90"), &[]);
        assert!(matches!(&bare.iter().find(|s| s.source == "Mit QR-Code").unwrap().label.objects[1].kind, Kind::Text { text, .. } if text == "example.org"));
    }

    #[test]
    fn strip_layouts_stay_inside_the_canvas_and_keep_the_chosen_height() {
        let m = media("62").unwrap();
        let mut renderer = Renderer::new(std::env::temp_dir());
        for mm in [12.7_f32, 17.0, 25.0, 38.0] {
            let height = crate::edit::to_pt(mm);
            let format = Format { orientation: Orientation::Portrait, length: Some(height), flag: None, fold: Default::default() };
            for input in ["eSun PLA+ black", "Erdbeermarmelade, heute", "Handbuch https://example.org/h"] {
                let all = suggest(input, m.id, format, &[]);
                assert!(all.len() >= 6, "{input}");
                for s in all {
                    let l = &s.label;
                    assert_eq!((l.orientation, l.length), (Orientation::Portrait, Some(height)), "{} keeps the format", s.source);
                    let (cw, ch) = renderer.canvas_pt(l).unwrap();
                    assert_eq!((cw, ch), (m.cross(), height), "{}", s.source);
                    for o in &l.objects {
                        assert!(o.x >= -0.01 && o.y >= -0.01 && o.x + o.w <= cw + 0.01 && o.y + o.h <= ch + 0.01, "{} {mm} mm {input}: {o:?} outside {cw}×{ch}", s.source);
                    }
                    renderer.render(l).unwrap();
                }
            }
        }
    }

    #[test]
    fn automatic_strips_follow_the_lines_and_bands_the_text() {
        let m = media("62").unwrap();
        let strip = Format::standard(m);
        assert_eq!(strip.orientation, Orientation::Portrait);
        let height = |input: &str| suggest(input, m.id, strip, &[])[0].label.length.unwrap();
        assert!(crate::edit::to_mm(height("eSun PLA+ black")) <= 25.0);
        assert!((crate::edit::to_mm(height("eSun PLA+ black")) - 15.0).abs() < 0.2);
        assert!((crate::edit::to_mm(height("Mus, heute")) - 24.0).abs() < 0.2);
        assert!(height("Mus\nheute\nnoch eine Zeile") > height("Mus, heute"));
        let band = suggest("eSun PLA+ black", m.id, Format { orientation: Orientation::Landscape, length: None, flag: None, fold: Default::default() }, &[]);
        assert!(band.iter().all(|s| s.label.orientation == Orientation::Landscape && s.label.length.is_some()));
        // A fresh text label on endless tape is a short strip, not a 62 mm high band.
        let fresh = Label::text("62", "Text").unwrap();
        assert!(fresh.orientation == Orientation::Portrait && crate::edit::to_mm(fresh.length.unwrap()) <= 25.0);
    }

    #[test]
    fn template_name_prefix_fills_the_template() {
        let templates = vec![("Gläser".to_string(), Label::text("29x90", "alt").unwrap())];
        let first = &suggest("gläser Apfelmus", "29x90", std_fmt("29x90"), &templates)[0];
        assert_eq!(first.source, "Vorlage Gläser");
        assert!(matches!(&first.label.objects[0].kind, Kind::Text { text, .. } if text == "Apfelmus"));
        // A word that only appears in the template offers it unchanged.
        assert_eq!(suggest("alt", "29x90", std_fmt("29x90"), &templates)[0].source, "Vorlage Gläser");
    }
}
