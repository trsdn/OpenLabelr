//! Updates from the GitHub releases, as the other Open* apps do it: look at most once a day,
//! fetch the disk image, accept it only when it is signed like the running app and Gatekeeper
//! takes it, swap the bundle and start again.

use anyhow::Context;
use serde::Deserialize;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

const LATEST: &str = "https://api.github.com/repos/trsdn/OpenLabelr/releases/latest";
pub const RELEASES: &str = "https://github.com/trsdn/OpenLabelr/releases";
const APP: &str = "OpenLabelr.app";
/// Looked for at most once a day; the app wakes hourly to see whether the day is over, because
/// a plain 24-hour timer does not run while the Mac sleeps.
const DAY: i64 = 24 * 60 * 60;
pub const WAKE: Duration = Duration::from_secs(60 * 60);
/// A disk image is some 20 MB; far more than that is not ours.
const MAX_IMAGE: u64 = 400 * 1024 * 1024;

pub fn current() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// A release newer than the running app.
#[derive(Clone, PartialEq, Debug)]
pub struct Available {
    pub version: String,
    /// The disk image; a release without one can only be opened in the browser.
    pub image: Option<String>,
    pub page: String,
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    html_url: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
}

/// Numeric, part by part, so 0.10.0 is newer than 0.9.3. Anything but dotted numbers is not newer.
pub fn newer(candidate: &str, current: &str) -> bool {
    let parts = |v: &str| v.split('.').map(|p| p.parse::<u64>().ok()).collect::<Option<Vec<_>>>().filter(|p| !p.is_empty());
    let (Some(new), Some(old)) = (parts(candidate), parts(current)) else { return false };
    let at = |v: &[u64], i: usize| v.get(i).copied().unwrap_or(0);
    (0..new.len().max(old.len())).map(|i| (at(&new, i), at(&old, i))).find(|(n, o)| n != o).is_some_and(|(n, o)| n > o)
}

/// What GitHub's answer for the latest release means for a copy of version `current`.
pub fn parse(body: &str, current: &str) -> anyhow::Result<Option<Available>> {
    let release: Release = serde_json::from_str(body).context("Antwort von GitHub nicht lesbar")?;
    let version = release.tag_name.strip_prefix('v').unwrap_or(&release.tag_name).to_string();
    if release.draft || release.prerelease || !newer(&version, current) {
        return Ok(None);
    }
    let names = [format!("OpenLabelr-v{version}-macOS-arm64.dmg"), format!("OpenLabelr-{version}.dmg")];
    let image = names.iter().find_map(|n| release.assets.iter().find(|a| &a.name == n)).map(|a| a.browser_download_url.clone());
    // Only our own releases are fetched, whatever the answer names.
    let image = image.filter(|url| url.starts_with("https://github.com/trsdn/OpenLabelr/releases/download/"));
    Ok(Some(Available { version, image, page: release.html_url }))
}

fn agent(seconds: u64) -> ureq::Agent {
    ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(seconds))).http_status_as_error(false).build().new_agent()
}

/// Ask GitHub for a newer release.
pub fn check() -> anyhow::Result<Option<Available>> {
    let mut response = agent(20).get(LATEST).header("Accept", "application/vnd.github+json").header("User-Agent", "OpenLabelr").call().context("GitHub nicht erreichbar")?;
    let status = response.status();
    // A repository without a release answers 404: nothing newer.
    if status.as_u16() == 404 {
        return Ok(None);
    }
    anyhow::ensure!(status.is_success(), "GitHub meldet {status}");
    parse(&response.body_mut().read_to_string()?, current())
}

/// Whether the daily look is due; `last` and `now` in seconds since 1970.
pub fn due(last: Option<i64>, now: i64) -> bool {
    last.is_none_or(|last| now - last >= DAY || now < last)
}

pub fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

/// The bundle this program runs from, if it does (a `cargo run` build has none).
pub fn bundle() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?.canonicalize().ok()?;
    let bundle = exe.parent()?.parent()?.parent()?;
    (bundle.extension()? == "app" && exe.parent()?.ends_with("Contents/MacOS")).then(|| bundle.to_path_buf())
}

fn run(program: &str, args: &[&std::ffi::OsStr]) -> anyhow::Result<String> {
    let out = Command::new(program).args(args).output().with_context(|| format!("{program} nicht ausführbar"))?;
    let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    anyhow::ensure!(out.status.success(), "{program}: {}", text.trim().lines().last().unwrap_or("fehlgeschlagen"));
    Ok(text)
}

/// What a release of OpenLabelr has to be: this app, signed with the Developer ID of its
/// publisher. `codesign` checks it against the certificate chain; nothing it prints is parsed.
const REQUIREMENT: &str = "=anchor apple generic and identifier \"app.openlabelr\" and certificate 1[field.1.2.840.113635.100.6.2.6] exists and certificate leaf[field.1.2.840.113635.100.6.1.13] exists and certificate leaf[subject.OU] = \"G69Z5BNY97\"";

/// Whether a bundle is intact and a release as `REQUIREMENT` describes it.
fn trusted(bundle: &Path) -> anyhow::Result<()> {
    run("/usr/bin/codesign", &["--verify".as_ref(), "--deep".as_ref(), "--strict".as_ref(), "-R".as_ref(), REQUIREMENT.as_ref(), bundle.as_os_str()]).map(|_| ())
}

/// The version a bundle states in its (signed) Info.plist.
fn bundle_version(bundle: &Path) -> anyhow::Result<String> {
    let plist = bundle.join("Contents/Info.plist");
    Ok(run("/usr/bin/plutil", &["-extract".as_ref(), "CFBundleShortVersionString".as_ref(), "raw".as_ref(), "-o".as_ref(), "-".as_ref(), plist.as_os_str()])?.trim().to_string())
}

/// A fetched bundle may replace this app when it is the announced version and newer than this one:
/// an old release, however well signed, is not put back.
fn version_fits(found: &str, announced: &str, current: &str) -> bool {
    found == announced && newer(found, current)
}

/// Unmounts the disk image when the installation ends, however it ends.
struct Mounted(PathBuf);

impl Drop for Mounted {
    fn drop(&mut self) {
        let _ = Command::new("/usr/bin/hdiutil").args(["detach", "-quiet", "-force"]).arg(&self.0).output();
    }
}

/// Fetch the release, check it and put it in place of the running bundle. The caller quits
/// afterwards; `relaunch` starts the new copy once this one is gone.
pub fn install(update: &Available) -> anyhow::Result<()> {
    let url = update.image.as_deref().context("Diese Version hat kein Installationspaket; bitte von der Release-Seite laden")?;
    let bundle = bundle().context("Diese Kopie läuft nicht als App und kann sich nicht selbst ersetzen")?;
    // Only a released copy replaces itself; one built on one's own Mac is left alone.
    trusted(&bundle).context("Diese Kopie ist selbst gebaut (keine veröffentlichte Version) und wird nicht automatisch ersetzt; bitte von der Release-Seite laden")?;

    let work = std::env::temp_dir().join(format!("openlabelr-update-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&work);
    std::fs::create_dir_all(&work)?;
    let result = replace(url, &update.version, &bundle, &work);
    let _ = std::fs::remove_dir_all(&work);
    result
}

fn replace(url: &str, version: &str, bundle: &Path, work: &Path) -> anyhow::Result<()> {
    let image = work.join("OpenLabelr.dmg");
    let mut response = agent(600).get(url).header("User-Agent", "OpenLabelr").call().context("Download fehlgeschlagen")?;
    anyhow::ensure!(response.status().is_success(), "Download: GitHub meldet {}", response.status());
    let mut file = std::fs::File::create(&image)?;
    let copied = std::io::copy(&mut std::io::Read::take(response.body_mut().as_reader(), MAX_IMAGE + 1), &mut file)?;
    anyhow::ensure!(copied <= MAX_IMAGE, "Das Installationspaket ist unerwartet groß");
    drop(file);

    let mount = work.join("mnt");
    run("/usr/bin/hdiutil", &["attach".as_ref(), "-nobrowse".as_ref(), "-readonly".as_ref(), "-noautoopen".as_ref(), "-mountpoint".as_ref(), mount.as_os_str(), image.as_os_str()])?;
    let _mounted = Mounted(mount.clone());
    let fresh = mount.join(APP);
    anyhow::ensure!(fresh.is_dir() && !fresh.is_symlink(), "Im Installationspaket fehlt {APP}");

    // Copy beside the old bundle (the same volume) and check that copy, the very files that
    // will run, then swap by renaming: at no moment is there half an app.
    let parent = bundle.parent().context("App ohne Ordner")?;
    let (staged, old) = (parent.join(".OpenLabelr.update.app"), parent.join(".OpenLabelr.old.app"));
    let _ = std::fs::remove_dir_all(&staged);
    let _ = std::fs::remove_dir_all(&old);
    run("/usr/bin/ditto", &[fresh.as_os_str(), staged.as_os_str()]).context("Die neue Version ließ sich nicht neben die alte kopieren (fehlen Schreibrechte für den Ordner?)")?;
    let checked = (|| {
        trusted(&staged).context("Das Update ist nicht wie OpenLabelr signiert und wird nicht installiert")?;
        run("/usr/sbin/spctl", &["--assess".as_ref(), "--type".as_ref(), "execute".as_ref(), staged.as_os_str()]).context("Gatekeeper lehnt das Update ab")?;
        let found = bundle_version(&staged)?;
        anyhow::ensure!(version_fits(&found, version, current()), "Das Paket enthält Version {found} statt {version} und wird nicht installiert");
        Ok(())
    })();
    if let Err(e) = checked {
        let _ = std::fs::remove_dir_all(&staged);
        return Err(e);
    }
    std::fs::rename(bundle, &old).context("Die alte Version ließ sich nicht beiseitelegen")?;
    if let Err(e) = std::fs::rename(&staged, bundle) {
        // Put the old one back rather than leave nothing.
        let _ = std::fs::rename(&old, bundle);
        let _ = std::fs::remove_dir_all(&staged);
        return Err(e).context("Die neue Version ließ sich nicht einsetzen");
    }
    let _ = std::fs::remove_dir_all(&old);
    Ok(())
}

/// Start the app again once this process has ended.
pub fn relaunch() {
    let Some(bundle) = bundle() else { return };
    let script = format!("while kill -0 {} 2>/dev/null; do sleep 0.2; done; open \"$0\"", std::process::id());
    let _ = Command::new("/bin/sh").arg("-c").arg(script).arg(bundle).spawn();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_by_number() {
        assert!(newer("0.10.0", "0.9.3") && newer("1.0", "0.9.9") && newer("0.2.1", "0.2"));
        assert!(!newer("0.2.0", "0.2.0") && !newer("0.1.9", "0.2.0") && !newer("0.2", "0.2.0"));
        assert!(!newer("1.0-beta", "0.1.0") && !newer("", "0.1.0") && !newer("1..0", "0.1.0"));
    }

    fn release(tag: &str, extra: &str, assets: &str) -> String {
        format!(r#"{{"tag_name":"{tag}","html_url":"https://github.com/trsdn/OpenLabelr/releases/tag/{tag}"{extra},"assets":[{assets}]}}"#)
    }

    fn asset(name: &str, url: &str) -> String {
        format!(r#"{{"name":"{name}","browser_download_url":"{url}"}}"#)
    }

    #[test]
    fn a_newer_release_offers_its_disk_image_and_nothing_else() {
        let base = "https://github.com/trsdn/OpenLabelr/releases/download/v0.3.0";
        let assets = [asset("OpenLabelr-v0.3.0-macOS-arm64.zip", &format!("{base}/a.zip")), asset("OpenLabelr-0.3.0.dmg", &format!("{base}/OpenLabelr-0.3.0.dmg"))].join(",");
        let found = parse(&release("v0.3.0", "", &assets), "0.2.0").unwrap().unwrap();
        assert_eq!((found.version.as_str(), found.image.as_deref()), ("0.3.0", Some(&*format!("{base}/OpenLabelr-0.3.0.dmg"))));
        assert!(found.page.ends_with("/tag/v0.3.0"));
        // The same or an older release, a draft and a prerelease are no update.
        assert_eq!(parse(&release("v0.3.0", "", &assets), "0.3.0").unwrap(), None);
        assert_eq!(parse(&release("v0.3.0", r#","draft":true"#, &assets), "0.2.0").unwrap(), None);
        assert_eq!(parse(&release("v0.3.0", r#","prerelease":true"#, &assets), "0.2.0").unwrap(), None);
        // Without a disk image, or with one that lives elsewhere, there is only the page.
        assert_eq!(parse(&release("v0.3.0", "", ""), "0.2.0").unwrap().unwrap().image, None);
        let elsewhere = asset("OpenLabelr-0.3.0.dmg", "https://example.com/OpenLabelr-0.3.0.dmg");
        assert_eq!(parse(&release("v0.3.0", "", &elsewhere), "0.2.0").unwrap().unwrap().image, None);
        assert!(parse("not json", "0.2.0").is_err());
    }

    #[test]
    fn the_daily_look_is_due_after_a_day_or_a_clock_set_back() {
        assert!(due(None, 1_000_000));
        assert!(!due(Some(1_000_000), 1_000_000 + DAY - 1));
        assert!(due(Some(1_000_000), 1_000_000 + DAY));
        assert!(due(Some(1_000_000), 999_000));
    }

    #[test]
    fn a_fetched_bundle_must_be_the_announced_version_and_newer() {
        assert!(version_fits("0.3.0", "0.3.0", "0.2.0"));
        assert!(!version_fits("0.1.0", "0.3.0", "0.2.0"), "an old release under a new tag");
        assert!(!version_fits("0.2.0", "0.2.0", "0.2.0") && !version_fits("0.1.0", "0.1.0", "0.2.0"));
    }

    /// The installed copy is signed with the publisher's Developer ID on the developer's Mac only.
    #[test]
    fn the_requirement_takes_a_release_and_no_ad_hoc_or_foreign_bundle() {
        let installed = Path::new("/Applications/OpenLabelr.app");
        if installed.is_dir() && run("/usr/bin/codesign", &["-dv".as_ref(), installed.as_os_str()]).is_ok_and(|t| t.contains("TeamIdentifier=G69Z5BNY97")) {
            trusted(installed).unwrap();
            assert!(!bundle_version(installed).unwrap().is_empty());
        }
        // Apple's own apps are well signed, but not ours.
        assert!(trusted(Path::new("/System/Applications/Calculator.app")).is_err());
        assert!(trusted(Path::new("/nonexistent.app")).is_err());
    }
}
