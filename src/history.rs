//! Print history: the labels last sent to the printer, in `history.json` in the library folder.

use crate::library::Library;
use crate::model::{Kind, Label};
use crate::print::Cut;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

const MAX_ENTRIES: usize = 50;

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct Entry {
    pub label: Label,
    pub copies: u32,
    /// Local time, "%d.%m.%Y %H:%M".
    pub printed_at: String,
    #[serde(default, skip_serializing_if = "Cut::is_each")]
    pub cut: Cut,
}

fn file(library: &Library) -> PathBuf {
    library.dir.join("history.json")
}

/// Newest first. A missing or broken file counts as empty.
pub fn recent(library: &Library) -> Vec<Entry> {
    std::fs::read_to_string(file(library))
        .ok()
        .and_then(|json| serde_json::from_str::<Vec<Entry>>(&json).ok())
        .unwrap_or_default()
}

/// Add a print to the history. Printing the same label again as the newest entry
/// updates that entry instead of adding a duplicate.
#[cfg(test)]
pub fn record(library: &Library, label: &Label, copies: u32) -> anyhow::Result<()> {
    record_with(library, label, copies, Cut::Each)
}

/// `record` for a print with the given cutting.
pub fn record_with(library: &Library, label: &Label, copies: u32, cut: Cut) -> anyhow::Result<()> {
    let mut entries = recent(library);
    let entry = Entry { label: label.clone(), copies, printed_at: chrono::Local::now().format("%d.%m.%Y %H:%M").to_string(), cut };
    if entries.first().is_some_and(|newest| newest.label == *label) {
        entries[0] = entry;
    } else {
        entries.insert(0, entry);
    }
    entries.truncate(MAX_ENTRIES);
    std::fs::create_dir_all(&library.dir)?;
    std::fs::write(file(library), serde_json::to_string_pretty(&entries)?)?;
    Ok(())
}

/// The first text on the label, for listings. Pictures get a placeholder.
pub fn title(label: &Label) -> String {
    label
        .objects
        .iter()
        .find_map(|o| match &o.kind {
            Kind::Text { text, .. } => Some(text.replace('\n', " ")),
            _ => None,
        })
        .unwrap_or_else(|| "(ohne Text)".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn library(name: &str) -> Library {
        Library::new(std::env::temp_dir().join(format!("ol-hist-{name}-{}", std::process::id())))
    }

    #[test]
    fn record_then_recent_newest_first() {
        let lib = library("roundtrip");
        let (a, b) = (Label::text("29x90", "Apfel").unwrap(), Label::text("29x90", "Birne").unwrap());
        record(&lib, &a, 1).unwrap();
        record(&lib, &b, 2).unwrap();
        let entries = recent(&lib);
        assert_eq!(entries.len(), 2);
        assert_eq!((&entries[0].label, entries[0].copies), (&b, 2));
        assert_eq!(entries[1].label, a);
        assert_eq!(entries[0].printed_at.len(), "01.01.2026 10:00".len());
        std::fs::remove_dir_all(&lib.dir).unwrap();
    }

    #[test]
    fn cut_is_stored_only_when_it_is_not_the_default() {
        let lib = library("cut");
        let a = Label::text("29x90", "Apfel").unwrap();
        record(&lib, &a, 2).unwrap();
        assert!(!std::fs::read_to_string(file(&lib)).unwrap().contains("cut"));
        record_with(&lib, &Label::text("29x90", "Birne").unwrap(), 2, Cut::End).unwrap();
        let entries = recent(&lib);
        assert_eq!((entries[0].cut, entries[1].cut), (Cut::End, Cut::Each));
        assert!(std::fs::read_to_string(file(&lib)).unwrap().contains(r#""cut": "end""#));
        std::fs::remove_dir_all(&lib.dir).unwrap();
    }

    #[test]
    fn same_label_as_newest_replaces_the_entry() {
        let lib = library("dedupe");
        let (a, b) = (Label::text("29x90", "Apfel").unwrap(), Label::text("29x90", "Birne").unwrap());
        record(&lib, &a, 1).unwrap();
        record(&lib, &b, 1).unwrap();
        record(&lib, &b, 4).unwrap();
        let entries = recent(&lib);
        assert_eq!(entries.len(), 2);
        assert_eq!((entries[0].label.clone(), entries[0].copies), (b, 4));
        // Only the newest is merged: printing an older label again adds an entry.
        record(&lib, &a, 1).unwrap();
        assert_eq!(recent(&lib).len(), 3);
        std::fs::remove_dir_all(&lib.dir).unwrap();
    }

    #[test]
    fn history_keeps_the_newest_fifty() {
        let lib = library("cap");
        for i in 0..55 {
            record(&lib, &Label::text("29x90", &format!("Nr {i}")).unwrap(), 1).unwrap();
        }
        let entries = recent(&lib);
        assert_eq!(entries.len(), 50);
        assert_eq!(title(&entries[0].label), "Nr 54");
        assert_eq!(title(&entries[49].label), "Nr 5");
        std::fs::remove_dir_all(&lib.dir).unwrap();
    }

    #[test]
    fn broken_file_reads_as_empty() {
        let lib = library("broken");
        std::fs::create_dir_all(&lib.dir).unwrap();
        assert!(recent(&lib).is_empty());
        std::fs::write(file(&lib), "{ kaputt").unwrap();
        assert!(recent(&lib).is_empty());
        record(&lib, &Label::text("29x90", "neu").unwrap(), 1).unwrap();
        assert_eq!(recent(&lib).len(), 1);
        std::fs::remove_dir_all(&lib.dir).unwrap();
    }
}
