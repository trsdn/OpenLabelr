//! Printing through the CUPS queue of the Brother driver.

use crate::model::{media, Label, Orientation, PX_PER_PT};
use crate::render::{Bitmap, Renderer};
use anyhow::Context;
use std::io::Write;
use std::process::Command;

pub const MAX_COPIES: u32 = 99;

/// A page exactly as large as the driver's page, holding the bitmap in the
/// printable area. Landscape labels are turned so the tape width is the page width.
#[allow(dead_code)] // sizes are checked by tests
pub struct Page {
    pub width: f32,
    pub height: f32,
    pub page_size: String,
    pub pdf: Vec<u8>,
}

pub fn page(label: &Label, bitmap: &Bitmap) -> anyhow::Result<Page> {
    let m = media(&label.media)?;
    let turned;
    let (bw, bh, data) = if label.orientation == Orientation::Landscape {
        turned = rotate_cw(bitmap);
        (bitmap.height, bitmap.width, &turned)
    } else {
        (bitmap.width, bitmap.height, &bitmap.pixels)
    };
    let (img_w, img_h) = (bw as f32 / PX_PER_PT, bh as f32 / PX_PER_PT);
    let height = m.page_length.unwrap_or(img_h + 2.0 * m.margin_end);
    let page_size = match m.page_length {
        Some(_) => m.ppd_name.to_string(),
        None => format!("Custom.{:.2}x{:.2}", m.page_width, height),
    };
    let pdf = pdf(m.page_width, height, (m.margin_side, height - m.margin_end - img_h, img_w, img_h), bw, bh, data)?;
    Ok(Page { width: m.page_width, height, page_size, pdf })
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

/// Minimal one-page PDF with a grayscale image.
fn pdf(pw: f32, ph: f32, (x, y, w, h): (f32, f32, f32, f32), iw: u32, ih: u32, gray: &[u8]) -> anyhow::Result<Vec<u8>> {
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    z.write_all(gray)?;
    let image = z.finish()?;
    let content = format!("q {w:.3} 0 0 {h:.3} {x:.3} {y:.3} cm /I Do Q");
    let objects: Vec<Vec<u8>> = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {pw:.2} {ph:.2}] /Resources << /XObject << /I 4 0 R >> >> /Contents 5 0 R >>").into_bytes(),
        [
            format!("<< /Type /XObject /Subtype /Image /Width {iw} /Height {ih} /ColorSpace /DeviceGray /BitsPerComponent 8 /Interpolate false /Filter /FlateDecode /Length {} >>\nstream\n", image.len()).into_bytes(),
            image,
            b"\nendstream".to_vec(),
        ]
        .concat(),
        format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len()).into_bytes(),
    ];
    let mut out = b"%PDF-1.4\n".to_vec();
    let mut offsets = Vec::new();
    for (i, body) in objects.iter().enumerate() {
        offsets.push(out.len());
        write!(out, "{} 0 obj\n", i + 1)?;
        out.extend_from_slice(body);
        out.extend_from_slice(b"\nendobj\n");
    }
    let xref = out.len();
    write!(out, "xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1)?;
    for off in offsets {
        write!(out, "{off:010} 00000 n \n")?;
    }
    write!(out, "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", objects.len() + 1)?;
    Ok(out)
}

/// `lp` arguments, kept separate so they can be tested without a printer.
pub fn lp_args(printer: &str, page_size: &str, copies: u32, file: &str) -> Vec<String> {
    let mut args = vec!["-d".into(), printer.into(), "-n".into(), copies.to_string()];
    for option in [
        format!("PageSize={page_size}"),
        "BrHalftonePattern=BrBinary".into(),
        "BrCutAtEnd=ON".into(),
        "BrAutoTapeCut=ON".into(),
        "print-scaling=none".into(),
    ] {
        args.push("-o".into());
        args.push(option);
    }
    args.push(file.into());
    args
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
    let queue = Command::new("/usr/bin/lpstat")
        .args(["-p", &printer])
        .env("LC_ALL", "C")
        .output()
        .map(|o| String::from_utf8_lossy(if o.status.success() { &o.stdout } else { &o.stderr }).trim().to_string())
        .unwrap_or_else(|e| e.to_string());
    Status { printer, connected, queue }
}

/// Render and send to the printer. With `OPENLABELR_DRY_RUN=<file.pdf>` the PDF
/// is written there and nothing is printed.
pub fn print(renderer: &mut Renderer, label: &Label, copies: u32) -> anyhow::Result<String> {
    anyhow::ensure!((1..=MAX_COPIES).contains(&copies), "Anzahl muss zwischen 1 und {MAX_COPIES} liegen");
    let bitmap = renderer.render(label)?;
    let page = page(label, &bitmap)?;
    if let Some(path) = std::env::var_os("OPENLABELR_DRY_RUN") {
        std::fs::write(&path, &page.pdf)?;
        return Ok(format!("Probelauf: {copies} × {} nach {}", page.page_size, path.to_string_lossy()));
    }
    let st = status();
    anyhow::ensure!(st.connected, "Drucker nicht gefunden – ist der QL-700 eingeschaltet und per USB verbunden?");
    let file = std::env::temp_dir().join(format!("openlabelr-{}.pdf", std::process::id()));
    std::fs::write(&file, &page.pdf)?;
    let args = lp_args(&st.printer, &page.page_size, copies, &file.to_string_lossy());
    let out = Command::new("/usr/bin/lp").args(&args).output().context("lp konnte nicht gestartet werden");
    // lp spools a copy before it returns.
    let _ = std::fs::remove_file(&file);
    let out = out?;
    anyhow::ensure!(out.status.success(), "Druck fehlgeschlagen: {}", String::from_utf8_lossy(&out.stderr).trim());
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn die_cut_page_is_the_ppd_page() {
        let label = Label::text("29x90", "x").unwrap();
        let bitmap = Renderer::new(std::env::temp_dir()).render(&label).unwrap();
        let p = page(&label, &bitmap).unwrap();
        assert_eq!((p.width, p.height, p.page_size.as_str()), (82.08, 254.64, "DC03"));
        assert!(p.pdf.starts_with(b"%PDF"));
    }

    #[test]
    fn continuous_tape_uses_custom_length() {
        let mut label = Label::text("62", "x").unwrap();
        label.length = Some(100.0);
        let bitmap = Renderer::new(std::env::temp_dir()).render(&label).unwrap();
        assert_eq!(page(&label, &bitmap).unwrap().page_size, "Custom.175.68x116.88");
    }

    #[test]
    fn rotation_moves_top_left_to_top_right() {
        let b = Bitmap { width: 3, height: 2, pixels: vec![0, 255, 255, 255, 255, 255] };
        // 2 wide, 3 high after turning.
        assert_eq!(rotate_cw(&b), [255, 0, 255, 255, 255, 255]);
    }
}
