//! Read P-touch Editor templates (`.lbx`: a ZIP with `label.xml` and pictures).
//! Reading only; anything that cannot be carried over is reported.

use crate::library::Library;
use crate::model::{default_font, media, Align, Kind, Label, LineStyle, Object, Orientation};
use anyhow::Context;
use roxmltree::Node;
use std::io::Read;
use std::path::Path;

pub struct Imported {
    pub label: Label,
    pub warnings: Vec<String>,
}

/// Largest file read from an archive.
const MAX_ENTRY: u64 = 64 * 1024 * 1024;

fn read_entry(zip: &mut zip::ZipArchive<std::fs::File>, name: &str) -> anyhow::Result<Vec<u8>> {
    let mut data = Vec::new();
    zip.by_name(name)?.take(MAX_ENTRY).read_to_end(&mut data)?;
    Ok(data)
}

fn child<'a>(node: Node<'a, 'a>, name: &str) -> Option<Node<'a, 'a>> {
    node.descendants().find(|n| n.is_element() && n.tag_name().name() == name)
}

fn points(node: Node, attribute: &str) -> Option<f32> {
    node.attribute(attribute)?.trim_end_matches("pt").parse().ok().filter(|v: &f32| v.is_finite())
}

fn media_id(format: &str, width: f32) -> &'static str {
    match format {
        "271" => "29x90",
        "275" => "62x100",
        "258" => "29",
        "259" => "62",
        _ if width > 100.0 => "62",
        _ => "29",
    }
}

fn pen_style_name<'a>(style: Node<'a, 'a>) -> Option<&'a str> {
    child(style, "pen")?.attribute("style")
}

fn pen_style(style: Node) -> LineStyle {
    if pen_style_name(style) == Some("DASH") { LineStyle::Dashed } else { LineStyle::Solid }
}

fn pen_width(style: Node) -> f32 {
    child(style, "pen").and_then(|p| points(p, "widthX")).unwrap_or(1.5).clamp(0.5, 8.0)
}

fn brush_is_null(style: Node) -> bool {
    child(style, "brush").and_then(|b| b.attribute("style")) == Some("NULL")
}

/// `has_font` tells which families are installed, to report substitutions.
pub fn import(path: &Path, library: &Library, has_font: &dyn Fn(&str) -> bool) -> anyhow::Result<Imported> {
    let file = std::fs::File::open(path).with_context(|| format!("{} nicht lesbar", path.display()))?;
    let mut zip = zip::ZipArchive::new(file).context("keine .lbx-Datei")?;
    let xml = String::from_utf8(read_entry(&mut zip, "label.xml")?)?;
    let doc = roxmltree::Document::parse(&xml)?;
    let root = doc.root_element();

    let paper = child(root, "paper").context("Angaben zum Etikett fehlen")?;
    let width = points(paper, "width").unwrap_or(82.1);
    let id = media_id(paper.attribute("format").unwrap_or(""), width);
    let orientation = if paper.attribute("orientation") == Some("portrait") { Orientation::Portrait } else { Orientation::Landscape };
    let side = points(paper, "marginLeft").unwrap_or(4.4);
    let end = points(paper, "marginTop").unwrap_or(8.4);
    let (ox, oy) = match orientation {
        Orientation::Landscape => (end, side),
        Orientation::Portrait => (side, end),
    };
    let mut length = None;
    if media(id)?.page_length.is_none() && paper.attribute("autoLength") == Some("false") {
        length = points(paper, "height").map(|h| (h - 2.0 * end).clamp(20.0, 2800.0));
    }

    let mut warnings = Vec::new();
    let mut warn = |w: String| {
        if !warnings.contains(&w) {
            warnings.push(w);
        }
    };
    let mut objects = Vec::new();
    let list = child(root, "objects").context("Datei enthält keine Objekte")?;
    for node in list.children().filter(Node::is_element) {
        let name = node.tag_name().name();
        let Some(style) = child(node, "objectStyle") else { continue };
        let (Some(mut x), Some(mut y), Some(mut w), Some(mut h)) = (points(style, "x"), points(style, "y"), points(style, "width"), points(style, "height")) else {
            warn(format!("Objekt „{name}“ ohne Position übersprungen"));
            continue;
        };
        let kind = match name {
            "text" => {
                let text = child(node, "data").and_then(|d| d.text()).unwrap_or("").replace("\r\n", "\n").replace('\r', "\n");
                let log_font = child(node, "logFont");
                let mut font = log_font.and_then(|f| f.attribute("name")).unwrap_or("Helvetica").to_string();
                if !has_font(&font) {
                    warn(format!("Schrift „{font}“ fehlt, ersetzt durch Helvetica"));
                    font = default_font();
                }
                let families: std::collections::BTreeSet<_> =
                    node.descendants().filter(|n| n.tag_name().name() == "logFont").filter_map(|n| n.attribute("name")).collect();
                if families.len() > 1 {
                    warn("Gemischte Schriften in einem Textfeld vereinheitlicht".into());
                }
                let align = match child(node, "textAlign").and_then(|a| a.attribute("horizontalAlignment")) {
                    Some("LEFT") => Align::Left,
                    Some("RIGHT") => Align::Right,
                    _ => Align::Center,
                };
                Kind::Text {
                    text,
                    font,
                    bold: log_font.and_then(|f| f.attribute("weight")).and_then(|w| w.parse::<u32>().ok()).is_some_and(|w| w >= 600),
                    italic: log_font.and_then(|f| f.attribute("italic")) == Some("true"),
                    size: child(node, "fontExt").and_then(|f| points(f, "size")).unwrap_or(24.0),
                    auto_fit: child(node, "textControl").and_then(|c| c.attribute("control")) == Some("LONGTEXTFIXED"),
                    align,
                    invert: false,
                    underline: false,
                    valign: Default::default(),
                    line_spacing: 1.0,
                    spacing: 0.0,
                }
            }
            "image" => {
                let Some(inner) = child(node, "imageStyle").and_then(|s| s.attribute("fileName")) else {
                    warn("Bild ohne Datei übersprungen".into());
                    continue;
                };
                let ext = Path::new(inner).extension().map(|e| e.to_string_lossy().into_owned()).unwrap_or_else(|| "png".into());
                match read_entry(&mut zip, inner).and_then(|bytes| library.add_image_bytes(&bytes, &ext)) {
                    Ok(file) => Kind::image(file),
                    Err(e) => {
                        warn(format!("Bild „{inner}“ übersprungen: {e}"));
                        continue;
                    }
                }
            }
            "symbol" => {
                let s = child(node, "symbolStyle");
                match (s.and_then(|s| s.attribute("fontName")), s.and_then(|s| s.attribute("code")).and_then(|c| c.parse().ok())) {
                    (Some(font), Some(code)) => Kind::Symbol { font: font.into(), code },
                    _ => {
                        warn("Symbol ohne Zeichen übersprungen".into());
                        continue;
                    }
                }
            }
            "clipart" => {
                // "FONT,<family>,<code>,<n>": clip art stored as a font glyph.
                let original = child(node, "clipartStyle").and_then(|s| s.attribute("originalName")).unwrap_or("");
                let mut parts = original.split(',');
                match (parts.next(), parts.next(), parts.next().and_then(|c| c.parse().ok())) {
                    (Some("FONT"), Some(font), Some(code)) => Kind::Symbol { font: font.into(), code },
                    _ => {
                        warn(format!("ClipArt „{original}“ wird nicht unterstützt"));
                        continue;
                    }
                }
            }
            "frame" => {
                warn("Rahmenmuster als einfacher Rahmen übernommen".into());
                Kind::Rect { stroke: 1.5, radius: 3.0, style: pen_style(style), fill: false, shape: Default::default() }
            }
            // Only plain outlines: whether a pattern brush fills the shape is not known.
            "rect" if brush_is_null(style) && pen_style_name(style).is_some_and(|n| n != "NULL") => {
                let stroke = pen_width(style);
                let radius = child(node, "rectStyle").and_then(|r| points(r, "roundnessX")).unwrap_or(0.0).clamp(0.0, 500.0);
                Kind::Rect { stroke, radius, style: pen_style(style), fill: false, shape: Default::default() }
            }
            "poly" if child(node, "polyStyle").and_then(|p| p.attribute("shape")) == Some("LINE") && w.min(h) <= 2.0 && pen_style_name(style).is_some_and(|n| n != "NULL") => {
                // Straight horizontal or vertical line: give its hairline box a usable thickness.
                let stroke = pen_width(style);
                let thick = (3.0 * stroke).max(4.0);
                if w < h {
                    x += w / 2.0 - thick / 2.0;
                    w = thick;
                } else {
                    y += h / 2.0 - thick / 2.0;
                    h = thick;
                }
                Kind::Line { stroke, style: pen_style(style) }
            }
            other => {
                warn(format!("Element „{other}“ wird nicht unterstützt"));
                continue;
            }
        };
        if let Kind::Symbol { font, .. } = &kind {
            if !has_font(font) {
                warn(format!("Symbolschrift „{font}“ fehlt"));
            }
        }
        // Frames store width and height as seen; their angle only turns the pattern.
        let rotation = if matches!(kind, Kind::Rect { .. }) { 0.0 } else { points(style, "angle").unwrap_or(0.0) };
        objects.push(Object {
            x: x - ox,
            y: y - oy,
            w,
            h,
            rotation,
            kind,
        });
    }
    let label = Label { media: id.into(), orientation, length, flag: None, fold: Default::default(), numbering: Default::default(), objects };
    label.validate()?;
    Ok(Imported { label, warnings })
}

#[cfg(test)]
mod tests {
    use super::*;

    const XML: &str = r##"<pt:document xmlns:pt="p" xmlns:style="s" xmlns:text="t" xmlns:draw="d"><pt:body><style:sheet>
<style:paper width="82.1pt" height="254.6pt" marginLeft="4.4pt" marginTop="8.4pt" orientation="landscape" autoLength="false" format="271"/>
<pt:objects>
<text:text><pt:objectStyle x="8.4pt" y="4.4pt" width="237.8pt" height="73.3pt" angle="0"/>
<text:ptFontInfo><text:logFont name="Nirgendwo" weight="700" italic="false"/><text:fontExt size="39.8pt"/></text:ptFontInfo>
<text:textControl control="LONGTEXTFIXED"/><text:textAlign horizontalAlignment="LEFT"/><pt:data>Apfel
Mus</pt:data></text:text>
<draw:symbol><pt:objectStyle x="18.4pt" y="4.4pt" width="40pt" height="40pt"/><draw:symbolStyle fontName="Zeichen" code="177"/></draw:symbol>
</pt:objects></style:sheet></pt:body></pt:document>"##;

    #[test]
    fn imports_dashed_frames_outline_rects_and_lines() {
        use std::io::Write;
        let xml = r##"<pt:document xmlns:pt="p" xmlns:style="s" xmlns:draw="d"><pt:body><style:sheet>
<style:paper width="82.1pt" height="254.6pt" marginLeft="4.4pt" marginTop="8.4pt" orientation="landscape" format="271"/>
<pt:objects>
<draw:frame><pt:objectStyle x="8.4pt" y="4.4pt" width="100pt" height="40pt"><pt:pen style="DASH" widthX="0.5pt"/><pt:brush style="PATTERN"/></pt:objectStyle><draw:frameStyle style="3"/></draw:frame>
<draw:rect><pt:objectStyle x="8.4pt" y="4.4pt" width="50pt" height="20pt"><pt:pen style="INSIDEFRAME" widthX="2pt"/><pt:brush style="NULL"/></pt:objectStyle><draw:rectStyle shape="RECTANGLE" roundnessX="4pt"/></draw:rect>
<draw:rect><pt:objectStyle x="8.4pt" y="4.4pt" width="50pt" height="20pt"><pt:pen style="INSIDEFRAME" widthX="2pt"/><pt:brush style="PATTERN"/></pt:objectStyle><draw:rectStyle shape="RECTANGLE"/></draw:rect>
<draw:poly><pt:objectStyle x="40pt" y="10pt" width="0.4pt" height="50pt"><pt:pen style="DASH" widthX="1pt"/><pt:brush style="NULL"/></pt:objectStyle><draw:polyStyle shape="LINE"/></draw:poly>
</pt:objects></style:sheet></pt:body></pt:document>"##;
        let dir = std::env::temp_dir().join(format!("ol-lbx-dash-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("t.lbx");
        let mut w = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
        w.start_file("label.xml", zip::write::SimpleFileOptions::default()).unwrap();
        w.write_all(xml.as_bytes()).unwrap();
        w.finish().unwrap();
        let library = Library::new(&dir);
        let got = import(&path, &library, &|_| true).unwrap();
        let kinds: Vec<_> = got.label.objects.iter().map(|o| o.kind.clone()).collect();
        assert_eq!(kinds.len(), 3, "the pattern-filled rect is skipped: {:?}", got.warnings);
        assert!(matches!(kinds[0], Kind::Rect { style: LineStyle::Dashed, .. }));
        assert!(matches!(kinds[1], Kind::Rect { stroke, radius, style: LineStyle::Solid, fill: false, .. } if stroke == 2.0 && radius == 4.0));
        assert!(matches!(kinds[2], Kind::Line { stroke, style: LineStyle::Dashed } if stroke == 1.0));
        let line = &got.label.objects[2];
        assert!(line.h > line.w && (line.w - 4.0).abs() < 0.01, "{}x{}", line.w, line.h);
        assert!(got.warnings.iter().any(|w| w.contains("rect")));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn imports_text_and_symbol() {
        use std::io::Write;
        let dir = std::env::temp_dir().join(format!("ol-lbx-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("t.lbx");
        let mut w = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
        w.start_file("label.xml", zip::write::SimpleFileOptions::default()).unwrap();
        w.write_all(XML.as_bytes()).unwrap();
        w.finish().unwrap();

        let got = import(&path, &Library::new(&dir), &|f| f == "Zeichen").unwrap();
        assert_eq!(got.label.media, "29x90");
        let t = &got.label.objects[0];
        assert!(t.x.abs() < 0.01 && t.y.abs() < 0.01);
        assert!(matches!(&t.kind, Kind::Text { text, bold: true, auto_fit: true, align: Align::Left, font, .. } if text == "Apfel\nMus" && font == "Helvetica"));
        assert!(matches!(got.label.objects[1].kind, Kind::Symbol { code: 177, .. }));
        assert_eq!(got.warnings.len(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
