//! Create a label from a description through an OpenAI-compatible endpoint.
//! This module only builds labels; it never prints.

use crate::model::{media, Kind, Label, MEDIA};
use crate::settings::{api_key, Settings};
use anyhow::Context;
use serde_json::{json, Value};
use std::time::Duration;

fn system_prompt(media_id: &str) -> anyhow::Result<String> {
    let m = media(media_id)?;
    let long = m.long().map(|l| format!("{l:.1}")).unwrap_or_else(|| "frei (Endlosrolle, Textfeld z. B. 200)".into());
    let ids: Vec<_> = MEDIA.iter().map(|m| m.id).collect();
    Ok(format!(
        r#"Du gestaltest Etiketten für einen Schwarzweiß-Thermodrucker. Antworte NUR mit einem JSON-Objekt:
{{"media":"{media_id}","orientation":"landscape","objects":[
 {{"type":"text","x":0,"y":0,"w":200,"h":40,"text":"…","font":"Helvetica","bold":true,"italic":false,"size":24,"auto_fit":true,"align":"center"}},
 {{"type":"rect","x":0,"y":0,"w":200,"h":70,"stroke":1.5,"radius":4}}
]}}
Maße in Punkt (1/72 Zoll). Bedruckbare Fläche im Querformat: Breite {long}, Höhe {cross:.1}.
Alles muss innerhalb dieser Fläche liegen. Mit auto_fit füllt der Text seinen Kasten; \n trennt Zeilen.
Platzhalter {{datum}} steht für das heutige Datum. Erlaubte media: {ids}. Keine Bilder.
Nimm media {media_id}, außer die Beschreibung verlangt ein anderes."#,
        cross = m.cross(),
        ids = ids.join(", "),
    ))
}

/// Accept the model's answer only if it is a safe, valid label.
pub fn parse_reply(reply: &str) -> anyhow::Result<Label> {
    let start = reply.find('{').context("Antwort enthält kein JSON")?;
    let end = reply.rfind('}').filter(|e| *e > start).context("Antwort enthält kein JSON")?;
    let label: Label = serde_json::from_str(&reply[start..=end]).context("JSON passt nicht zum Etikettformat")?;
    label.validate()?;
    // A model must not be able to pull local files onto a label.
    anyhow::ensure!(!label.objects.iter().any(|o| matches!(o.kind, Kind::Image { .. })), "Bilder sind nicht erlaubt");
    Ok(label)
}

/// All symbols as "code name" so the model can pick fitting ones.
fn symbol_list() -> String {
    let all: Vec<_> = crate::symbols::SYMBOLS.iter().map(|(code, words)| format!("{code} {}", words.split(' ').next().unwrap_or(""))).collect();
    format!(
        "Symbole als Objekt {{\"type\":\"symbol\",\"font\":\"{}\",\"code\":…,\"x\":…,\"y\":…,\"w\":…,\"h\":…}}. Codes: {}",
        crate::symbols::FONT,
        all.join(", ")
    )
}

/// Valid labels from an answer of the form `{"labels":[…]}`.
pub fn parse_variants(reply: &str) -> anyhow::Result<Vec<Label>> {
    let start = reply.find('{').context("Antwort enthält kein JSON")?;
    let end = reply.rfind('}').filter(|e| *e > start).context("Antwort enthält kein JSON")?;
    let value: Value = serde_json::from_str(&reply[start..=end]).context("Antwort ist kein JSON")?;
    let list = value["labels"].as_array().context("Antwort ohne labels")?;
    let labels: Vec<Label> = list.iter().filter_map(|v| parse_reply(&v.to_string()).ok()).collect();
    anyhow::ensure!(!labels.is_empty(), "kein brauchbarer Vorschlag");
    Ok(labels)
}

/// Up to three differently designed labels for one description.
pub fn variants(settings: &Settings, description: &str, media_id: &str) -> anyhow::Result<Vec<Label>> {
    ensure_configured(settings)?;
    let system = format!(
        "{}\n{}\nLiefere DREI deutlich verschiedene Entwürfe als {{\"labels\":[…,…,…]}}.",
        system_prompt(media_id)?,
        symbol_list()
    );
    let messages = [json!({"role": "system", "content": system}), json!({"role": "user", "content": description})];
    parse_variants(&chat(settings, &messages)?)
}

/// Change an existing label as asked ("größer", "mit Rahmen"). Pictures stay.
pub fn refine(settings: &Settings, label: &Label, instruction: &str) -> anyhow::Result<Label> {
    ensure_configured(settings)?;
    let (pictures, rest): (Vec<_>, Vec<_>) = label.objects.iter().cloned().partition(|o| matches!(o.kind, Kind::Image { .. }));
    let without = Label { objects: rest, ..label.clone() };
    let system = format!("{}\n{}\nÄndere das gegebene Etikett wie gewünscht, sonst nichts.", system_prompt(&label.media)?, symbol_list());
    let user = format!("Etikett: {}\nÄnderung: {instruction}", serde_json::to_string(&without)?);
    let messages = [json!({"role": "system", "content": system}), json!({"role": "user", "content": user})];
    let mut result = parse_reply(&chat(settings, &messages)?)?;
    result.objects.splice(0..0, pictures);
    Ok(result)
}

fn ensure_configured(settings: &Settings) -> anyhow::Result<()> {
    anyhow::ensure!(
        !settings.ai_base_url.is_empty() && !settings.ai_model.is_empty(),
        "Bitte zuerst Basis-URL und Modell für die KI einstellen"
    );
    Ok(())
}

fn chat(settings: &Settings, messages: &[Value]) -> anyhow::Result<String> {
    let url = format!("{}/chat/completions", settings.ai_base_url.trim_end_matches('/'));
    let agent = ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(120))).http_status_as_error(false).build().new_agent();
    let mut request = agent.post(&url);
    if let Some(key) = api_key() {
        request = request.header("Authorization", &format!("Bearer {key}"));
    }
    let mut response = request
        .send_json(json!({ "model": settings.ai_model, "messages": messages }))
        .with_context(|| format!("KI-Endpunkt nicht erreichbar: {url}"))?;
    let status = response.status();
    let body = response.body_mut().read_to_string()?;
    anyhow::ensure!(status.is_success(), "KI-Endpunkt meldet {status}: {}", body.chars().take(300).collect::<String>());
    let value: Value = serde_json::from_str(&body).context("KI-Antwort ist kein JSON")?;
    value["choices"][0]["message"]["content"].as_str().map(str::to_string).context("KI-Antwort ohne Inhalt")
}

pub fn generate(settings: &Settings, description: &str, media_id: &str) -> anyhow::Result<Label> {
    ensure_configured(settings)?;
    let mut messages = vec![
        json!({"role": "system", "content": system_prompt(media_id)?}),
        json!({"role": "user", "content": description}),
    ];
    let reply = chat(settings, &messages)?;
    match parse_reply(&reply) {
        Ok(label) => Ok(label),
        Err(error) => {
            messages.push(json!({"role": "assistant", "content": reply}));
            messages.push(json!({"role": "user", "content": format!("Ungültig: {error:#}. Antworte nur mit korrigiertem JSON.")}));
            parse_reply(&chat(settings, &messages)?)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reply_with_code_fence_is_accepted() {
        let r = "```json\n{\"media\":\"62\",\"objects\":[{\"type\":\"text\",\"x\":0,\"y\":0,\"w\":10,\"h\":10,\"text\":\"a\"}]}\n```";
        assert_eq!(parse_reply(r).unwrap().media, "62");
    }

    #[test]
    fn images_and_unknown_media_are_rejected() {
        assert!(parse_reply(r#"{"media":"62","objects":[{"type":"image","x":0,"y":0,"w":9,"h":9,"file":"/etc/passwd"}]}"#).is_err());
        assert!(parse_reply(r#"{"media":"a4","objects":[]}"#).is_err());
        assert!(parse_reply("nein").is_err());
    }

    #[test]
    fn variants_keep_only_valid_labels() {
        let good = r#"{"media":"62","objects":[{"type":"text","x":0,"y":0,"w":9,"h":9,"text":"a"}]}"#;
        let bad = r#"{"media":"a4","objects":[]}"#;
        assert_eq!(parse_variants(&format!("{{\"labels\":[{good},{bad}]}}")).unwrap().len(), 1);
        assert!(parse_variants(r#"{"labels":[]}"#).is_err());
    }

    /// Against a real server: OPENLABELR_LIVE_URL=… OPENLABELR_LIVE_MODEL=… cargo test live -- --ignored --nocapture
    #[test]
    #[ignore]
    fn live_variants_and_refine() {
        let var = |name| std::env::var(name).expect(name);
        let settings = Settings { ai_base_url: var("OPENLABELR_LIVE_URL"), ai_model: var("OPENLABELR_LIVE_MODEL"), ..Default::default() };
        let all = variants(&settings, "Erdbeermarmelade, heute eingekocht", "29x90").unwrap();
        let changed = refine(&settings, &all[0], "mit Rahmen und Erdbeer-Symbol").unwrap();
        println!("{}", serde_json::to_string(&(all, changed)).unwrap());
    }

    #[test]
    fn talks_to_an_openai_compatible_server() {
        use std::io::{BufRead, BufReader, Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            // First answer is garbage, the retry gets a label.
            for content in ["oops", r#"{"media":"29x90","objects":[{"type":"text","x":0,"y":0,"w":10,"h":10,"text":"Mus"}]}"#] {
                let (mut stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut length = 0;
                loop {
                    let mut line = String::new();
                    reader.read_line(&mut line).unwrap();
                    if let Some(v) = line.to_lowercase().strip_prefix("content-length:") {
                        length = v.trim().parse().unwrap();
                    }
                    if line == "\r\n" {
                        break;
                    }
                }
                reader.read_exact(&mut vec![0; length]).unwrap();
                let body = json!({"choices":[{"message":{"content":content}}]}).to_string();
                write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
            }
        });
        let settings = Settings { ai_base_url: format!("http://127.0.0.1:{port}/v1"), ai_model: "m".into(), ..Default::default() };
        assert_eq!(generate(&settings, "Mus", "29x90").unwrap().media, "29x90");
        server.join().unwrap();
    }
}
