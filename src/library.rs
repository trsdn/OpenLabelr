//! Templates are plain JSON files in one folder; pictures live in `images/`.

use crate::model::{Kind, Label};
use anyhow::Context;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};

#[derive(Clone)]
pub struct Library {
    pub dir: PathBuf,
}

/// Template names become file names, so path characters are replaced.
pub fn safe_name(name: &str) -> anyhow::Result<String> {
    let clean: String = name
        .trim()
        .chars()
        .map(|c| if c.is_control() || "/\\:".contains(c) { '-' } else { c })
        .collect();
    let clean = clean.trim_start_matches('.').trim().to_string();
    anyhow::ensure!(!clean.is_empty(), "Name fehlt");
    Ok(clean)
}

/// A bare file name: one path component, nothing that leads elsewhere.
pub fn is_plain_name(file: &str) -> bool {
    let mut parts = Path::new(file).components();
    matches!((parts.next(), parts.next()), (Some(std::path::Component::Normal(p)), None) if p == file)
}

impl Library {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Library { dir: dir.into() }
    }

    /// `OPENLABELR_LIBRARY`, else the configured folder, else `~/Documents/OpenLabelr`.
    pub fn open_default() -> Self {
        let dir = std::env::var_os("OPENLABELR_LIBRARY")
            .map(PathBuf::from)
            .or_else(|| crate::settings::Settings::load().library.map(PathBuf::from))
            .unwrap_or_else(|| dirs::document_dir().unwrap_or_default().join("OpenLabelr"));
        Library::new(dir)
    }

    pub fn image_dir(&self) -> PathBuf {
        self.dir.join("images")
    }

    fn path(&self, name: &str) -> anyhow::Result<PathBuf> {
        Ok(self.dir.join(format!("{}.json", safe_name(name)?)))
    }

    pub fn list(&self) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(&self.dir)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x == "json"))
            .filter_map(|p| p.file_stem().map(|s| s.to_string_lossy().into_owned()))
            .collect();
        names.sort_by_key(|n| n.to_lowercase());
        names
    }

    pub fn exists(&self, name: &str) -> bool {
        self.path(name).is_ok_and(|p| p.exists())
    }

    pub fn load(&self, name: &str) -> anyhow::Result<Label> {
        let path = self.path(name)?;
        let json = std::fs::read_to_string(&path).with_context(|| format!("Vorlage „{name}“ nicht gefunden"))?;
        serde_json::from_str(&json).with_context(|| format!("Vorlage „{name}“ ist beschädigt"))
    }

    pub fn save(&self, name: &str, label: &Label) -> anyhow::Result<String> {
        label.validate()?;
        let mut label = label.clone();
        // Pictures from elsewhere are copied in, so templates stay self-contained.
        for o in &mut label.objects {
            if let Kind::Image { file, .. } = &mut o.kind {
                if Path::new(file.as_str()).is_absolute() {
                    *file = self.add_image(Path::new(file.as_str()))?;
                }
            }
        }
        std::fs::create_dir_all(&self.dir)?;
        std::fs::write(self.path(name)?, serde_json::to_string_pretty(&label)?)?;
        safe_name(name)
    }

    pub fn delete(&self, name: &str) -> anyhow::Result<()> {
        std::fs::remove_file(self.path(name)?).with_context(|| format!("Vorlage „{name}“ nicht gelöscht"))
    }

    /// Give a template another name; an existing template is never overwritten.
    /// Returns the name as stored.
    pub fn rename(&self, old: &str, new: &str) -> anyhow::Result<String> {
        let (from, to) = (self.path(old)?, self.path(new)?);
        anyhow::ensure!(from.exists(), "Vorlage „{old}“ nicht gefunden");
        let clean = safe_name(new)?;
        // A change of letter case alone is the same file on a case-insensitive disk.
        let same_file = safe_name(old)?.to_lowercase() == clean.to_lowercase();
        anyhow::ensure!(same_file || !to.exists(), "Eine Vorlage „{clean}“ gibt es schon");
        std::fs::rename(&from, &to).with_context(|| format!("Vorlage „{old}“ nicht umbenannt"))?;
        Ok(clean)
    }

    /// Store picture bytes under a content hash and return the file name.
    pub fn add_image_bytes(&self, bytes: &[u8], extension: &str) -> anyhow::Result<String> {
        let mut hasher = DefaultHasher::new();
        bytes.hash(&mut hasher);
        let name = format!("{:016x}.{}", hasher.finish(), extension.to_lowercase());
        std::fs::create_dir_all(self.image_dir())?;
        let path = self.image_dir().join(&name);
        if !path.exists() {
            std::fs::write(path, bytes)?;
        }
        Ok(name)
    }

    /// Import a picture or the first page of a PDF.
    pub fn add_image(&self, source: &Path) -> anyhow::Result<String> {
        let ext = source.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        if ext == "pdf" {
            return self.add_image_bytes(&rasterize_pdf(source)?, "png");
        }
        let bytes = std::fs::read(source).with_context(|| format!("{} nicht lesbar", source.display()))?;
        image::load_from_memory(&bytes).with_context(|| format!("{} ist kein unterstütztes Bild", source.display()))?;
        self.add_image_bytes(&bytes, if ext.is_empty() { "png" } else { &ext })
    }

    /// Import every page of a PDF as its own picture, in page order. Without the bundled
    /// `openlabelr-pdf` helper only the first page is imported (Quick Look).
    pub fn add_pdf_pages(&self, source: &Path) -> anyhow::Result<Vec<String>> {
        let Some(helper) = helper_for(&std::env::current_exe()?) else {
            return Ok(vec![self.add_image_bytes(&rasterize_pdf(source)?, "png")?]);
        };
        let tmp = std::env::temp_dir().join(format!("openlabelr-pages-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp)?;
        let result: anyhow::Result<Vec<String>> = (|| {
            let out = std::process::Command::new(&helper).arg(source).arg(&tmp).output().context("openlabelr-pdf nicht startbar")?;
            anyhow::ensure!(out.status.success(), "PDF konnte nicht gerendert werden: {}", String::from_utf8_lossy(&out.stderr).trim());
            pages_in_order(&tmp)?
                .iter()
                .map(|page| {
                    let img = image::open(page).context("PDF konnte nicht gerendert werden")?;
                    let mut out = std::io::Cursor::new(Vec::new());
                    crop_white(&img).write_to(&mut out, image::ImageFormat::Png)?;
                    self.add_image_bytes(&out.into_inner(), "png")
                })
                .collect()
        })();
        let _ = std::fs::remove_dir_all(&tmp);
        result
    }
}

/// The page renderer bundled next to the app executable, if there is one.
fn helper_for(exe: &Path) -> Option<PathBuf> {
    let helper = exe.with_file_name("openlabelr-pdf");
    helper.is_file().then_some(helper)
}

/// The PNG files the helper wrote, sorted by name (`page-0001.png` sorts in page order).
fn pages_in_order(dir: &Path) -> anyhow::Result<Vec<PathBuf>> {
    let mut pages: Vec<PathBuf> = std::fs::read_dir(dir)?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "png"))
        .collect();
    pages.sort();
    anyhow::ensure!(!pages.is_empty(), "PDF hat keine Seiten");
    Ok(pages)
}

/// Rasterise page 1 with Quick Look and cut off the white border.
fn rasterize_pdf(source: &Path) -> anyhow::Result<Vec<u8>> {
    let tmp = std::env::temp_dir().join(format!("openlabelr-pdf-{}", std::process::id()));
    std::fs::create_dir_all(&tmp)?;
    let status = std::process::Command::new("/usr/bin/qlmanage")
        .args(["-t", "-s", "3000", "-o"])
        .arg(&tmp)
        .arg(source)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
    let result = (|| {
        anyhow::ensure!(status?.success(), "PDF konnte nicht gerendert werden");
        let file = source.file_name().context("PDF ohne Dateiname")?.to_string_lossy().into_owned();
        let img = image::open(tmp.join(format!("{file}.png"))).context("PDF konnte nicht gerendert werden")?;
        let cropped = crop_white(&img);
        let mut out = std::io::Cursor::new(Vec::new());
        cropped.write_to(&mut out, image::ImageFormat::Png)?;
        Ok(out.into_inner())
    })();
    let _ = std::fs::remove_dir_all(&tmp);
    result
}

fn crop_white(img: &image::DynamicImage) -> image::DynamicImage {
    let rgba = img.to_rgba8();
    let (mut l, mut t, mut r, mut b) = (rgba.width(), rgba.height(), 0, 0);
    for (x, y, p) in rgba.enumerate_pixels() {
        if p[3] > 20 && (p[0] < 245 || p[1] < 245 || p[2] < 245) {
            (l, t, r, b) = (l.min(x), t.min(y), r.max(x), b.max(y));
        }
    }
    if r < l || b < t {
        return img.clone();
    }
    let pad = 8;
    let (x, y) = (l.saturating_sub(pad), t.saturating_sub(pad));
    img.crop_imm(x, y, (r + pad).min(rgba.width() - 1) - x + 1, (b + pad).min(rgba.height() - 1) - y + 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_cannot_leave_the_folder() {
        assert_eq!(safe_name("../../etc/x").unwrap(), "-..-etc-x");
        assert!(safe_name("  ..  ").is_err());
    }

    #[test]
    fn save_load_list_delete() {
        let dir = std::env::temp_dir().join(format!("ol-lib-{}", std::process::id()));
        let lib = Library::new(&dir);
        let label = Label::text("29x90", "Gläser").unwrap();
        lib.save("Gläser", &label).unwrap();
        assert_eq!(lib.list(), ["Gläser"]);
        assert_eq!(lib.load("Gläser").unwrap(), label);
        lib.delete("Gläser").unwrap();
        assert!(lib.list().is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn rename_keeps_content_and_refuses_to_overwrite() {
        let dir = std::env::temp_dir().join(format!("ol-lib-rename-{}", std::process::id()));
        let lib = Library::new(&dir);
        let (a, b) = (Label::text("29x90", "A").unwrap(), Label::text("29x90", "B").unwrap());
        lib.save("Alt", &a).unwrap();
        lib.save("Belegt", &b).unwrap();
        assert_eq!(lib.rename("Alt", " Neu/1 ").unwrap(), "Neu-1");
        assert_eq!(lib.list(), ["Belegt", "Neu-1"]);
        assert_eq!(lib.load("Neu-1").unwrap(), a);
        let err = lib.rename("Neu-1", "Belegt").unwrap_err().to_string();
        assert!(err.contains("gibt es schon"), "{err}");
        assert_eq!(lib.load("Belegt").unwrap(), b, "the other template stays untouched");
        assert!(lib.rename("Neu-1", "  ").is_err());
        assert!(lib.rename("Fehlt", "X").is_err());
        assert_eq!(lib.rename("Neu-1", "neu-1").unwrap(), "neu-1", "case-only change is allowed");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn page_helper_is_used_only_when_bundled() {
        let dir = std::env::temp_dir().join(format!("ol-lib-helper-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("openlabelr");
        assert!(helper_for(&exe).is_none());
        std::fs::write(dir.join("openlabelr-pdf"), b"").unwrap();
        assert_eq!(helper_for(&exe), Some(dir.join("openlabelr-pdf")));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn pages_are_taken_in_order_and_empty_output_is_an_error() {
        let dir = std::env::temp_dir().join(format!("ol-lib-pages-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert!(pages_in_order(&dir).is_err());
        for name in ["page-0010.png", "page-0002.png", "page-0001.png", "notes.txt"] {
            std::fs::write(dir.join(name), b"").unwrap();
        }
        let names: Vec<String> = pages_in_order(&dir).unwrap().iter().map(|p| p.file_name().unwrap().to_string_lossy().into_owned()).collect();
        assert_eq!(names, ["page-0001.png", "page-0002.png", "page-0010.png"]);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
