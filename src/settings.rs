//! Settings file plus the API key in the macOS keychain.

use crate::model::{media, Fold, Format, Orientation};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;

/// What the user chose for one roll; the default (nothing chosen) is not stored.
#[derive(Serialize, Deserialize, Default, Clone, Copy, PartialEq, Debug)]
pub struct RollFormat {
    /// `None` is the standard for the roll: a strip on endless tape.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub orientation: Option<Orientation>,
    /// Fixed length along the tape in points; `None` is automatic.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub length: Option<f32>,
    /// Rod thickness of a flag in points; `None` is a plain label.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flag: Option<f32>,
    #[serde(default, skip_serializing_if = "is_default")]
    pub fold: Fold,
}

fn is_default(fold: &Fold) -> bool {
    *fold == Fold::default()
}

#[derive(Serialize, Deserialize, Default, Clone)]
#[serde(default)]
pub struct Settings {
    pub library: Option<String>,
    /// OpenAI-compatible base URL, e.g. `http://localhost:11434/v1`.
    pub ai_base_url: String,
    pub ai_model: String,
    pub printer: Option<String>,
    /// Ask the AI only on a button press instead of while typing.
    pub ai_manual: bool,
    /// Switch off the on-device suggestions.
    pub apple_off: bool,
    /// Keep the endpoint's settings but do not ask it.
    pub ai_off: bool,
    /// Do not look for updates by itself.
    pub update_off: bool,
    /// When the app last looked for an update by itself, in seconds since 1970.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub update_checked: Option<i64>,
    /// The roll that was in use last.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub media: Option<String>,
    /// Chosen format per roll id.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub formats: BTreeMap<String, RollFormat>,
}

fn path() -> PathBuf {
    std::env::var_os("OPENLABELR_SETTINGS")
        .map(PathBuf::from)
        .unwrap_or_else(|| dirs::config_dir().unwrap_or_default().join("OpenLabelr/settings.json"))
}

impl Settings {
    pub fn load() -> Self {
        std::fs::read_to_string(path()).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
    }

    pub fn save(&self) -> anyhow::Result<()> {
        let p = path();
        if let Some(dir) = p.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(p, serde_json::to_string_pretty(self)?)?;
        Ok(())
    }

    /// The format chosen for a roll, else the standard.
    pub fn format(&self, media_id: &str) -> Format {
        let standard = media(media_id).map(Format::standard).unwrap_or(Format { orientation: Orientation::Landscape, length: None, flag: None, fold: Default::default() });
        let chosen = self.formats.get(media_id).copied().unwrap_or_default();
        Format { orientation: chosen.orientation.unwrap_or(standard.orientation), length: chosen.length, flag: chosen.flag, fold: chosen.fold }
    }

    /// Remember the format for a roll; the standard leaves no trace.
    pub fn set_format(&mut self, media_id: &str, format: Format) {
        let standard = media(media_id).ok().map(|m| Format::standard(m).orientation);
        let chosen = RollFormat { orientation: Some(format.orientation).filter(|o| Some(*o) != standard), length: format.length, flag: format.flag, fold: format.fold };
        if chosen == RollFormat::default() {
            self.formats.remove(media_id);
        } else {
            self.formats.insert(media_id.into(), chosen);
        }
    }

    pub fn printer(&self) -> String {
        self.printer.clone().unwrap_or_else(|| "Brother_QL_700".into())
    }
}

fn key_entry() -> keyring::Result<keyring::Entry> {
    keyring::Entry::new("OpenLabelr", "ai-api-key")
}

pub fn api_key() -> Option<String> {
    std::env::var("OPENLABELR_API_KEY").ok().or_else(|| key_entry().and_then(|e| e.get_password()).ok())
}

pub fn set_api_key(key: &str) -> anyhow::Result<()> {
    if key.is_empty() {
        let _ = key_entry()?.delete_credential();
    } else {
        key_entry()?.set_password(key)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_round_trip_and_the_standard_leaves_no_trace() {
        let mut s = Settings::default();
        assert_eq!(s.format("62"), Format { orientation: Orientation::Portrait, length: None, flag: None, fold: Default::default() });
        assert_eq!(s.format("29x90").orientation, Orientation::Landscape);
        s.media = Some("62".into());
        s.set_format("62", Format { orientation: Orientation::Landscape, length: Some(283.0), flag: None, fold: Default::default() });
        s.set_format("29x90", Format { orientation: Orientation::Portrait, length: None, flag: None, fold: Default::default() });
        s.set_format("29", Format { orientation: Orientation::Portrait, length: Some(40.0), flag: None, fold: Default::default() });
        let back: Settings = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!(back.format("62"), Format { orientation: Orientation::Landscape, length: Some(283.0), flag: None, fold: Default::default() });
        assert_eq!(back.format("29x90").orientation, Orientation::Portrait);
        assert_eq!(back.format("29"), Format { orientation: Orientation::Portrait, length: Some(40.0), flag: None, fold: Default::default() });
        assert_eq!(back.media.as_deref(), Some("62"));
        s.set_format("62", Format::standard(media("62").unwrap()));
        assert!(!s.formats.contains_key("62"));
        let plain = serde_json::to_string(&Settings::default()).unwrap();
        assert!(!plain.contains("formats") && !plain.contains("\"media\""), "{plain}");
    }
}
