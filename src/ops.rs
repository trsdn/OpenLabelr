//! Actions shared by app, CLI and MCP, so the three behave the same.

use crate::library::{safe_name, Library};
use crate::model::{media, today, Kind, Label, Object, Orientation};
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
}

/// A label showing one picture as large as the printable area allows.
pub fn image_label(library: &Library, path: &Path, media_id: &str) -> anyhow::Result<Label> {
    let file = library.add_image(path)?;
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
    Ok(Label { media: m.id.into(), orientation, length, objects: vec![Object { x: 0.0, y: 0.0, w, h, rotation: 0.0, kind: Kind::Image { file } }] })
}

/// Build the label and fill its placeholders.
pub fn resolve(library: &Library, source: &Source) -> anyhow::Result<Label> {
    let given = [source.template.is_some(), source.text.is_some(), source.file.is_some(), source.label.is_some()];
    anyhow::ensure!(given.iter().filter(|g| **g).count() == 1, "genau eines angeben: Vorlage, Text, Datei oder Etikett");
    let media_id = source.media.as_deref().unwrap_or("29x90");
    let mut label = if let Some(name) = &source.template {
        let mut label = library.load(name)?;
        if let Some(id) = &source.media {
            label.media = media(id)?.id.into();
        }
        label
    } else if let Some(text) = &source.text {
        Label::text(media_id, text)?
    } else if let Some(file) = &source.file {
        image_label(library, Path::new(file), media_id)?
    } else {
        source.label.clone().unwrap_or_else(|| unreachable!("checked above"))
    };
    for key in source.values.keys() {
        anyhow::ensure!(label.fields().contains(key), "Die Vorlage hat kein Feld „{key}“ (Felder: {})", label.fields().join(", "));
    }
    label = label.filled(&source.values, &today());
    label.validate()?;
    Ok(label)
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
}
