//! Apple Intelligence on this Mac, through a small Swift helper next to the app.
//! Nothing leaves the machine.

use crate::symbols::SYMBOLS;
use anyhow::Context;
use serde::Deserialize;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

#[derive(Deserialize, Debug, PartialEq)]
pub struct Parts {
    pub title: String,
    pub detail: String,
    pub symbol: String,
}

fn helper() -> Option<PathBuf> {
    let path = std::env::current_exe().ok()?.with_file_name("openlabelr-apple");
    path.exists().then_some(path)
}

/// True when the helper was built into this installation.
pub fn installed() -> bool {
    helper().is_some()
}

pub fn symbol_code(name: &str) -> Option<u32> {
    SYMBOLS.iter().find(|(_, words)| words.split(' ').next() == Some(name)).map(|(code, _)| *code)
}

pub fn parts(input: &str) -> anyhow::Result<Parts> {
    let helper = helper().context("Apple-Helfer fehlt (nur in der gebauten App)")?;
    let names: Vec<_> = SYMBOLS.iter().filter_map(|(_, words)| words.split(' ').next()).collect();
    let mut child = Command::new(helper).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
    let request = serde_json::json!({ "input": input, "symbols": names }).to_string();
    child.stdin.take().context("kein Eingang zum Helfer")?.write_all(request.as_bytes())?;
    let out = child.wait_with_output()?;
    anyhow::ensure!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr).trim());
    let parts: Parts = serde_json::from_slice(&out.stdout).context("Antwort des Helfers unlesbar")?;
    anyhow::ensure!(!parts.title.trim().is_empty(), "Apple Intelligence hat nichts erkannt");
    Ok(parts)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn symbol_names_resolve_to_codes() {
        assert_eq!(symbol_code("erdbeer"), Some(61709));
        assert_eq!(symbol_code("keins"), None);
    }
}
