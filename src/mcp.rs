//! Model Context Protocol over stdio (newline-delimited JSON-RPC 2.0).

use crate::library::Library;
use crate::model::{Label, MEDIA};
use crate::ops::{self, Source};
use crate::render::Renderer;
use anyhow::Context;
use base64::Engine;
use serde_json::{json, Value};
use std::io::{BufRead, Write};

/// More copies than this need `confirm: true`.
const CONFIRM_ABOVE: u64 = 20;

fn tools() -> Value {
    let media: Vec<_> = MEDIA.iter().map(|m| m.id).collect();
    let source = json!({
        "template": {"type": "string", "description": "Name einer Vorlage"},
        "text": {"type": "string", "description": "Einfaches Textetikett, \\n trennt Zeilen"},
        "file": {"type": "string", "description": "Absoluter Pfad zu Bild oder PDF"},
        "label": {"type": "object", "description": "Vollständiges Etikett wie von get_template"},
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
         "inputSchema": object(json!({"name": {"type": "string"}, "label": {"type": "object"}}), json!(["name", "label"]))},
        {"name": "render_preview", "description": "Vorschau als PNG, genau wie gedruckt. Genau eines von template, text, file, label.", "inputSchema": object(source, json!([]))},
        {"name": "print_label", "description": "Etikett auf dem Brother QL-700 drucken. Verbraucht echte Etiketten.", "inputSchema": object(printing, json!([]))},
        {"name": "printer_status", "description": "Ist der Drucker verbunden?", "inputSchema": object(json!({}), json!([]))},
    ])
}

fn source(args: &Value) -> anyhow::Result<Source> {
    let text = |key: &str| args[key].as_str().map(str::to_string);
    let label = match &args["label"] {
        Value::Null => None,
        v => Some(serde_json::from_value::<Label>(v.clone()).context("label ist ungültig")?),
    };
    let values = match &args["values"] {
        Value::Null => Default::default(),
        v => serde_json::from_value(v.clone()).context("values müssen Texte sein")?,
    };
    Ok(Source { template: text("template"), text: text("text"), file: text("file"), label, media: text("media"), values })
}

fn call(library: &Library, renderer: &mut Renderer, name: &str, args: &Value) -> anyhow::Result<Value> {
    let text = |s: String| Ok(json!([{"type": "text", "text": s}]));
    let template = || args["name"].as_str().context("name fehlt");
    match name {
        "list_templates" => text(serde_json::to_string(&library.list())?),
        "get_template" => {
            let label = library.load(template()?)?;
            text(json!({"fields": label.fields(), "label": label}).to_string())
        }
        "save_template" => {
            let label: Label = serde_json::from_value(args["label"].clone()).context("label ist ungültig")?;
            text(format!("gespeichert: {}", library.save(template()?, &label)?))
        }
        "render_preview" => {
            let label = ops::resolve(library, &source(args)?)?;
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
            let label = ops::resolve(library, &source(args)?)?;
            text(crate::print::print(renderer, &label, u32::try_from(copies).unwrap_or(u32::MAX))?)
        }
        "printer_status" => text(serde_json::to_string(&crate::print::status())?),
        other => anyhow::bail!("unbekanntes Werkzeug: {other}"),
    }
}

pub fn serve(input: impl BufRead, mut output: impl Write, library: Library) -> anyhow::Result<()> {
    let mut renderer = Renderer::new(library.image_dir());
    for line in input.lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let reply = match serde_json::from_str::<Value>(&line) {
            Err(_) => Some(json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32700, "message": "parse error"}})),
            Ok(request) => handle(&library, &mut renderer, &request),
        };
        if let Some(reply) = reply {
            writeln!(output, "{reply}")?;
            output.flush()?;
        }
    }
    Ok(())
}

/// `None` for notifications, which get no answer.
fn handle(library: &Library, renderer: &mut Renderer, request: &Value) -> Option<Value> {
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
            match call(library, renderer, params["name"].as_str().unwrap_or(""), &params["arguments"]) {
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
        serve(input.as_bytes(), &mut out, Library::new(std::env::temp_dir().join("ol-mcp"))).unwrap();
        let replies: Vec<Value> = String::from_utf8(out).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        assert_eq!(replies.len(), 4);
        assert_eq!(replies[1]["result"]["tools"].as_array().unwrap().len(), 6);
        assert_eq!(replies[2]["result"]["content"][0]["type"], "image");
        assert_eq!(replies[3]["result"]["isError"], true);
    }
}
