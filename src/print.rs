//! Printing with Brother's raster commands, passed unchanged through CUPS to USB.
//! Brother's macOS driver is Intel-only, so it is not used at all.
//! Reference: "Raster Command Reference QL-500/…/700/…" by Brother.

use crate::model::{Label, Orientation};
use crate::render::{Bitmap, Renderer};
use anyhow::Context;
use std::process::Command;

pub const MAX_COPIES: u32 = 99;

/// When the cutter runs in a job of several labels.
#[derive(serde::Serialize, serde::Deserialize, clap::ValueEnum, Clone, Copy, PartialEq, Debug, Default)]
#[serde(rename_all = "lowercase")]
pub enum Cut {
    /// After every label.
    #[default]
    Each,
    /// Only after the last label of the job.
    End,
}

impl Cut {
    pub fn is_each(&self) -> bool {
        *self == Cut::Each
    }

    /// Byte of `ESC i A`: cut after this many labels. Cutting after all labels of the job
    /// leaves only the final cut (255 at most).
    fn every(self, labels: usize) -> u8 {
        match self {
            Cut::Each => 1,
            Cut::End => labels.clamp(1, 255) as u8,
        }
    }
}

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

/// Tape used by one label of printable length `long` (points): the raster lines (at least 12.7 mm)
/// plus the 3 mm feed at each end, in millimetres.
pub fn tape_mm(long: f32) -> f32 {
    let lines = ((long * crate::model::PX_PER_PT).round() as usize).max(MIN_TAPE_LINES);
    (lines + 2 * TAPE_FEED_DOTS as usize) as f32 * 25.4 / crate::model::DPI
}

/// The whole print job: `copies` identical labels, cut after each.
#[cfg(test)]
pub fn job(label: &Label, bitmap: &Bitmap, copies: u32) -> anyhow::Result<Vec<u8>> {
    job_pages(label, &vec![bitmap; copies as usize], Cut::Each)
}

/// The bitmaps of `copies` printed labels: all the same, unless `{nr}` counts up.
fn pages(renderer: &mut Renderer, label: &Label, copies: u32) -> anyhow::Result<Vec<Bitmap>> {
    if !label.uses_nr() {
        let bitmap = renderer.render_print(label)?;
        return Ok(vec![bitmap]);
    }
    (0..copies).map(|k| renderer.render_print(&label.numbered(k))).collect()
}

/// One page per bitmap, each cut after it. A single bitmap is printed `copies` times.
fn job_pages(label: &Label, pages: &[&Bitmap], cut: Cut) -> anyhow::Result<Vec<u8>> {
    let roll = roll(&label.media)?;
    let mut out = vec![0u8; 200]; // clear any half-received command
    out.extend_from_slice(&[0x1b, b'@']);
    let mut cached: Option<(*const Bitmap, usize, Vec<u8>)> = None;
    for (copy, bitmap) in pages.iter().enumerate() {
        // Identical pages share one raster.
        if cached.as_ref().is_none_or(|(p, _, _)| !std::ptr::eq(*p, *bitmap)) {
            let (lines, raster) = raster(label, &roll, bitmap)?;
            cached = Some((*bitmap, lines, raster));
        }
        let Some((_, lines, raster)) = &cached else { continue };
        // Print information: kind, width, length and line count. A wrong roll makes
        // the printer stop with a blinking light instead of printing off the label.
        let kind = if roll.lines.is_some() { 0x0B } else { 0x0A };
        let mut flags = 0x80 | 0x40 | 0x02 | 0x04;
        if roll.length_mm > 0 {
            flags |= 0x08;
        }
        out.extend_from_slice(&[0x1b, b'i', b'z', flags, kind, roll.width_mm, roll.length_mm]);
        out.extend_from_slice(&u32::try_from(*lines)?.to_le_bytes());
        out.extend_from_slice(&[u8::from(copy > 0), 0]);
        out.extend_from_slice(&[0x1b, b'i', b'M', 0x40]); // auto cut
        out.extend_from_slice(&[0x1b, b'i', b'A', cut.every(pages.len())]); // after every label, or only the last
        out.extend_from_slice(&[0x1b, b'i', b'K', 0x08]); // and at the end
        let feed = if roll.lines.is_some() { 0 } else { TAPE_FEED_DOTS };
        out.extend_from_slice(&[0x1b, b'i', b'd']);
        out.extend_from_slice(&feed.to_le_bytes());
        out.extend_from_slice(raster);
        out.push(if copy + 1 == pages.len() { 0x1a } else { 0x0c });
    }
    Ok(out)
}

/// Line count and raster lines of one label.
fn raster(label: &Label, roll: &Roll, bitmap: &Bitmap) -> anyhow::Result<(usize, Vec<u8>)> {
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
    Ok((lines, raster))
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
pub fn print(renderer: &mut Renderer, label: &Label, copies: u32, cut: Cut) -> anyhow::Result<String> {
    anyhow::ensure!((1..=MAX_COPIES).contains(&copies), "Anzahl muss zwischen 1 und {MAX_COPIES} liegen");
    let bitmaps = pages(renderer, label, copies)?;
    let each: Vec<&Bitmap> = (0..copies as usize).map(|k| &bitmaps[k.min(bitmaps.len() - 1)]).collect();
    let data = job_pages(label, &each, cut)?;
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
    fn numbered_copies_are_different_pages_and_plain_ones_one_page() {
        let mut renderer = Renderer::new(std::env::temp_dir());
        let mut label = Label::text("29x90", "Nr {nr}").unwrap();
        label.numbering = crate::model::Numbering { start: 8, step: 1, digits: 0 };
        let bitmaps = pages(&mut renderer, &label, 3).unwrap();
        assert_eq!(bitmaps.len(), 3);
        assert!(bitmaps[0].pixels != bitmaps[1].pixels && bitmaps[1].pixels != bitmaps[2].pixels, "8, 9, 10 differ");
        let each: Vec<&Bitmap> = bitmaps.iter().collect();
        let data = job_pages(&label, &each, Cut::Each).unwrap();
        let page = 13 + 4 + 4 + 4 + 5 + 991 * 93 + 1;
        assert_eq!(data.len(), 202 + 3 * page);
        let rasters: Vec<&[u8]> = (0..3).map(|i| &data[202 + i * page + 30..202 + (i + 1) * page - 1]).collect();
        assert!(rasters[0] != rasters[1] && rasters[1] != rasters[2]);
        // Without {nr} one rendering serves all copies, and the bytes equal the plain job.
        let plain = Label::text("29x90", "x").unwrap();
        let one = pages(&mut renderer, &plain, 3).unwrap();
        assert_eq!(one.len(), 1);
        assert_eq!(job_pages(&plain, &[&one[0]; 3], Cut::Each).unwrap(), job(&plain, &one[0], 3).unwrap());
    }

    #[test]
    fn a_flag_goes_to_the_printer_as_one_long_piece() {
        let mut renderer = Renderer::new(std::env::temp_dir());
        let format = crate::model::Format { orientation: Orientation::Portrait, length: Some(100.0), flag: Some(17.0), fold: crate::model::Fold::Horizontal };
        let flag = Label::text_in("62", format, "Ab").unwrap();
        let plain = Label { flag: None, ..flag.clone() };
        let (one, two) = (pages(&mut renderer, &plain, 1).unwrap(), pages(&mut renderer, &flag, 1).unwrap());
        // Twice the label and once around the 6 mm rod (53.4 pt, 223 dots).
        assert_eq!(two[0].height, 2 * one[0].height + 223);
        assert!(job(&flag, &two[0], 1).unwrap().len() > 2 * job(&plain, &one[0], 1).unwrap().len() - 300);
    }

    #[test]
    fn cutting_only_at_the_end_changes_just_the_cut_interval() {
        let label = Label::text("29x90", "x").unwrap();
        let bitmap = render(&label);
        let pages = vec![&bitmap; 4];
        let each = job_pages(&label, &pages, Cut::Each).unwrap();
        // The default job is exactly what it always was: auto cut, after every label, and at the end.
        assert_eq!(each, job(&label, &bitmap, 4).unwrap());
        let find = |data: &[u8], pattern: &[u8]| data.windows(pattern.len()).filter(|w| *w == pattern).count();
        assert_eq!(find(&each, &[0x1b, b'i', b'A', 1]), 4);
        assert_eq!(find(&each, &[0x1b, b'i', b'M', 0x40]), 4);
        let end = job_pages(&label, &pages, Cut::End).unwrap();
        assert_eq!(end.len(), each.len());
        assert_eq!(find(&end, &[0x1b, b'i', b'A', 4]), 4, "cut after the 4th label only");
        assert_eq!(find(&end, &[0x1b, b'i', b'A', 1]), 0);
        assert_eq!(find(&end, &[0x1b, b'i', b'K', 0x08]), 4, "cutting at the end stays on");
        assert_eq!(find(&end, &[0x1b, b'i', b'M', 0x40]), 4, "auto cut stays on");
        let differing: Vec<_> = each.iter().zip(&end).enumerate().filter(|(_, (a, b))| a != b).map(|(i, _)| i).collect();
        assert_eq!(differing.len(), 4, "only the interval byte of each page differs");
        assert!(differing.iter().all(|i| each[*i] == 1 && end[*i] == 4));
        assert_eq!((Cut::End.every(1), Cut::End.every(99), Cut::End.every(1000), Cut::Each.every(99)), (1, 99, 255, 1));
        // One label: both modes are the same job.
        let one = [&bitmap];
        assert_eq!(job_pages(&label, &one, Cut::Each).unwrap(), job_pages(&label, &one, Cut::End).unwrap());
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
