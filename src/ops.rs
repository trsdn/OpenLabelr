//! Actions shared by app, CLI and MCP, so the three behave the same.

use crate::library::{safe_name, Library};
use crate::model::{media, today, Fold, Format, Kind, Label, Object, Orientation, MIN_TAPE_PT};
use crate::render::Renderer;
use std::collections::BTreeMap;
use std::path::Path;

/// What to make a label from. Exactly one of the first four is given.
#[derive(Default)]
pub struct Source {
    pub template: Option<String>,
    pub text: Option<String>,
    pub file: Option<String>,
    pub label: Option<Label>,
    pub media: Option<String>,
    pub values: BTreeMap<String, String>,
    /// First number of `{nr}`, instead of the label's own.
    pub start: Option<i64>,
    /// Format of a text label: `Portrait` is a strip across an endless roll, `Landscape` text along it.
    pub orientation: Option<Orientation>,
    /// Endless roll: fixed height of the strip (length of the band) in mm; shorter than 12.7 mm becomes 12.7 mm.
    pub height_mm: Option<f32>,
    /// Endless roll: print a flag to fold around a rod this thick (mm). Works with every source.
    pub flag_mm: Option<f32>,
    /// Where the flag is folded: halves side by side (`Vertical`, the standard) or one above the other.
    pub flag_fold: Fold,
}

impl Source {
    /// The format asked for, on top of the roll's standard. Only a text label can take one.
    fn format(&self, media_id: &str) -> anyhow::Result<Format> {
        let m = media(media_id)?;
        // Die-cut labels make no flag; `finish` says so.
        let standard = Format { flag: self.flag()?.filter(|_| m.endless()), fold: self.flag_fold, ..Format::standard(m) };
        if self.orientation.is_none() && self.height_mm.is_none() {
            return Ok(standard);
        }
        anyhow::ensure!(self.text.is_some(), "Ausrichtung und Höhe gelten nur für Text (nicht für Vorlagen, Dateien oder fertige Etiketten)");
        let length = match self.height_mm {
            None => None,
            Some(mm) => {
                anyhow::ensure!(m.endless(), "Die Höhe gibt es nur bei Endlosrollen (29, 62)");
                anyhow::ensure!(mm.is_finite() && mm <= 980.0, "Höhe außerhalb 12,7–980 mm");
                Some(crate::edit::to_pt(mm).max(MIN_TAPE_PT))
            }
        };
        Ok(Format { orientation: self.orientation.unwrap_or(standard.orientation), length, ..standard })
    }

    /// Rod thickness of the flag asked for, in points.
    fn flag(&self) -> anyhow::Result<Option<f32>> {
        let Some(mm) = self.flag_mm else { return Ok(None) };
        anyhow::ensure!(mm.is_finite() && (0.0..=40.0).contains(&mm), "Stabdicke außerhalb 0–40 mm");
        Ok(Some(crate::edit::to_pt(mm).min(crate::model::MAX_ROD_PT)))
    }
}

/// A label showing one picture as large as the printable area allows.
pub fn image_label(library: &Library, path: &Path, media_id: &str) -> anyhow::Result<Label> {
    let file = library.add_image(path)?;
    picture_label(library, file, media_id)
}

/// One label per PDF page, in page order; a picture gives exactly one label.
pub fn file_labels(library: &Library, path: &Path, media_id: &str) -> anyhow::Result<Vec<Label>> {
    if !path.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf")) {
        return Ok(vec![image_label(library, path, media_id)?]);
    }
    library.add_pdf_pages(path)?.into_iter().map(|file| picture_label(library, file, media_id)).collect()
}

/// The label for a picture already in the library, as large as the printable area allows.
pub(crate) fn picture_label(library: &Library, file: String, media_id: &str) -> anyhow::Result<Label> {
    let (iw, ih) = image::image_dimensions(library.image_dir().join(&file))?;
    let m = media(media_id)?;
    let aspect = iw as f32 / ih.max(1) as f32;
    // Turn the label so a tall picture is not shrunk to a stamp.
    let orientation = if m.page_length.is_some() && aspect < 1.0 { Orientation::Portrait } else { Orientation::Landscape };
    let long = m.long().unwrap_or((m.cross() * aspect).clamp(36.0, 2800.0));
    let (w, h) = match orientation {
        Orientation::Landscape => (long, m.cross()),
        Orientation::Portrait => (m.cross(), long),
    };
    let length = m.page_length.is_none().then_some(long);
    Ok(Label { media: m.id.into(), orientation, length, flag: None, fold: Default::default(), numbering: Default::default(), objects: vec![Object { x: 0.0, y: 0.0, w, h, rotation: 0.0, kind: Kind::image(file) }] })
}

/// Exactly one of template, text, file or label must be given.
fn check_sources(source: &Source) -> anyhow::Result<()> {
    let given = [source.template.is_some(), source.text.is_some(), source.file.is_some(), source.label.is_some()];
    anyhow::ensure!(given.iter().filter(|g| **g).count() == 1, "genau eines angeben: Vorlage, Text, Datei oder Etikett");
    Ok(())
}

/// Check the placeholder values against the label, then fill and validate it.
fn finish(mut label: Label, source: &Source) -> anyhow::Result<Label> {
    for key in source.values.keys() {
        anyhow::ensure!(label.fields().contains(key), "Die Vorlage hat kein Feld „{key}“ (Felder: {})", label.fields().join(", "));
    }
    // `{nr}` stays open: printing numbers each copy.
    label = label.filled_open(&source.values, &today());
    if let Some(start) = source.start {
        label.numbering.start = start;
    }
    if let Some(rod) = source.flag()? {
        let m = media(&label.media)?;
        let old = Format::of(&label);
        label.flag = Some(rod);
        label.fold = source.flag_fold;
        let new = Format::of(&label);
        // Halves that share the tape's width are narrower than the label was: fit what is on it.
        if m.endless() && new.cross(m) > 0.0 && (old.cross(m) - new.cross(m)).abs() > 0.01 {
            let along = |o: &Object| if label.orientation == Orientation::Portrait { o.y + o.h } else { o.x + o.w };
            let long = label.length.unwrap_or_else(|| label.objects.iter().map(along).fold(0.0, f32::max));
            crate::edit::resize_objects(&mut label.objects, old.canvas(m, long), new.canvas(m, long));
        }
    }
    label.validate()?;
    Ok(label)
}

/// Every label a source makes: one per PDF page, or one for anything else.
/// `page` (1-based) keeps only that page of a PDF.
pub fn resolve_pages(library: &Library, source: &Source, page: Option<usize>) -> anyhow::Result<Vec<Label>> {
    check_sources(source)?;
    match &source.file {
        Some(file) => {
            let labels = file_labels(library, Path::new(file), source.media.as_deref().unwrap_or("29x90"))?;
            select_page(labels, page)?.into_iter().map(|label| finish(label, source)).collect()
        }
        None => {
            anyhow::ensure!(page.is_none(), "--page gilt nur für PDF-Dateien (--file)");
            Ok(vec![resolve(library, source)?])
        }
    }
}

/// Keeps page `page` (1-based) of the labels, or all of them without a page.
pub fn select_page(labels: Vec<Label>, page: Option<usize>) -> anyhow::Result<Vec<Label>> {
    let Some(page) = page else { return Ok(labels) };
    let total = labels.len();
    anyhow::ensure!((1..=total).contains(&page), "Seite {page} gibt es nicht (die Datei hat {total} Seite(n))");
    Ok(labels.into_iter().skip(page - 1).take(1).collect())
}

/// Build the label and fill its placeholders.
pub fn resolve(library: &Library, source: &Source) -> anyhow::Result<Label> {
    check_sources(source)?;
    let media_id = source.media.as_deref().unwrap_or("29x90");
    source.format(media_id)?;
    let label = if let Some(name) = &source.template {
        let mut label = library.load(name)?;
        if let Some(id) = &source.media {
            label.media = media(id)?.id.into();
        }
        label
    } else if let Some(text) = &source.text {
        Label::text_in(media_id, source.format(media_id)?, text)?
    } else if let Some(file) = &source.file {
        image_label(library, Path::new(file), media_id)?
    } else {
        source.label.clone().unwrap_or_else(|| unreachable!("checked above"))
    };
    finish(label, source)
}

/// Import `.lbx` files; existing templates are not overwritten.
pub fn import_lbx(library: &Library, renderer: &Renderer, path: &Path) -> anyhow::Result<(String, Vec<String>)> {
    let imported = crate::lbx::import(path, library, &|f| renderer.has_font(f))?;
    let base = safe_name(&path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default())?;
    let mut name = base.clone();
    let mut n = 2;
    while library.exists(&name) {
        name = format!("{base} {n}");
        n += 1;
    }
    Ok((library.save(&name, &imported.label)?, imported.warnings))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn needs_exactly_one_source_and_known_fields() {
        let lib = Library::new(std::env::temp_dir().join("ol-ops-none"));
        assert!(resolve(&lib, &Source::default()).is_err());
        let source = Source { text: Some("a".into()), values: BTreeMap::from([("x".into(), "y".into())]), ..Default::default() };
        assert!(resolve(&lib, &source).is_err());
    }

    #[test]
    fn picture_gives_one_label_and_pages_are_picked() {
        let dir = std::env::temp_dir().join(format!("ol-ops-pages-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let picture = dir.join("bild.png");
        image::RgbaImage::new(40, 20).save(&picture).unwrap();
        let lib = Library::new(dir.join("lib"));
        let labels = file_labels(&lib, &picture, "29x90").unwrap();
        assert_eq!(labels.len(), 1);
        assert_eq!(labels[0].media, "29x90");

        let three: Vec<Label> = (1..=3).map(|i| Label::text("29x90", &format!("S{i}")).unwrap()).collect();
        assert_eq!(select_page(three.clone(), None).unwrap().len(), 3);
        assert_eq!(select_page(three.clone(), Some(2)).unwrap(), [three[1].clone()]);
        assert!(select_page(three.clone(), Some(4)).is_err());
        assert!(select_page(three.clone(), Some(0)).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn numbering_stays_open_until_printing_and_start_can_be_overridden() {
        let lib = Library::new(std::env::temp_dir().join("ol-ops-nr"));
        let mut label = Label::text("29x90", "Nr {nr} vom {datum}").unwrap();
        label.numbering.digits = 3;
        let source = Source { label: Some(label), start: Some(40), ..Default::default() };
        let resolved = resolve(&lib, &source).unwrap();
        assert_eq!(resolved.numbering.start, 40);
        assert!(matches!(&resolved.objects[0].kind, Kind::Text { text, .. } if text.starts_with("Nr {nr} vom ") && !text.contains("{datum}")));
        assert!(matches!(&resolved.numbered(1).objects[0].kind, Kind::Text { text, .. } if text.starts_with("Nr 041 vom ")));
    }

    #[test]
    fn page_option_only_applies_to_files() {
        let lib = Library::new(std::env::temp_dir().join("ol-ops-none"));
        let source = Source { text: Some("a".into()), ..Default::default() };
        assert_eq!(resolve_pages(&lib, &source, None).unwrap().len(), 1);
        assert!(resolve_pages(&lib, &source, Some(1)).is_err());
    }
}
