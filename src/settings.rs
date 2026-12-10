//! Settings file plus the API key in the macOS keychain.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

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
