//! Create a label from a description through an OpenAI-compatible endpoint.
//! This module only builds labels; it never prints.

use crate::model::{media, Format, Kind, Label, Orientation, MEDIA};
use crate::settings::{api_key, Settings};
use anyhow::Context;
use serde_json::{json, Value};
use std::time::Duration;

const PROMPT: &str = r#"Du gestaltest Etiketten für einen Schwarzweiß-Thermodrucker (300 dpi). Antworte NUR mit JSON, ohne Erklärung.

Format eines Etiketts:
{"media":"$MEDIA","orientation":"$ORI"$LENGTH,"objects":[
 {"type":"text","x":6,"y":4,"w":$TW,"h":$TH,"text":"Titel","font":"Helvetica","bold":true,"italic":false,"auto_fit":true,"align":"center"},
 {"type":"text","x":6,"y":$SY,"w":$TW,"h":$SH,"text":"Zusatz","bold":false,"auto_fit":true,"align":"center"}
]}
Maße in Punkt (1/72 Zoll), Ursprung oben links. Bedruckbare Fläche, so wie das Etikett gelesen wird: Breite $LONG, Höhe $CROSS.$ENDLESS
Mit auto_fit füllt der Text seinen Kasten; ein größerer Kasten bedeutet größere Schrift. \n trennt Zeilen.
Erlaubte media: $IDS. Nimm $MEDIA mit orientation $ORI und dieser Fläche; der Nutzer hat das Format gewählt, du änderst es nicht.

Weitere Objekte und Eigenschaften (alles außer type, x, y, w, h ist optional):
- text: "invert":true = weiße Schrift auf schwarzem Kasten (Kasten = x,y,w,h); "underline":true = unterstrichen; "valign":"top"|"middle"|"bottom" (Textblock im Kasten, Standard middle); "line_spacing" 0.7–2 (Standard 1); "spacing" -1–10 pt Zeichenabstand (Standard 0); "align":"left"|"center"|"right"; "bold", "italic".
- rect (Rahmen): {"type":"rect","x":1,"y":1,"w":…,"h":…,"stroke":2,"radius":6,"style":"solid","fill":false}. stroke 0.5–8 pt Strichstärke; radius Eckenradius, 0 = eckig; style "solid"|"dashed"|"dotted"|"double" (double ist dreimal so dick wie stroke); fill:true = schwarze Fläche; "shape":"rect"|"ellipse" (Kreis: w = h; ohne radius).
- line: {"type":"line","x":4,"y":40,"w":$TW,"h":4,"stroke":1.5,"style":"solid"} gerade Linie mittig im Kasten, waagerecht wenn w >= h, sonst senkrecht; style wie bei rect.
- code: {"type":"code","x":6,"y":4,"w":56,"h":56,"data":"https://…","symbology":"qr"}: "qr" (Standard, Kasten quadratisch 45–65), "code128" (ASCII) oder "ean13" (12/13 Ziffern, etwa w 140, h 40). Kein Klartext: Zahl als eigenes Text-Objekt daneben. data nur aus der Beschreibung.
Änderungswünsche: „Rahmen dicker/dünner“ = stroke ändern; „gestrichelt“/„gepunktet“/„doppelter Rahmen“ = style des rect; „Kreis“/„oval“/„Rahmen als Ellipse“ = shape ellipse; „Punkt“ = ellipse, fill true, w = h = 6; „runde Ecken“ = radius 6, „eckig“ = radius 0; „Rahmen weg“ = rect entfernen; „weiß auf schwarz“ = ein einziger Text mit allen Zeilen (\n), invert:true, Kasten über die ganze Fläche, kein Rahmen; „schwarzer Balken oben“ = Titel mit invert:true in voller Breite oben, Zusatz darunter; „unterstreichen“ = underline:true; „Text nach oben/unten“ = valign top/bottom; „mehr Zeilenabstand“ = line_spacing 1.4; „gesperrt“ = spacing 2; „Linie zwischen Titel und Zusatz“ = line-Objekt dazwischen, Kästen so verschieben, dass nichts überlappt.
QR-Code mit Link = code mit data = Link, Text daneben; „WLAN-QR-Code“ = data "WIFI:T:WPA;S:<Name>;P:<Passwort>;;" nur mit genannten Angaben; „Strichcode 4012345678901“ = ean13 (sonst code128).

Regeln:
- Nur Angaben aus der Beschreibung. Nichts erfinden (keine Mengen, Daten, Haltbarkeiten, Warnungen), nichts Wichtiges weglassen.
- Zahlen immer als Ziffern, auch wenn die Beschreibung sie ausschreibt: „sechs Flaschen“ → „6 Flaschen“, „dritter Mai“ → „3. Mai“, „zwanzig sechsundzwanzig“ → „2026“, „drei Komma fünf“ → „3,5“. „ein/eine“ als Artikel bleibt Wort. Einheiten nur abkürzen, wenn die Beschreibung es tut.
- Wörter wie „Etikett“, „Schild“ oder „Warnschild“ beschreiben die Art und werden nicht gedruckt.
- Platzhalter: „heute“ → {datum}, „morgen“ → {datum+1}, „in 3 Tagen“ → {datum+3}, „haltbar bis in einem Jahr“ → „haltbar bis {datum+365}“; {zeit} = Uhrzeit, {jahr}, {monat}, {kw}; „durchnummerieren“ → {nr} (zählt je Etikett hoch; optional am Etikett "numbering":{"start":1,"step":1,"digits":3}). Sonst kein Datum, keine Nummer.
- Zusammengesetzte Wörter nicht trennen. Deutsche Rechtschreibung.
- Der Titel ist deutlich am größten; höchstens drei Textgrößen; Kästen mindestens 14 hoch.
- Kästen und Symbole überlappen einander nicht und halten 4 Punkt Abstand; in einem Rahmen mindestens 8 Punkt vom Rand (doppelt: 12).
- Spätere Objekte liegen über früheren (Flächen zuerst, Text danach).
- Rahmen und Linien mindestens 1,5 stark. Keine Linien durch Text. Keine Bilder, kein Grau."#;

/// The canvas (width, height as read) the format gives to a text.
fn canvas_of(media_id: &str, format: Format, text: &str) -> anyhow::Result<(f32, f32)> {
    Ok(crate::suggest::canvas_for(media(media_id)?, format, text))
}

/// The format with the canvas length made concrete on endless tape, as the model must know it.
fn resolved(media_id: &str, format: Format, text: &str) -> anyhow::Result<Format> {
    let m = media(media_id)?;
    let (w, h) = canvas_of(media_id, format, text)?;
    Ok(Format { length: m.endless().then_some(if format.orientation == Orientation::Portrait { h } else { w }), ..format })
}

fn system_prompt(media_id: &str, format: Format, text: &str) -> anyhow::Result<String> {
    let m = media(media_id)?;
    let ids: Vec<_> = MEDIA.iter().map(|m| m.id).collect();
    let (cw, ch) = canvas_of(media_id, format, text)?;
    let ori = if format.orientation == Orientation::Portrait { "portrait" } else { "landscape" };
    let length = if m.endless() { format!(",\"length\":{}", if format.orientation == Orientation::Portrait { ch } else { cw }.round()) } else { String::new() };
    let endless = match (m.endless(), format.orientation) {
        (false, _) => String::new(),
        (true, Orientation::Portrait) => " Endlosrolle: ein flacher Streifen quer zur Rolle, der Text läuft über die Breite; eine Zeile Titel, höchstens eine kleine Zeile Zusatz.".into(),
        (true, Orientation::Landscape) => " Endlosrolle: ein langes Band, der Text läuft längs der Rolle.".into(),
    };
    Ok(PROMPT
        .replace("$MEDIA", media_id)
        .replace("$ORI", ori)
        .replace("$LENGTH", &length)
        .replace("$ENDLESS", &endless)
        .replace("$TW", &format!("{:.0}", cw - 12.0))
        .replace("$TH", &format!("{:.0}", ch * 0.58))
        .replace("$SY", &format!("{:.0}", ch * 0.66))
        .replace("$SH", &format!("{:.0}", ch * 0.28))
        .replace("$LONG", &format!("{cw:.1}"))
        .replace("$CROSS", &format!("{ch:.1}"))
        .replace("$IDS", &ids.join(", ")))
}

/// Whatever the model answered, the label gets the chosen medium, orientation and length.
fn conform(mut label: Label, media_id: &str, format: Format) -> Label {
    if label.media == media_id {
        label.orientation = format.orientation;
        label.length = format.length;
        label.flag = format.flag;
        label.fold = format.fold;
    }
    label
}

/// Built-in layouts as few-shot examples; one line each, in the media's own measures.
fn examples(media_id: &str, format: Format) -> String {
    let round = |v: f32| (v * 10.0).round() / 10.0;
    let mut out = String::from("Beispiele für gute Gestaltung (nur die Form, die Texte nie übernehmen):\n");
    for (name, title, detail) in [
        ("Banner", "Zucker", "Vorrat, {datum}"),
        ("Mit Linie", "Schrauben M6", "Werkstatt, Regal 2"),
        ("Doppelrahmen", "Keller", "Hobbyraum"),
        ("Invertiert", "Vorsicht", "heiß"),
    ] {
        let Some(mut label) = crate::suggest::layout(media_id, format, name, title, detail, None) else { continue };
        for o in &mut label.objects {
            (o.x, o.y, o.w, o.h) = (round(o.x), round(o.y), round(o.w), round(o.h));
        }
        out.push_str(&serde_json::to_string(&label).unwrap_or_default());
        out.push('\n');
    }
    out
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
pub fn variants(settings: &Settings, description: &str, media_id: &str, format: Format) -> anyhow::Result<Vec<Label>> {
    ensure_configured(settings)?;
    let format = resolved(media_id, format, description)?;
    let system = format!(
        "{}\n{}\n{}\nLiefere DREI deutlich verschiedene Entwürfe als {{\"labels\":[…,…,…]}}. Sie unterscheiden sich im Aufbau, nicht nur in fett/normal oder leicht verschobenen Positionen: 1) schlicht, nur Typografie (Titel groß, Zusatz klein), 2) mit passendem Symbol links oder rechts, 3) mit Gestaltungselement (schwarzer Balken, Linie, Doppelrahmen oder gestrichelter Rahmen, auch weiß auf schwarz); wähle es passend zum Inhalt (Warnung: weiß auf schwarz, Adresse: Rahmen, Vorrat: Linie oder Balken). Alle drei enthalten dieselben Angaben. Alle in Helvetica.",
        system_prompt(media_id, format, description)?,
        symbol_list(),
        examples(media_id, format)
    );
    let messages = [json!({"role": "system", "content": system}), json!({"role": "user", "content": description})];
    Ok(parse_variants(&chat(settings, &messages)?)?.into_iter().map(|l| conform(l, media_id, format)).collect())
}

/// Change an existing label as asked ("größer", "mit Rahmen"). Pictures stay.
pub fn refine(settings: &Settings, label: &Label, instruction: &str) -> anyhow::Result<Label> {
    ensure_configured(settings)?;
    let (pictures, rest): (Vec<_>, Vec<_>) = label.objects.iter().cloned().partition(|o| matches!(o.kind, Kind::Image { .. }));
    let without = Label { objects: rest, ..label.clone() };
    let format = Format::of(label);
    let own = resolved(&label.media, format, &label_text(label))?;
    let system = format!("{}\n{}\nDu änderst das gegebene Etikett. Setze den Wunsch sichtbar um und lass alles andere unverändert; Eigenschaften, die der Wunsch nicht betrifft, bleiben wie sie sind. „Größer“ heißt: den Kasten des Titels vergrößern und Nachbarn passend verschieben. Antworte mit genau einem Etikett.", system_prompt(&label.media, own, &label_text(label))?, symbol_list());
    let user = format!("Etikett: {}\nÄnderung: {instruction}", serde_json::to_string(&without)?);
    let messages = [json!({"role": "system", "content": system}), json!({"role": "user", "content": user})];
    let mut result = conform(parse_reply(&chat(settings, &messages)?)?, &label.media, format);
    result.objects.splice(0..0, pictures);
    Ok(result)
}

/// The texts of a label, one per line, to size an automatic canvas.
fn label_text(label: &Label) -> String {
    label.objects.iter().filter_map(|o| if let Kind::Text { text, .. } = &o.kind { Some(text.as_str()) } else { None }).collect::<Vec<_>>().join("\n")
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

pub fn generate(settings: &Settings, description: &str, media_id: &str, format: Format) -> anyhow::Result<Label> {
    ensure_configured(settings)?;
    let format = resolved(media_id, format, description)?;
    let mut messages = vec![
        json!({"role": "system", "content": format!("{}\n{}", system_prompt(media_id, format, description)?, examples(media_id, format))}),
        json!({"role": "user", "content": description}),
    ];
    let reply = chat(settings, &messages)?;
    match parse_reply(&reply) {
        Ok(label) => Ok(conform(label, media_id, format)),
        Err(error) => {
            messages.push(json!({"role": "assistant", "content": reply}));
            messages.push(json!({"role": "user", "content": format!("Ungültig: {error:#}. Antworte nur mit korrigiertem JSON.")}));
            Ok(conform(parse_reply(&chat(settings, &messages)?)?, media_id, format))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::LineStyle;

    fn std(id: &str) -> Format {
        Format::standard(media(id).unwrap())
    }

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
    fn refine_passes_pictures_through_with_all_their_options() {
        use std::io::{BufRead, BufReader, Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut length = 0;
            let mut asked = Vec::new();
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
            asked.resize(length, 0);
            reader.read_exact(&mut asked).unwrap();
            let content = r#"{"media":"29x90","objects":[{"type":"text","x":0,"y":0,"w":50,"h":20,"text":"neu"}]}"#;
            let body = json!({"choices":[{"message":{"content":content}}]}).to_string();
            write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
            String::from_utf8(asked).unwrap()
        });
        let mut label = Label::text("29x90", "alt").unwrap();
        let picture = crate::model::Object { x: 3.0, y: 4.0, w: 30.0, h: 20.0, rotation: 90.0, kind: Kind::Image { file: "logo.png".into(), mode: crate::model::ImageMode::Line, invert: true } };
        label.objects.push(picture.clone());
        let settings = Settings { ai_base_url: format!("http://127.0.0.1:{port}/v1"), ai_model: "m".into(), ..Default::default() };
        let result = refine(&settings, &label, "größer").unwrap();
        assert_eq!(result.objects[0], picture, "same picture, same options, first");
        assert_eq!(result.objects.len(), 2);
        assert!(!server.join().unwrap().contains("logo.png"), "the model never sees pictures");
    }

    #[test]
    fn variants_keep_only_valid_labels() {
        let good = r#"{"media":"62","objects":[{"type":"text","x":0,"y":0,"w":9,"h":9,"text":"a"}]}"#;
        let bad = r#"{"media":"a4","objects":[]}"#;
        assert_eq!(parse_variants(&format!("{{\"labels\":[{good},{bad}]}}")).unwrap().len(), 1);
        assert!(parse_variants(r#"{"labels":[]}"#).is_err());
    }

    #[test]
    fn prompt_documents_every_option_and_examples_are_valid() {
        for m in MEDIA {
            let prompt = system_prompt(m.id, Format::standard(m), "Kiste").unwrap();
            for key in ["invert", "underline", "\"line\"", "\"style\"", "dashed", "dotted", "double", "fill", "radius", "stroke", "{datum}", "Ziffern", "Bilder", "\"code\"", "WIFI:T:WPA", "ean13", "code128", "{datum+365}", "{zeit}", "{nr}", "numbering", "valign", "line_spacing", "spacing", "gesperrt", "ellipse", "Kreis"] {
                assert!(prompt.contains(key), "{key}");
            }
            assert!(!prompt.contains('$'), "unfilled placeholder");
            let shots = examples(m.id, Format::standard(m));
            let labels: Vec<_> = shots.lines().skip(1).collect();
            assert_eq!(labels.len(), 4);
            for line in labels {
                let label = parse_reply(line).unwrap_or_else(|e| panic!("{line}: {e:#}"));
                assert_eq!(label.media, m.id);
            }
        }
        // Few-shot examples use the new options.
        let shots = examples("29x90", std("29x90"));
        for key in ["\"invert\":true", "\"type\":\"line\"", "\"style\":\"double\""] {
            assert!(shots.contains(key), "{key}");
        }
        println!("prompt {} chars, examples {}", system_prompt("29x90", std("29x90"), "Kiste").unwrap().chars().count(), shots.chars().count());
        assert!(system_prompt("29x90", std("29x90"), "Kiste").unwrap().chars().count() < 4300);
    }

    #[test]
    fn codes_survive_parse_reply_and_the_prompt_teaches_wishes() {
        let reply = r#"{"media":"29x90","objects":[
            {"type":"code","x":4,"y":4,"w":60,"h":60,"data":"WIFI:T:WPA;S:Gast;P:geheim;;","symbology":"qr"},
            {"type":"text","x":70,"y":4,"w":150,"h":60,"text":"WLAN Gast"}]}"#;
        let label = parse_reply(reply).unwrap();
        assert!(matches!(&label.objects[0].kind, Kind::Code { data, .. } if data.starts_with("WIFI:")));
        assert!(parse_reply(&reply.replace("\"w\":60", "\"w\":3")).is_err(), "too small");
        let prompt = system_prompt("29x90", std("29x90"), "Kiste").unwrap();
        for key in ["QR-Code mit Link", "WLAN-QR-Code", "Strichcode 4012345678901", "nur mit genannten Angaben"] {
            assert!(prompt.contains(key), "{key}");
        }
    }

    #[test]
    fn new_objects_survive_parse_reply() {
        let reply = r#"{"media":"29x90","objects":[
            {"type":"text","x":1,"y":1,"w":200,"h":30,"text":"a","invert":true,"underline":true},
            {"type":"rect","x":1,"y":1,"w":200,"h":60,"stroke":3,"radius":0,"style":"dashed","fill":false},
            {"type":"line","x":4,"y":40,"w":200,"h":4,"stroke":1.5,"style":"double"}]}"#;
        let label = parse_reply(reply).unwrap();
        assert!(matches!(label.objects[1].kind, Kind::Rect { style: LineStyle::Dashed, .. }));
        assert!(parse_reply(&reply.replace("\"stroke\":3", "\"stroke\":30")).is_err());
    }

    /// Against a real server: OPENLABELR_LIVE_URL=… OPENLABELR_LIVE_MODEL=… cargo test live -- --ignored --nocapture
    /// Prints the labels as JSON after the checks (set OPENLABELR_LIVE_OUT to also write them to a file).
    #[test]
    #[ignore]
    fn live_variants_and_refine() {
        let var = |name| std::env::var(name).expect(name);
        let settings = Settings { ai_base_url: var("OPENLABELR_LIVE_URL"), ai_model: var("OPENLABELR_LIVE_MODEL"), ..Default::default() };
        let text_of = |l: &Label| -> String { l.objects.iter().filter_map(|o| if let Kind::Text { text, .. } = &o.kind { Some(text.as_str()) } else { None }).collect::<Vec<_>>().join(" ") };
        let framed = |style: LineStyle, stroke: f32| {
            let mut l = crate::suggest::layout("29x90", std("29x90"), "Rahmen", "Apfelmus", "heute", None).unwrap();
            if let Some(Kind::Rect { style: s, stroke: w, .. }) = l.objects.iter_mut().map(|o| &mut o.kind).find(|k| matches!(k, Kind::Rect { .. })) {
                (*s, *w) = (style, stroke);
            }
            l
        };
        let mut out = Vec::new();
        let mut failures = Vec::new();

        // Design wishes are executed.
        let base = framed(LineStyle::Solid, 1.5);
        let r = refine(&settings, &base, "Rahmen gestrichelt und dicker").unwrap();
        let ok = r.objects.iter().any(|o| matches!(o.kind, Kind::Rect { style: LineStyle::Dashed, stroke, .. } if stroke > 1.5));
        if !ok { failures.push("Rahmen gestrichelt und dicker".to_string()); }
        out.push(base.clone());
        out.push(r);
        let r = refine(&settings, &base, "doppelter Rahmen").unwrap();
        if !r.objects.iter().any(|o| matches!(o.kind, Kind::Rect { style: LineStyle::Double, .. })) { failures.push("doppelter Rahmen".into()); }
        out.push(r);
        let r = refine(&settings, &base, "weiß auf schwarz").unwrap();
        let ok = r.objects.iter().any(|o| matches!(o.kind, Kind::Text { invert: true, .. } | Kind::Rect { fill: true, .. }));
        if !ok { failures.push("weiß auf schwarz".into()); }
        out.push(r);
        let r = refine(&settings, &base, "Rahmen weg").unwrap();
        if r.objects.iter().any(|o| matches!(o.kind, Kind::Rect { .. })) { failures.push("Rahmen weg".into()); }
        out.push(r);
        let r = refine(&settings, &base, "Titel unterstreichen").unwrap();
        if !r.objects.iter().any(|o| matches!(o.kind, Kind::Text { underline: true, .. })) { failures.push("Titel unterstreichen".into()); }
        out.push(r);
        let plain = crate::suggest::layout("29x90", std("29x90"), "Mit Zeile", "Apfelmus", "heute", None).unwrap();
        let r = refine(&settings, &plain, "Linie zwischen Titel und Zusatz").unwrap();
        if !r.objects.iter().any(|o| matches!(o.kind, Kind::Line { .. })) { failures.push("Linie zwischen Titel und Zusatz".into()); }
        out.push(r);
        let r = refine(&settings, &plain, "schwarzer Balken oben").unwrap();
        if !r.objects.iter().any(|o| matches!(o.kind, Kind::Text { invert: true, .. })) { failures.push("schwarzer Balken oben".into()); }
        out.push(r);

        // Wishes for the newer options.
        let mut check = |wish: &str, from: &Label, ok: &dyn Fn(&Label) -> bool, failures: &mut Vec<String>| {
            let r = refine(&settings, from, wish).unwrap();
            let drawn = crate::render::Renderer::new(std::env::temp_dir()).render(&r);
            if !ok(&r) || drawn.is_err() {
                failures.push(format!("{wish}: {}{}", serde_json::to_string(&r).unwrap_or_default(), drawn.err().map(|e| format!(" ({e:#})")).unwrap_or_default()));
            }
            out.push(r);
        };
        let texts = |l: &Label| l.objects.iter().filter_map(|o| if let Kind::Text { text, .. } = &o.kind { Some(text.clone()) } else { None }).collect::<Vec<_>>();
        check("QR-Code mit https://example.org rechts", &plain, &|l| {
            let code = l.objects.iter().find(|o| matches!(&o.kind, Kind::Code { data, symbology: crate::model::Symbology::Qr } if data.contains("https://example.org")));
            let text_x = l.objects.iter().filter(|o| matches!(o.kind, Kind::Text { .. })).map(|o| o.x).fold(f32::MAX, f32::min);
            code.is_some_and(|c| c.x > text_x)
        }, &mut failures);
        check("haltbar bis in einem Jahr ergänzen", &plain, &|l| texts(l).iter().any(|t| t.contains("{datum+365}") || t.contains("{datum+366}")), &mut failures);
        check("durchnummerieren", &plain, &|l| texts(l).iter().any(|t| t.contains("{nr}")), &mut failures);
        check("Rahmen als Ellipse", &base, &|l| l.objects.iter().any(|o| matches!(o.kind, Kind::Rect { shape: crate::model::Shape::Ellipse, .. })), &mut failures);
        check("Text nach oben", &plain, &|l| l.objects.iter().any(|o| matches!(o.kind, Kind::Text { valign: crate::model::VAlign::Top, .. })), &mut failures);

        // Numbers become digits.
        let all = variants(&settings, "sechs Flaschen Apfelsaft, dritter Mai", "29x90", std("29x90")).unwrap();
        for l in &all {
            let t = text_of(l);
            if !t.contains('6') || t.to_lowercase().contains("sechs") || !t.contains("3. Mai") { failures.push(format!("Ziffern: {t}")); }
        }
        if all.len() < 3 { failures.push(format!("nur {} Entwürfe", all.len())); }
        out.extend(all);
        for (input, media_id) in [
            ("Erdbeermarmelade, heute eingekocht", "29x90"),
            ("Warnschild Sicherungskasten: vor dem Öffnen Hauptschalter aus", "29x90"),
            ("Kiste Weihnachtsdeko Dachboden Nummer 3", "62x100"),
        ] {
            out.extend(variants(&settings, input, media_id, std(media_id)).unwrap());
        }
        let json = serde_json::to_string(&out).unwrap();
        println!("{json}");
        if let Ok(path) = std::env::var("OPENLABELR_LIVE_OUT") {
            std::fs::write(path, json).unwrap();
        }
        assert!(failures.is_empty(), "{failures:?}");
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
        assert_eq!(generate(&settings, "Mus", "29x90", std("29x90")).unwrap().media, "29x90");
        server.join().unwrap();
    }
}
