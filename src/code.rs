//! QR codes, Code 128 and EAN-13 as module matrices, drawn in whole printer dots.

use crate::model::{Symbology, PX_PER_PT};
use tiny_skia::{Pixmap, PremultipliedColorU8};

/// Longest QR content in bytes.
pub const QR_MAX_BYTES: usize = 500;
/// Quiet zone in modules: all around a QR code, left and right of a linear code.
const QR_QUIET: usize = 4;
const LINEAR_QUIET: usize = 10;
const DOES_NOT_FIT: &str = "Code passt nicht in den Kasten – Kasten vergrößern oder Inhalt kürzen";

/// The dark modules of a symbol, row by row, without quiet zone. Linear codes have one row.
#[derive(Debug)]
pub struct Matrix {
    pub cols: usize,
    pub rows: usize,
    pub dark: Vec<bool>,
}

impl Matrix {
    fn linear(&self) -> bool {
        self.rows == 1
    }
}

/// Check digit of the first 12 digits of an EAN-13.
pub fn ean_check_digit(digits: &[u8]) -> u8 {
    let sum: u32 = digits.iter().take(12).enumerate().map(|(i, d)| *d as u32 * if i % 2 == 0 { 1 } else { 3 }).sum();
    ((10 - sum % 10) % 10) as u8
}

/// The 13 digits of an EAN-13 from 12 digits (check digit added) or 13 (check digit verified).
pub fn ean_digits(data: &str) -> anyhow::Result<Vec<u8>> {
    anyhow::ensure!(data.chars().all(|c| c.is_ascii_digit()), "EAN-13: nur Ziffern erlaubt");
    anyhow::ensure!(matches!(data.len(), 12 | 13), "EAN-13 braucht 12 oder 13 Ziffern (hier {})", data.len());
    let mut digits: Vec<u8> = data.bytes().map(|b| b - b'0').collect();
    let check = ean_check_digit(&digits);
    if digits.len() == 12 {
        digits.push(check);
    } else {
        anyhow::ensure!(digits[12] == check, "EAN-13: Prüfziffer stimmt nicht (richtig wäre {check})");
    }
    Ok(digits)
}

fn ean13(data: &str) -> anyhow::Result<Vec<bool>> {
    const L: [&str; 10] = ["0001101", "0011001", "0010011", "0111101", "0100011", "0110001", "0101111", "0111011", "0110111", "0001011"];
    const G: [&str; 10] = ["0100111", "0110011", "0011011", "0100001", "0011101", "0111001", "0000101", "0010001", "0001001", "0010111"];
    const PARITY: [&str; 10] = ["LLLLLL", "LLGLGG", "LLGGLG", "LLGGGL", "LGLLGG", "LGGLLG", "LGGGLL", "LGLGLG", "LGLGGL", "LGGLGL"];
    let d = ean_digits(data)?;
    let mut bits = String::from("101");
    for (i, p) in PARITY[d[0] as usize].chars().enumerate() {
        bits.push_str(if p == 'L' { L[d[i + 1] as usize] } else { G[d[i + 1] as usize] });
    }
    bits.push_str("01010");
    for digit in &d[7..] {
        // Right-hand digits are the left-hand pattern inverted.
        bits.extend(L[*digit as usize].chars().map(|c| if c == '0' { '1' } else { '0' }));
    }
    bits.push_str("101");
    Ok(bits.chars().map(|c| c == '1').collect())
}

fn code128(data: &str) -> anyhow::Result<Vec<bool>> {
    anyhow::ensure!(!data.is_empty(), "Code 128: kein Inhalt");
    anyhow::ensure!(data.chars().all(|c| (' '..='~').contains(&c)), "Code 128: nur druckbare ASCII-Zeichen (keine Umlaute)");
    // Pairs of digits take half the width in character set C.
    let (set, rest) = if data.len() >= 2 && data.len() % 2 == 0 && data.bytes().all(|b| b.is_ascii_digit()) { ('Ć', data) } else { ('Ɓ', data) };
    let code = barcoders::sym::code128::Code128::new(format!("{set}{rest}")).map_err(|e| anyhow::anyhow!("Code 128: {e}"))?;
    Ok(code.encode().into_iter().map(|b| b == 1).collect())
}

fn qr(data: &str) -> anyhow::Result<Matrix> {
    anyhow::ensure!(!data.is_empty(), "QR-Code: kein Inhalt");
    anyhow::ensure!(data.len() <= QR_MAX_BYTES, "QR-Code: Inhalt zu lang ({} von höchstens {QR_MAX_BYTES} Zeichen)", data.len());
    let code = qrcode::QrCode::new(data.as_bytes()).map_err(|e| anyhow::anyhow!("QR-Code: {e}"))?;
    let n = code.width();
    Ok(Matrix { cols: n, rows: n, dark: code.to_colors().into_iter().map(|c| c == qrcode::Color::Dark).collect() })
}

pub fn encode(data: &str, symbology: Symbology) -> anyhow::Result<Matrix> {
    let bars = |dark: Vec<bool>| Matrix { cols: dark.len(), rows: 1, dark };
    match symbology {
        Symbology::Qr => qr(data),
        Symbology::Code128 => code128(data).map(bars),
        Symbology::Ean13 => ean13(data).map(bars),
    }
}

/// Dots of an object's box, as the renderer rounds them.
pub fn box_dots(w: f32, h: f32) -> (usize, usize) {
    (((w * PX_PER_PT).round() as usize).max(1), ((h * PX_PER_PT).round() as usize).max(1))
}

/// Dots per module that fit into a `w` × `h` dot box including the quiet zone, or the reason there is none.
fn module_size(m: &Matrix, w: usize, h: usize) -> anyhow::Result<usize> {
    let size = if m.linear() { w / (m.cols + 2 * LINEAR_QUIET) } else { (w / (m.cols + 2 * QR_QUIET)).min(h / (m.rows + 2 * QR_QUIET)) };
    anyhow::ensure!(size >= 1, DOES_NOT_FIT);
    Ok(size)
}

/// The first thing wrong with a code of this content in a box of `w` × `h` points, in German.
pub fn problem(data: &str, symbology: Symbology, w: f32, h: f32) -> Option<String> {
    let (dw, dh) = box_dots(w, h);
    encode(data, symbology).and_then(|m| module_size(&m, dw, dh)).err().map(|e| e.to_string())
}

/// Draw the code into `layer`, modules as large as whole dots allow, centred.
pub fn draw(layer: &mut Pixmap, data: &str, symbology: Symbology) -> anyhow::Result<()> {
    let m = encode(data, symbology)?;
    let (w, h) = (layer.width() as usize, layer.height() as usize);
    let s = module_size(&m, w, h)?;
    let x0 = (w - m.cols * s) / 2;
    let y0 = if m.linear() { 0 } else { (h - m.rows * s) / 2 };
    let rows_px = if m.linear() { h } else { m.rows * s };
    let black = PremultipliedColorU8::from_rgba(0, 0, 0, 255).ok_or_else(|| anyhow::anyhow!("Farbe"))?;
    let pixels = layer.pixels_mut();
    for row in 0..m.rows {
        for col in (0..m.cols).filter(|c| m.dark[row * m.cols + c]) {
            let (ya, yb) = if m.linear() { (0, rows_px) } else { (y0 + row * s, y0 + (row + 1) * s) };
            for y in ya..yb {
                for x in x0 + col * s..x0 + (col + 1) * s {
                    pixels[y * w + x] = black;
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bits(m: &Matrix) -> String {
        m.dark.iter().map(|d| if *d { '1' } else { '0' }).collect()
    }

    #[test]
    fn ean13_check_digit_and_pattern() {
        let digits: Vec<u8> = "400638133393".bytes().map(|b| b - b'0').collect();
        assert_eq!(ean_check_digit(&digits), 1);
        assert_eq!(ean_digits("4012345678901").unwrap().last(), Some(&1));
        assert_eq!(ean_digits("401234567890").unwrap(), ean_digits("4012345678901").unwrap());
        for (bad, why) in [("4012345678902", "Prüfziffer"), ("40123", "12 oder 13"), ("40123456789O1", "Ziffern"), ("", "12 oder 13")] {
            assert!(ean_digits(bad).unwrap_err().to_string().contains(why), "{bad}");
        }
        let m = encode("4006381333931", Symbology::Ean13).unwrap();
        assert_eq!(m.cols, 95);
        let b = bits(&m);
        assert!(b.starts_with("101") && b.ends_with("101") && &b[45..50] == "01010");
        // First digit 4 selects LGLLGG; digit 0 in L is 0001101, digit 0 in G is 0100111.
        assert_eq!(&b[3..10], "0001101");
        assert_eq!(&b[10..17], "0100111");
    }

    #[test]
    fn code128_known_pattern_and_errors() {
        // "A" in set B: start B (104), value 33, check (104 + 33) % 103 = 34, stop.
        let m = encode("A", Symbology::Code128).unwrap();
        let b = bits(&m);
        assert_eq!(b.len(), 11 * 3 + 13);
        assert!(b.starts_with("11010010000") && b.ends_with("1100011101011"), "{b}");
        // Digit pairs use set C: start C is 11010011100, and the code is shorter.
        let digits = encode("123456", Symbology::Code128).unwrap();
        assert!(bits(&digits).starts_with("11010011100"));
        assert_eq!(digits.cols, 11 * 5 + 13);
        for bad in ["Größe", "", "tab\t"] {
            assert!(encode(bad, Symbology::Code128).is_err(), "{bad}");
        }
    }

    #[test]
    fn qr_has_finder_patterns_and_a_sane_version() {
        let m = encode("https://example.org", Symbology::Qr).unwrap();
        // 19 bytes at the default error level fit version 2 (25 modules).
        assert_eq!((m.cols, m.rows), (25, 25));
        let at = |x: usize, y: usize| m.dark[y * m.cols + x];
        for (ox, oy) in [(0, 0), (m.cols - 7, 0), (0, m.rows - 7)] {
            assert!((0..7).all(|i| at(ox + i, oy) && at(ox + i, oy + 6) && at(ox, oy + i) && at(ox + 6, oy + i)), "frame at {ox},{oy}");
            assert!((2..5).all(|x| (2..5).all(|y| at(ox + x, oy + y))), "core at {ox},{oy}");
            assert!(!at(ox + 1, oy + 1) && !at(ox + 5, oy + 5));
        }
        assert!(encode(&"x".repeat(QR_MAX_BYTES + 1), Symbology::Qr).unwrap_err().to_string().contains("zu lang"));
        assert!(encode(&"x".repeat(QR_MAX_BYTES), Symbology::Qr).is_ok());
        assert!(encode("", Symbology::Qr).is_err());
    }

    #[test]
    fn modules_are_whole_dots_centred_with_quiet_zone() {
        let m = encode("https://example.org", Symbology::Qr).unwrap();
        // 60 × 60 pt = 250 dots: 250 / (25 + 8) = 7 dots per module, symbol 175 dots, centred.
        let mut layer = Pixmap::new(250, 250).unwrap();
        draw(&mut layer, "https://example.org", Symbology::Qr).unwrap();
        let dark = |x: usize, y: usize| layer.pixels()[y * 250 + x].alpha() > 0;
        let x0 = (250 - 175) / 2;
        assert!(dark(x0, x0) && !dark(x0 - 1, x0) && !dark(x0, x0 - 1), "finder corner starts exactly at the symbol");
        assert!((0..250).all(|i| !dark(i, 0) && !dark(0, i) && !dark(i, 249)), "quiet zone stays white");
        for row in 0..m.rows {
            for col in 0..m.cols {
                let want = m.dark[row * m.cols + col];
                // Every dot of a module has the module's colour.
                assert!((0..7).all(|d| dark(x0 + col * 7 + d, x0 + row * 7 + (d + 3) % 7) == want));
            }
        }
        // Linear codes fill the height and keep 10 modules free on each side.
        let mut bar = Pixmap::new(400, 100).unwrap();
        draw(&mut bar, "4006381333931", Symbology::Ean13).unwrap();
        let s = 400 / (95 + 20);
        let left = (400 - 95 * s) / 2;
        let col = |x: usize| (0..100).all(|y| bar.pixels()[y * 400 + x].alpha() > 0);
        assert!(col(left) && !col(left - 1) && !col(0) && !col(399));
        assert!(left >= 10 * s);
    }

    #[test]
    fn too_small_boxes_say_so() {
        let mut layer = Pixmap::new(20, 20).unwrap();
        let e = draw(&mut layer, "https://example.org", Symbology::Qr).unwrap_err().to_string();
        assert!(e.contains("Code passt nicht in den Kasten"), "{e}");
        assert!(problem("https://example.org", Symbology::Qr, 4.0, 4.0).is_some());
        assert!(problem("https://example.org", Symbology::Qr, 60.0, 60.0).is_none());
        assert!(problem("123", Symbology::Ean13, 200.0, 40.0).unwrap().contains("12 oder 13"));
    }
}
