//! Printing with Brother's raster commands, passed unchanged through CUPS to USB.
//! Brother's macOS driver is Intel-only, so it is not used at all.
//! Reference: "Raster Command Reference QL-500/…/700/…" by Brother.

use crate::model::{Label, Orientation};
use crate::render::{Bitmap, Renderer};
use anyhow::Context;
use std::process::Command;

pub const MAX_COPIES: u32 = 99;

/// Dots across the print head and bytes per raster line.
const HEAD_DOTS: usize = 720;
const LINE_BYTES: usize = HEAD_DOTS / 8;

/// What the printer needs to know about a roll (dots at 300 dpi).
struct Roll {
    width_mm: u8,
    /// 0 for endless tape.
    length_mm: u8,
    /// Unused pins before the first printable dot.
    pin_offset: usize,
    printable: usize,
    /// Exact line count of a die-cut label.
    lines: Option<usize>,
}

fn roll(media_id: &str) -> anyhow::Result<Roll> {
    let (width_mm, length_mm, pin_offset, printable, lines) = match media_id {
        "29x90" => (29, 90, 6, 306, Some(991)),
        "62x100" => (62, 100, 12, 696, Some(1109)),
        "62x29" => (62, 29, 12, 696, Some(271)),
        "29" => (29, 0, 6, 306, None),
        "62" => (62, 0, 12, 696, None),
        other => anyhow::bail!("Medium „{other}“ kann nicht gedruckt werden"),
    };
    Ok(Roll { width_mm, length_mm, pin_offset, printable, lines })
}

/// Shortest piece of endless tape (12.7 mm) and the 3 mm feed at each end.
const MIN_TAPE_LINES: usize = 150;
const TAPE_FEED_DOTS: u16 = 35;

/// The whole print job: `copies` identical labels, cut after each.
pub fn job(label: &Label, bitmap: &Bitmap, copies: u32) -> anyhow::Result<Vec<u8>> {
    let roll = roll(&label.media)?;
    // The printer takes the label tape-width first; landscape is turned for that.
    let turned;
    let (width, height, pixels) = if label.orientation == Orientation::Landscape {
        turned = rotate_cw(bitmap);
        (bitmap.height as usize, bitmap.width as usize, &turned)
    } else {
        (bitmap.width as usize, bitmap.height as usize, &bitmap.pixels)
    };
    let lines = roll.lines.unwrap_or(height.max(MIN_TAPE_LINES));

    let mut raster = Vec::with_capacity(lines * (LINE_BYTES + 3));
    for y in 0..lines {
        let mut line = [0u8; LINE_BYTES];
        if y < height {
            for x in 0..width.min(roll.printable) {
                if pixels[y * width + x] == 0 {
                    // Pin 0 is at the right edge of the label.
                    let pin = roll.pin_offset + roll.printable - 1 - x;
                    line[pin / 8] |= 0x80 >> (pin % 8);
                }
            }
        }
        raster.extend_from_slice(&[b'g', 0, LINE_BYTES as u8]);
        raster.extend_from_slice(&line);
    }

    let mut out = vec![0u8; 200]; // clear any half-received command
    out.extend_from_slice(&[0x1b, b'@']);
    for copy in 0..copies {
        // Print information: kind, width, length and line count. A wrong roll makes
        // the printer stop with a blinking light instead of printing off the label.
        let kind = if roll.lines.is_some() { 0x0B } else { 0x0A };
        let mut flags = 0x80 | 0x40 | 0x02 | 0x04;
        if roll.length_mm > 0 {
            flags |= 0x08;
        }
        out.extend_from_slice(&[0x1b, b'i', b'z', flags, kind, roll.width_mm, roll.length_mm]);
        out.extend_from_slice(&u32::try_from(lines)?.to_le_bytes());
        out.extend_from_slice(&[u8::from(copy > 0), 0]);
        out.extend_from_slice(&[0x1b, b'i', b'M', 0x40]); // auto cut
        out.extend_from_slice(&[0x1b, b'i', b'A', 1]); // after every label
        out.extend_from_slice(&[0x1b, b'i', b'K', 0x08]); // and at the end
        let feed = if roll.lines.is_some() { 0 } else { TAPE_FEED_DOTS };
        out.extend_from_slice(&[0x1b, b'i', b'd']);
        out.extend_from_slice(&feed.to_le_bytes());
        out.extend_from_slice(&raster);
        out.push(if copy + 1 == copies { 0x1a } else { 0x0c });
    }
    Ok(out)
}

fn rotate_cw(b: &Bitmap) -> Vec<u8> {
    let (w, h) = (b.width as usize, b.height as usize);
    let mut out = vec![255; w * h];
    for y in 0..h {
        for x in 0..w {
            out[x * h + (h - 1 - y)] = b.pixels[y * w + x];
        }
    }
    out
}

#[derive(serde::Serialize)]
pub struct Status {
    pub printer: String,
    pub connected: bool,
    pub queue: String,
}

pub fn status() -> Status {
    let printer = crate::settings::Settings::load().printer();
    // CUPS reports "idle" for a switched-off USB printer, so look at the bus too.
    let usb = Command::new("/usr/sbin/ioreg").args(["-p", "IOUSB", "-l", "-w0"]).output();
    let connected = usb.is_ok_and(|o| String::from_utf8_lossy(&o.stdout).contains("QL-700"));
    let queue = lpstat(&["-p", &printer]);
    Status { printer, connected, queue }
}

fn lpstat(args: &[&str]) -> String {
    Command::new("/usr/bin/lpstat")
        .args(args)
        .env("LC_ALL", "C")
        .output()
        .map(|o| String::from_utf8_lossy(if o.status.success() { &o.stdout } else { &o.stderr }).trim().to_string())
        .unwrap_or_else(|e| e.to_string())
}

/// Render and send to the printer. With `OPENLABELR_DRY_RUN=<file>` the raster
/// data is written there and nothing is printed.
pub fn print(renderer: &mut Renderer, label: &Label, copies: u32) -> anyhow::Result<String> {
    anyhow::ensure!((1..=MAX_COPIES).contains(&copies), "Anzahl muss zwischen 1 und {MAX_COPIES} liegen");
    let bitmap = renderer.render(label)?;
    let data = job(label, &bitmap, copies)?;
    if let Some(path) = std::env::var_os("OPENLABELR_DRY_RUN") {
        std::fs::write(&path, &data)?;
        return Ok(format!("Probelauf: {copies} × {} nach {}", label.media, path.to_string_lossy()));
    }
    let st = status();
    anyhow::ensure!(st.connected, "Drucker nicht gefunden – ist der QL-700 eingeschaltet und per USB verbunden?");
    let file = std::env::temp_dir().join(format!("openlabelr-{}.prn", std::process::id()));
    std::fs::write(&file, &data)?;
    let out = Command::new("/usr/bin/lp")
        .args(["-d", &st.printer, "-o", "raw"])
        .arg(&file)
        .env("LC_ALL", "C")
        .output()
        .context("lp konnte nicht gestartet werden");
    // lp spools a copy before it returns.
    let _ = std::fs::remove_file(&file);
    let out = out?;
    anyhow::ensure!(out.status.success(), "Druck fehlgeschlagen: {}", String::from_utf8_lossy(&out.stderr).trim());
    let reply = String::from_utf8_lossy(&out.stdout).into_owned();
    let id = job_id(&reply, &st.printer);

    // A job that stays queued did not reach the printer; say so instead of "sent".
    for _ in 0..40 {
        if !id.as_ref().is_some_and(|id| lpstat(&["-o", &st.printer]).contains(id)) {
            return Ok(format!("{copies} Etikett(en) an den Drucker übertragen"));
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
    anyhow::bail!("Auftrag {} hängt in der Warteschlange: {}", id.unwrap_or_default(), lpstat(&["-p", &st.printer]))
}

/// `lp` localises its answer and may write the dash as "–", so only the number is
/// taken and the id rebuilt the way `lpstat -o` prints it.
fn job_id(reply: &str, printer: &str) -> Option<String> {
    let rest = reply.split_once(printer)?.1;
    let number: String = rest.chars().skip_while(|c| !c.is_ascii_digit()).take_while(char::is_ascii_digit).collect();
    (!number.is_empty()).then(|| format!("{printer}-{number}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn render(label: &Label) -> Bitmap {
        Renderer::new(std::env::temp_dir()).render(label).unwrap()
    }

    #[test]
    fn die_cut_job_has_the_exact_line_count() {
        let label = Label::text("29x90", "x").unwrap();
        let data = job(&label, &render(&label), 2).unwrap();
        let page = 13 + 4 + 4 + 4 + 5 + 991 * 93 + 1;
        assert_eq!(data.len(), 202 + 2 * page);
        assert_eq!(&data[202..215], &[0x1b, b'i', b'z', 0xCE, 0x0B, 29, 90, 0xDF, 0x03, 0, 0, 0, 0]);
        assert_eq!((data[201 + page], data[data.len() - 1]), (0x0c, 0x1a));
    }

    #[test]
    fn dots_land_on_the_right_pins() {
        // Portrait: bitmap columns map straight to pins, mirrored.
        let mut label = Label::text("29", "x").unwrap();
        label.orientation = Orientation::Portrait;
        let mut pixels = vec![255; 306 * 200];
        pixels[0] = 0; // top left
        let data = job(&label, &Bitmap { width: 306, height: 200, pixels }, 1).unwrap();
        let first = &data[202 + 30..202 + 30 + 93];
        assert_eq!(&first[..3], &[b'g', 0, 90]);
        // pin = 6 + 306 - 1 - 0 = 311 -> byte 38, lowest bit
        let set: Vec<_> = first[3..].iter().enumerate().filter(|(_, b)| **b != 0).collect();
        assert_eq!(set, [(38, &0x01)]);
    }

    #[test]
    fn job_id_survives_localised_dashes() {
        for reply in ["Anfrage-ID ist Brother_QL_700–519 (1 Datei(en))", "request id is Brother_QL_700-519 (1 file(s))"] {
            assert_eq!(job_id(reply, "Brother_QL_700").as_deref(), Some("Brother_QL_700-519"));
        }
        assert_eq!(job_id("nichts", "Brother_QL_700"), None);
    }

    #[test]
    fn rotation_moves_top_left_to_top_right() {
        let b = Bitmap { width: 3, height: 2, pixels: vec![0, 255, 255, 255, 255, 255] };
        // 2 wide, 3 high after turning.
        assert_eq!(rotate_cw(&b), [255, 0, 255, 255, 255, 255]);
    }
}
