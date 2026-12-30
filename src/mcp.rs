//! Model Context Protocol over stdio (newline-delimited JSON-RPC 2.0).

use crate::library::{is_plain_name, Library};
use crate::model::{Kind, Label, Orientation, MEDIA};
use crate::ops::{self, Source};
use crate::render::Renderer;
use anyhow::Context;
use base64::Engine;
use serde_json::{json, Value};
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};

/// More copies than this need `confirm: true`.
const CONFIRM_ABOVE: u64 = 20;

/// A label from the client may only use pictures that are already in the library.
fn client_label(value: &Value) -> anyhow::Result<Label> {
    let label: Label = serde_json::from_value(value.clone()).context("label ist ungültig")?;
    for o in &label.objects {
        if let Kind::Image { file, .. } = &o.kind {
            anyhow::ensure!(is_plain_name(file), "Bilder im Etikett müssen aus der Bibliothek stammen");
        }
    }
    Ok(label)
}

/// `file` must lie in `<library>/inbox` or a folder the user allowed at start.
/// Symlinks are resolved first, so a link cannot lead outside.
fn allowed_file(file: &str, folders: &[PathBuf]) -> anyhow::Result<String> {
    let denied = || {
        let list: Vec<_> = folders.iter().map(|f| f.display().to_string()).collect();
        anyhow::anyhow!("Datei nicht freigegeben. Erlaubte Ordner: {} (weitere: mcp --allow-files <Ordner>)", list.join(", "))
    };
    let real = Path::new(file).canonicalize().map_err(|_| denied())?;
    let inside = folders.iter().filter_map(|f| f.canonicalize().ok()).any(|f| real.starts_with(f));
    if !inside {
        return Err(denied());
    }
    Ok(real.to_string_lossy().into_owned())
}

fn tools() -> Value {
    let media: Vec<_> = MEDIA.iter().map(|m| m.id).collect();
    let label_format = "Vollständiges Etikett wie von get_template: {media, orientation: landscape|portrait (auf Endlosrolle ist portrait ein Streifen quer über die Rolle), length (nur Endlosrolle: Höhe des Streifens bzw. Länge des Bandes in Punkt; fehlt = nach Inhalt), flag (nur Endlosrolle: Fahne – Stabdicke in Punkt; das Etikett wird zweimal gedruckt, um den Stab gefaltet und zusammengeklebt, objects beschreiben eine Hälfte) mit fold: vertical (Standard, Hälften nebeneinander) | horizontal (übereinander), numbering:{start,step,digits} (für {nr}), objects:[…]}, Maße in Punkt, Koordinaten wie das Etikett gelesen wird. Platzhalter in text und data: {datum}, {datum+30}, {datum-7}, {zeit}, {jahr}, {monat}, {kw}, {nr} (laufende Nummer, je Kopie eine andere), sonst Eingabefelder. Objekte: \
        {type:text, x,y,w,h, text, font, bold, italic, size, auto_fit, align:left|center|right, invert (weiß auf schwarz im Kasten), underline, valign:top|middle|bottom, line_spacing 0.7–2, spacing -1–10 pt}; \
        {type:rect, x,y,w,h, stroke 0.5–8, radius, style:solid|dashed|dotted|double, fill (schwarze Fläche), shape:rect|ellipse}; \
        {type:line, x,y,w,h, stroke 0.5–8, style} (gerade Linie mittig im Kasten, waagerecht wenn w >= h); \
        {type:code, x,y,w,h, data, symbology:qr|code128|ean13} (QR-Code oder Strichcode in ganzen Druckpunkten, Ruhezone im Kasten, kein Klartext; data nimmt Platzhalter; EAN-13 12 oder 13 Ziffern); \
        {type:symbol, font, code, x,y,w,h}; {type:image, file, mode:auto|line|photo, invert}. Spätere Objekte liegen über früheren. Fehlende Eigenschaften nehmen Standardwerte.";
    let source = json!({
        "template": {"type": "string", "description": "Name einer Vorlage"},
        "text": {"type": "string", "description": "Einfaches Textetikett, \\n trennt Zeilen"},
        "file": {"type": "string", "description": "Bild oder PDF aus <Bibliothek>/inbox oder einem freigegebenen Ordner"},
        "label": {"type": "object", "description": label_format},
        "media": {"type": "string", "enum": media},
        "orientation": {"type": "string", "enum": ["portrait", "landscape"], "description": "Nur mit text. Endlosrolle: portrait (Standard) = Streifen, Text quer über die Rolle, landscape = Band, Text längs der Rolle. Gestanzt: landscape (Standard) quer, portrait hochkant."},
        "height_mm": {"type": "number", "description": "Nur mit text auf Endlosrolle: Höhe des Streifens bzw. Länge des Bandes in mm (mindestens 12,7); ohne Angabe passend zum Text, ein Streifen mit einer Zeile ist 15 mm hoch."},
        "flag_mm": {"type": "number", "description": "Nur Endlosrolle: als Fahne drucken – das Etikett zweimal hintereinander mit leerem Band für einen Stab dieser Dicke in mm (0–40, üblich 6) dazwischen; um den Stab gefaltet und zusammengeklebt ist es von beiden Seiten gleich lesbar. Geht mit template, text, file und label."},
        "flag_fold": {"type": "string", "enum": ["vertical", "horizontal"], "description": "Nur mit flag_mm. vertical (Standard): Hälften nebeneinander, Faltkante senkrecht, Stab steht – ein Streifen wird dafür in der Mitte geteilt und braucht kein Band mehr. horizontal: Hälften übereinander, Faltkante waagerecht, Stab liegt, die zweite Hälfte steht kopf."},
        "values": {"type": "object", "description": "Platzhalter, z. B. {\"inhalt\":\"Mus\"}", "additionalProperties": {"type": "string"}},
        "start": {"type": "integer", "description": "Erste Nummer für {nr} (jede Kopie zählt um den Schritt der Vorlage weiter)"}
    });
    let mut printing = source.clone();
    printing["copies"] = json!({"type": "integer", "minimum": 1, "maximum": 99});
    printing["cut"] = json!({"type": "string", "enum": ["each", "end"], "description": "Schneiden bei mehreren Stück: each = nach jedem Etikett (Standard), end = erst am Ende"});
    printing["confirm"] = json!({"type": "boolean", "description": "Nötig ab 21 Stück; nur nach Zustimmung des Nutzers setzen"});
    let object = |properties: Value, required: Value| json!({"type": "object", "properties": properties, "required": required});
    json!([
        {"name": "list_templates", "description": "Etikettvorlagen auflisten", "inputSchema": object(json!({}), json!([]))},
        {"name": "get_template", "description": "Vorlage als JSON mit ihren Platzhalterfeldern", "inputSchema": object(json!({"name": {"type": "string"}}), json!(["name"]))},
        {"name": "save_template", "description": "Etikett als Vorlage speichern (überschreibt gleichen Namen). Maße in Punkt, wie bei get_template.",
         "inputSchema": object(json!({"name": {"type": "string"}, "label": {"type": "object", "description": label_format}}), json!(["name", "label"]))},
        {"name": "render_preview", "description": "Vorschau als PNG, genau wie gedruckt. Genau eines von template, text, file, label.", "inputSchema": object(source, json!([]))},
        {"name": "print_label", "description": "Etikett auf dem Brother QL-700 drucken. Verbraucht echte Etiketten.", "inputSchema": object(printing, json!([]))},
        {"name": "printer_status", "description": "Ist der Drucker verbunden?", "inputSchema": object(json!({}), json!([]))},
    ])
}

fn source(args: &Value, folders: &[PathBuf]) -> anyhow::Result<Source> {
    let text = |key: &str| args[key].as_str().map(str::to_string);
    let label = match &args["label"] {
        Value::Null => None,
        v => Some(client_label(v)?),
    };
    let values = match &args["values"] {
        Value::Null => Default::default(),
        v => serde_json::from_value(v.clone()).context("values müssen Texte sein")?,
    };
    let file = text("file").map(|f| allowed_file(&f, folders)).transpose()?;
    let start = match &args["start"] {
        Value::Null => None,
        v => Some(v.as_i64().context("start muss eine ganze Zahl sein")?),
    };
    let orientation = match args["orientation"].as_str() {
        None => None,
        Some("portrait") => Some(Orientation::Portrait),
        Some("landscape") => Some(Orientation::Landscape),
        Some(other) => anyhow::bail!("orientation „{other}“ unbekannt (portrait oder landscape)"),
    };
    let height_mm = match &args["height_mm"] {
        Value::Null => None,
        v => Some(v.as_f64().context("height_mm muss eine Zahl sein")? as f32),
    };
    let flag_mm = match &args["flag_mm"] {
        Value::Null => None,
        v => Some(v.as_f64().context("flag_mm muss eine Zahl sein")? as f32),
    };
    let flag_fold = match args["flag_fold"].as_str() {
        None | Some("vertical") => crate::model::Fold::Vertical,
        Some("horizontal") => crate::model::Fold::Horizontal,
        Some(other) => anyhow::bail!("flag_fold „{other}“ unbekannt (vertical oder horizontal)"),
    };
    Ok(Source { template: text("template"), text: text("text"), file, label, media: text("media"), values, start, orientation, height_mm, flag_mm, flag_fold })
}

fn call(library: &Library, folders: &[PathBuf], renderer: &mut Renderer, name: &str, args: &Value) -> anyhow::Result<Value> {
    let text = |s: String| Ok(json!([{"type": "text", "text": s}]));
    let template = || args["name"].as_str().context("name fehlt");
    match name {
        "list_templates" => text(serde_json::to_string(&library.list())?),
        "get_template" => {
            let label = library.load(template()?)?;
            text(json!({"fields": label.fields(), "label": label}).to_string())
        }
        "save_template" => {
            let label = client_label(&args["label"])?;
            text(format!("gespeichert: {}", library.save(template()?, &label)?))
        }
        "render_preview" => {
            let label = ops::resolve(library, &source(args, folders)?)?;
            let png = renderer.render_print(&label.numbered(0))?.png()?;
            Ok(json!([{"type": "image", "mimeType": "image/png", "data": base64::engine::general_purpose::STANDARD.encode(png)}]))
        }
        "print_label" => {
            let copies = match &args["copies"] {
                Value::Null => 1,
                v => v.as_u64().context("copies muss eine Zahl sein")?,
            };
            anyhow::ensure!(
                copies <= CONFIRM_ABOVE || args["confirm"] == true,
                "{copies} Etiketten: bitte beim Nutzer nachfragen und dann confirm=true setzen"
            );
            let label = ops::resolve(library, &source(args, folders)?)?;
            let cut = match args["cut"].as_str() {
                None | Some("each") => crate::print::Cut::Each,
                Some("end") => crate::print::Cut::End,
                Some(other) => anyhow::bail!("cut muss each oder end sein, nicht „{other}“"),
            };
            text(crate::print::print(renderer, &label, u32::try_from(copies).unwrap_or(u32::MAX), cut)?)
        }
        "printer_status" => text(serde_json::to_string(&crate::print::status())?),
        other => anyhow::bail!("unbekanntes Werkzeug: {other}"),
    }
}

pub fn serve(input: impl BufRead, mut output: impl Write, library: Library, mut folders: Vec<PathBuf>) -> anyhow::Result<()> {
    folders.push(library.dir.join("inbox"));
    let mut renderer = Renderer::new(library.image_dir());
    for line in input.lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let reply = match serde_json::from_str::<Value>(&line) {
            Err(_) => Some(json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32700, "message": "parse error"}})),
            Ok(request) => handle(&library, &folders, &mut renderer, &request),
        };
        if let Some(reply) = reply {
            writeln!(output, "{reply}")?;
            output.flush()?;
        }
    }
    Ok(())
}

/// `None` for notifications, which get no answer.
fn handle(library: &Library, folders: &[PathBuf], renderer: &mut Renderer, request: &Value) -> Option<Value> {
    let id = request.get("id")?.clone();
    let method = request["method"].as_str().unwrap_or("");
    let result = match method {
        "initialize" => json!({
            "protocolVersion": request["params"]["protocolVersion"].as_str().unwrap_or("2025-06-18"),
            "capabilities": {"tools": {}},
            "serverInfo": {"name": "openlabelr", "version": env!("CARGO_PKG_VERSION")}
        }),
        "ping" => json!({}),
        "tools/list" => json!({"tools": tools()}),
        "tools/call" => {
            let params = &request["params"];
            match call(library, folders, renderer, params["name"].as_str().unwrap_or(""), &params["arguments"]) {
                Ok(content) => json!({"content": content}),
                Err(e) => json!({"content": [{"type": "text", "text": format!("{e:#}")}], "isError": true}),
            }
        }
        _ => return Some(json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32601, "message": "method not found"}})),
    };
    Some(json!({"jsonrpc": "2.0", "id": id, "result": result}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_only_from_approved_folders() {
        let root = std::env::temp_dir().join(format!("ol-allow-{}", std::process::id()));
        let (ok, secret) = (root.join("ok"), root.join("secret"));
        std::fs::create_dir_all(&ok).unwrap();
        std::fs::create_dir_all(&secret).unwrap();
        std::fs::write(ok.join("a.png"), "x").unwrap();
        std::fs::write(secret.join("b.png"), "x").unwrap();
        std::os::unix::fs::symlink(secret.join("b.png"), ok.join("link.png")).unwrap();
        let folders = [ok.clone()];
        let path = |p: PathBuf| p.to_string_lossy().into_owned();
        assert!(allowed_file(&path(ok.join("a.png")), &folders).is_ok());
        for bad in [secret.join("b.png"), ok.join("../secret/b.png"), ok.join("link.png")] {
            assert!(allowed_file(&path(bad), &folders).is_err());
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn client_labels_cannot_name_foreign_files() {
        let label = json!({"media":"29x90","objects":[{"type":"image","x":0,"y":0,"w":9,"h":9,"file":"/etc/hosts"}]});
        assert!(client_label(&label).is_err());
    }

    #[test]
    fn handshake_preview_and_copy_guard() {
        let input = [
            json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}),
            json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
            json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}),
            json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"render_preview","arguments":{"text":"Mus"}}}),
            json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"print_label","arguments":{"text":"Mus","copies":50}}}),
        ]
        .map(|v| v.to_string())
        .join("\n");
        let mut out = Vec::new();
        serve(input.as_bytes(), &mut out, Library::new(std::env::temp_dir().join("ol-mcp")), Vec::new()).unwrap();
        let replies: Vec<Value> = String::from_utf8(out).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        assert_eq!(replies.len(), 4);
        assert_eq!(replies[1]["result"]["tools"].as_array().unwrap().len(), 6);
        assert_eq!(replies[2]["result"]["content"][0]["type"], "image");
        assert_eq!(replies[3]["result"]["isError"], true);
    }

    #[test]
    fn print_label_offers_cut_and_rejects_unknown_values() {
        let tools = tools();
        let print = tools.as_array().unwrap().iter().find(|t| t["name"] == "print_label").unwrap();
        assert_eq!(print["inputSchema"]["properties"]["cut"]["enum"], json!(["each", "end"]));
        assert!(print["inputSchema"]["properties"]["start"].is_object());
        assert!(tools.as_array().unwrap().iter().find(|t| t["name"] == "render_preview").unwrap()["inputSchema"]["properties"]["cut"].is_null());
        let lib = Library::new(std::env::temp_dir().join("ol-mcp-cut"));
        let mut renderer = Renderer::new(lib.image_dir());
        let err = call(&lib, &[], &mut renderer, "print_label", &json!({"text": "Mus", "copies": 2, "cut": "sometimes"})).unwrap_err();
        assert!(err.to_string().contains("each oder end"), "{err}");
    }
}
