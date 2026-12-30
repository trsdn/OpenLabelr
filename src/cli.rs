use crate::history;
use crate::library::Library;
use crate::model::{Format, Label, Orientation};
use crate::ops::{self, Source};
use crate::print::Cut;
use crate::render::Renderer;
use crate::settings::{self, Settings};
use anyhow::Context;
use clap::{Args, Parser, Subcommand};
use serde_json::json;
use std::path::PathBuf;

#[derive(Parser)]
#[command(name = "openlabelr", version, about = "Etiketten für den Brother QL-700. Ohne Befehl startet die App.")]
pub struct Cli {
    /// Maschinenlesbare Ausgabe
    #[arg(long, global = true)]
    json: bool,
    /// App mit diesem Text in der Eingabezeile öffnen
    #[arg(long = "text", value_name = "TEXT", id = "start-text")]
    pub start_text: Option<String>,
    #[command(subcommand)]
    pub command: Option<Cmd>,
}

/// Format of an endless roll or die-cut label.
#[derive(Args, Clone, Copy, Default)]
pub struct Shape {
    /// Endlosrolle: Text längs der Rolle (Band) statt quer über die Rolle (Streifen, Standard)
    #[arg(long)]
    band: bool,
    /// Gestanzte Etiketten: hochkant statt quer
    #[arg(long)]
    hoch: bool,
    /// Endlosrolle: Höhe des Streifens bzw. Länge des Bandes in mm (mindestens 12,7), sonst passend zum Text
    #[arg(long, value_name = "MM")]
    hoehe: Option<f32>,
    /// Endlosrolle: Fahne – zweimal gedruckt, um einen Stab dieser Dicke (mm) gefaltet und zusammengeklebt
    #[arg(long, value_name = "MM", num_args = 0..=1, default_missing_value = "6")]
    fahne: Option<f32>,
    /// Fahne: Hälften übereinander (Faltkante waagerecht, Stab liegt) statt nebeneinander (Faltkante senkrecht)
    #[arg(long, requires = "fahne")]
    waagerecht: bool,
}

impl Shape {
    fn fold(&self) -> crate::model::Fold {
        if self.waagerecht { crate::model::Fold::Horizontal } else { crate::model::Fold::Vertical }
    }

    fn orientation(&self) -> Option<Orientation> {
        match (self.band, self.hoch) {
            (true, _) => Some(Orientation::Landscape),
            (_, true) => Some(Orientation::Portrait),
            _ => None,
        }
    }
}

#[derive(Args)]
pub struct From {
    /// Name der Vorlage
    template: Option<String>,
    #[arg(long)]
    text: Option<String>,
    /// Bild oder PDF
    #[arg(long)]
    file: Option<String>,
    /// 29x90, 62x100, 62x29, 29, 62
    #[arg(long)]
    media: Option<String>,
    /// Platzhalter füllen: --set inhalt=Apfelmus
    #[arg(long = "set", value_name = "FELD=WERT")]
    set: Vec<String>,
    /// Erste Nummer für {nr} (Standard 1, sonst die der Vorlage)
    #[arg(long, value_name = "N", allow_negative_numbers = true)]
    start: Option<i64>,
    #[command(flatten)]
    shape: Shape,
}

#[derive(Subcommand)]
pub enum Cmd {
    /// Vorlagen auflisten
    List,
    /// Etikett drucken (bei PDFs jede Seite als Etikett)
    Print {
        #[command(flatten)]
        from: From,
        #[arg(long, default_value_t = 1)]
        copies: u32,
        /// Schneiden: nach jedem Etikett (each) oder erst am Ende des Auftrags (end)
        #[arg(long, value_enum, default_value_t = Cut::Each)]
        cut: Cut,
        /// Nur diese Seite eines PDFs (ab 1)
        #[arg(long, value_name = "N")]
        page: Option<usize>,
    },
    /// Vorschau als PNG speichern
    Render {
        #[command(flatten)]
        from: From,
        #[arg(long)]
        out: PathBuf,
        /// Seite eines PDFs (ab 1), sonst die erste
        #[arg(long, value_name = "N")]
        page: Option<usize>,
    },
    /// Gedruckte Etiketten auflisten, neueste zuerst
    History,
    /// Etikett aus dem Verlauf noch einmal drucken
    Reprint {
        /// Eintrag aus `history` (1 = neuester)
        #[arg(default_value_t = 1)]
        n: usize,
    },
    /// Vorlage aus Etikett-JSON anlegen
    New {
        name: String,
        #[arg(long)]
        json_file: PathBuf,
    },
    /// Etikett per KI erzeugen (druckt nie)
    Generate {
        description: String,
        #[arg(long, default_value = "29x90")]
        media: String,
        #[arg(long)]
        save: Option<String>,
        /// Apple Intelligence auf diesem Mac statt des Endpunkts
        #[arg(long)]
        apple: bool,
        #[command(flatten)]
        shape: Shape,
    },
    /// .lbx-Dateien übernehmen
    Import { files: Vec<PathBuf> },
    /// KI-Endpunkt und Bibliothek einstellen
    Config {
        #[arg(long)]
        ai_url: Option<String>,
        #[arg(long)]
        ai_model: Option<String>,
        /// Schlüssel von der Standardeingabe in den Schlüsselbund legen
        #[arg(long)]
        ai_key_stdin: bool,
        #[arg(long)]
        library: Option<String>,
    },
    /// Drucker prüfen
    Status,
    /// MCP-Server über stdio starten
    Mcp {
        /// Ordner, aus dem der Client Dateien drucken darf (mehrfach möglich)
        #[arg(long, value_name = "ORDNER")]
        allow_files: Vec<PathBuf>,
    },
}

fn source(from: From) -> anyhow::Result<Source> {
    let values = from
        .set
        .iter()
        .map(|s| s.split_once('=').map(|(k, v)| (k.to_string(), v.to_string())).with_context(|| format!("--set erwartet FELD=WERT, nicht „{s}“")))
        .collect::<anyhow::Result<_>>()?;
    Ok(Source { template: from.template, text: from.text, file: from.file, label: None, media: from.media, values, start: from.start, orientation: from.shape.orientation(), height_mm: from.shape.hoehe, flag_mm: from.shape.fahne, flag_fold: from.shape.fold() })
}

/// Prints each label and notes it in the history. A failed history write only warns,
/// since the labels are already out.
fn print_and_record(library: &Library, renderer: &mut Renderer, labels: &[Label], copies: u32, cut: Cut) -> anyhow::Result<String> {
    let mut messages = Vec::new();
    for label in labels {
        messages.push(crate::print::print(renderer, label, copies, cut)?);
        if let Err(e) = history::record_with(library, label, copies, cut) {
            eprintln!("Warnung: Verlauf nicht gespeichert: {e:#}");
        }
    }
    Ok(messages.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cut_and_start_flags_parse_and_default_to_the_old_behaviour() {
        let parse = |args: &[&str]| match Cli::try_parse_from(["openlabelr", "print", "--text", "x"].iter().chain(args)).unwrap().command {
            Some(Cmd::Print { cut, from, copies, .. }) => (cut, from.start, copies),
            _ => unreachable!("print"),
        };
        assert_eq!(parse(&[]), (Cut::Each, None, 1));
        assert_eq!(parse(&["--cut", "end", "--copies", "5", "--start", "21"]), (Cut::End, Some(21), 5));
        assert_eq!(parse(&["--cut", "each", "--start", "-3"]), (Cut::Each, Some(-3), 1));
        assert!(Cli::try_parse_from(["openlabelr", "print", "--text", "x", "--cut", "never"]).is_err());
    }
}

pub fn run(cli: Cli, command: Cmd) -> anyhow::Result<()> {
    let library = Library::open_default();
    let renderer = || Renderer::new(library.image_dir());
    let out = |human: String, machine: serde_json::Value| {
        if cli.json {
            println!("{machine}");
        } else {
            println!("{human}");
        }
    };
    match command {
        Cmd::List => {
            let names = library.list();
            out(names.join("\n"), json!({ "templates": names }));
        }
        Cmd::Print { from, copies, cut, page } => {
            let labels = ops::resolve_pages(&library, &source(from)?, page)?;
            let message = print_and_record(&library, &mut renderer(), &labels, copies, cut)?;
            out(message.clone(), json!({ "result": message }));
        }
        Cmd::Render { from, out: path, page } => {
            let source = source(from)?;
            let label = match page {
                Some(_) => ops::resolve_pages(&library, &source, page)?.into_iter().next().context("keine Seite")?,
                None => ops::resolve(&library, &source)?,
            };
            std::fs::write(&path, renderer().render_print(&label.numbered(0))?.png()?)?;
            out(path.display().to_string(), json!({ "file": path }));
        }
        Cmd::History => {
            let entries = history::recent(&library);
            let human: Vec<String> = entries
                .iter()
                .enumerate()
                .map(|(i, e)| format!("{}. {}  {}×  {}", i + 1, e.printed_at, e.copies, history::title(&e.label)))
                .collect();
            out(human.join("\n"), json!({ "entries": entries }));
        }
        Cmd::Reprint { n } => {
            let entries = history::recent(&library);
            let entry = n
                .checked_sub(1)
                .and_then(|i| entries.get(i))
                .with_context(|| format!("Eintrag {n} gibt es nicht (Verlauf: {} Einträge)", entries.len()))?;
            let message = print_and_record(&library, &mut renderer(), std::slice::from_ref(&entry.label), entry.copies, entry.cut)?;
            out(message.clone(), json!({ "result": message }));
        }
        Cmd::New { name, json_file } => {
            let label: Label = serde_json::from_str(&std::fs::read_to_string(&json_file)?).context("ungültiges Etikett-JSON")?;
            let name = library.save(&name, &label)?;
            out(format!("gespeichert: {name}"), json!({ "template": name }));
        }
        Cmd::Generate { description, media, save, apple, shape } => {
            let m = crate::model::media(&media)?;
            let format = Format {
                orientation: shape.orientation().unwrap_or(Format::standard(m).orientation),
                length: shape.hoehe.map(|mm| crate::edit::to_pt(mm).max(crate::model::MIN_TAPE_PT)),
                flag: shape.fahne.map(|mm| crate::edit::to_pt(mm.clamp(0.0, 40.0)).min(crate::model::MAX_ROD_PT)),
                fold: shape.fold(),
            };
            anyhow::ensure!(shape.fahne.is_none() || m.endless(), "--fahne gibt es nur bei Endlosrollen (29, 62)");
            anyhow::ensure!(shape.hoehe.is_none() || m.endless(), "--hoehe gibt es nur bei Endlosrollen (29, 62)");
            let settings = Settings::load();
            // Without an endpoint the on-device model is the only AI there is.
            let label = if apple || settings.ai_base_url.is_empty() {
                let p = crate::apple::parts(&description)?;
                let first = crate::suggest::from_parts(&p.title, &p.detail, crate::apple::symbol_code(&p.symbol), &media, format).into_iter().next();
                first.context("kein Vorschlag")?.label
            } else {
                crate::ai::generate(&settings, &description, &media, format)?
            };
            if let Some(name) = &save {
                library.save(name, &label)?;
            }
            out(serde_json::to_string_pretty(&label)?, json!({ "label": label, "saved": save }));
        }
        Cmd::Import { files } => {
            anyhow::ensure!(!files.is_empty(), "keine Dateien angegeben");
            let renderer = renderer();
            let mut results = Vec::new();
            let mut failed = 0;
            for file in files {
                match ops::import_lbx(&library, &renderer, &file) {
                    Ok((name, warnings)) => results.push(json!({ "file": file, "template": name, "warnings": warnings })),
                    Err(e) => {
                        failed += 1;
                        results.push(json!({ "file": file, "error": format!("{e:#}") }));
                    }
                }
            }
            let human: Vec<String> = results
                .iter()
                .map(|r| match r.get("error") {
                    Some(e) => format!("FEHLER {}: {e}", r["file"]),
                    None => format!("{} {}", r["template"], r["warnings"]),
                })
                .collect();
            out(human.join("\n"), json!({ "imported": results }));
            anyhow::ensure!(failed == 0, "{failed} Datei(en) nicht importiert");
        }
        Cmd::Config { ai_url, ai_model, ai_key_stdin, library: dir } => {
            let mut s = Settings::load();
            s.ai_base_url = ai_url.unwrap_or(s.ai_base_url);
            s.ai_model = ai_model.unwrap_or(s.ai_model);
            s.library = dir.or(s.library);
            s.save()?;
            if ai_key_stdin {
                let mut key = String::new();
                std::io::stdin().read_line(&mut key)?;
                settings::set_api_key(key.trim())?;
            }
            out(
                format!("KI: {} ({})\nBibliothek: {}", s.ai_base_url, s.ai_model, Library::open_default().dir.display()),
                json!({ "ai_url": s.ai_base_url, "ai_model": s.ai_model, "library": Library::open_default().dir }),
            );
        }
        Cmd::Status => {
            let st = crate::print::status();
            out(
                format!("{}: {}\n{}", st.printer, if st.connected { "verbunden" } else { "nicht gefunden" }, st.queue),
                serde_json::to_value(&st)?,
            );
        }
        Cmd::Mcp { allow_files } => crate::mcp::serve(std::io::stdin().lock(), std::io::stdout().lock(), library, allow_files)?,
    }
    Ok(())
}
