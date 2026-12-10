//! Model Context Protocol over stdio (newline-delimited JSON-RPC 2.0).

use crate::library::{is_plain_name, Library};
use crate::model::{Kind, Label, MEDIA};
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
        if let Kind::Image { file } = &o.kind {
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
    let label_format = "Vollständiges Etikett wie von get_template: {media, orientation, objects:[…]}, Maße in Punkt. Objekte: \
        {type:text, x,y,w,h, text, font, bold, italic, size, auto_fit, align:left|center|right, invert (weiß auf schwarz im Kasten), underline}; \
        {type:rect, x,y,w,h, stroke 0.5–8, radius, style:solid|dashed|dotted|double, fill (schwarze Fläche)}; \
        {type:line, x,y,w,h, stroke 0.5–8, style} (gerade Linie mittig im Kasten, waagerecht wenn w >= h); \
        {type:symbol, font, code, x,y,w,h}; {type:image, file}. Fehlende Eigenschaften nehmen Standardwerte.";
    let source = json!({
        "template": {"type": "string", "description": "Name einer Vorlage"},
        "text": {"type": "string", "description": "Einfaches Textetikett, \\n trennt Zeilen"},
        "file": {"type": "string", "description": "Bild oder PDF aus <Bibliothek>/inbox oder einem freigegebenen Ordner"},
        "label": {"type": "object", "description": label_format},
        "media": {"type": "string", "enum": media},
        "values": {"type": "object", "description": "Platzhalter, z. B. {\"inhalt\":\"Mus\"}", "additionalProperties": {"type": "string"}}
    });
    let mut printing = source.clone();
    printing["copies"] = json!({"type": "integer", "minimum": 1, "maximum": 99});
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
    Ok(Source { template: text("template"), text: text("text"), file, label, media: text("media"), values })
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
            let png = renderer.render(&label)?.png()?;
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
            text(crate::print::print(renderer, &label, u32::try_from(copies).unwrap_or(u32::MAX))?)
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
}
