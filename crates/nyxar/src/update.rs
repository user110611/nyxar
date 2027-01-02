//! Updating nyxar from its GitHub releases.
//!
//! The new version is downloaded, compared with its checksum and started once
//! before it takes the place of the running program.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::OnceLock;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use sha2::{Digest, Sha256};

use crate::i18n::tr;

pub const CURRENT: &str = env!("CARGO_PKG_VERSION");
/// Tells the restarted program which version it replaced.
const UPDATED_FROM: &str = "NYXAR_UPDATED_FROM";
/// Far above the size of any release.
const MAX_BYTES: u64 = 300 << 20;

/// The running program. Looked up before an update moves it.
static EXE: OnceLock<PathBuf> = OnceLock::new();

/// Remembers where the program is and removes what earlier updates left.
pub fn init() {
    let Ok(exe) = std::env::current_exe() else { return };
    #[cfg(unix)]
    let exe = exe.canonicalize().unwrap_or(exe);
    clean(&exe);
    let _ = EXE.set(exe);
}

fn releases() -> String {
    // For trying an update against a local server.
    #[cfg(debug_assertions)]
    if let Ok(url) = std::env::var("NYXAR_RELEASES_URL") {
        return url;
    }
    "https://github.com/nyxar-project/nyxar/releases".into()
}

/// The page that tells what a version brings.
pub fn notes_url(version: &str) -> String {
    format!("{}/tag/v{version}", releases())
}

/// The version this start has just been updated from.
pub fn updated_from() -> Option<String> {
    std::env::var(UPDATED_FROM).ok().filter(|v| v != CURRENT)
}

/// The release file for this computer.
fn asset(version: &str) -> Option<String> {
    let target = if cfg!(all(windows, target_arch = "x86_64")) {
        "x86_64-pc-windows-msvc.zip"
    } else if cfg!(all(target_os = "linux", target_env = "gnu", target_arch = "x86_64")) {
        "x86_64-unknown-linux-gnu.tar.gz"
    } else if cfg!(all(target_os = "linux", target_env = "gnu", target_arch = "aarch64")) {
        "aarch64-unknown-linux-gnu.tar.gz"
    } else if cfg!(all(target_os = "macos", target_arch = "x86_64")) {
        "x86_64-apple-darwin.tar.gz"
    } else if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        "aarch64-apple-darwin.tar.gz"
    } else {
        return None;
    };
    Some(format!("nyxar-v{version}-{target}"))
}

fn numbers(version: &str) -> Option<[u64; 3]> {
    let mut parts = version.split('.').map(|p| p.parse().ok());
    let v = [parts.next()??, parts.next()??, parts.next()??];
    parts.next().is_none().then_some(v)
}

fn is_newer(version: &str, than: &str) -> bool {
    matches!((numbers(version), numbers(than)), (Some(a), Some(b)) if a > b)
}

fn client() -> Result<reqwest::Client> {
    Ok(reqwest::Client::builder()
        .user_agent(concat!("nyxar/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(15))
        .read_timeout(Duration::from_secs(30))
        .build()?)
}

/// The latest version, if it is newer than this one.
pub async fn check() -> Result<Option<String>> {
    Ok(latest(&releases()).await?.filter(|v| is_newer(v, CURRENT)))
}

/// GitHub answers with a redirect to the page of the latest release.
async fn latest(releases: &str) -> Result<Option<String>> {
    let page = client()?.head(format!("{releases}/latest")).send().await?.error_for_status()?;
    let version = page.url().path().rsplit_once("/tag/v").map(|(_, v)| v.to_string());
    // The version becomes a part of links and file names.
    Ok(version.filter(|v| numbers(v).is_some()))
}

/// Puts `version` in place of the running program. `progress` gets percents.
pub async fn install(version: &str, progress: impl Fn(u8)) -> Result<()> {
    let Some(name) = asset(version) else {
        bail!(
            "{}\ncargo install --git https://github.com/nyxar-project/nyxar nyxar --locked --force",
            tr("There is no ready build for this system. Build it from source:", "Для этой системы нет готовой сборки. Соберите из исходников:")
        );
    };
    let archive = download(&format!("{}/download/v{version}/{name}", releases()), progress).await?;
    let exe = EXE.get().context("the path of the program is unknown")?.clone();
    let version = version.to_string();
    tokio::task::spawn_blocking(move || replace(&exe, &unpack(&archive)?, |new| starts(new, &version))).await?
}

async fn download(url: &str, progress: impl Fn(u8)) -> Result<Vec<u8>> {
    let sums = client()?.get(format!("{url}.sha256")).send().await?.error_for_status()?.text().await?;
    let bytes = get(url, |n, size| {
        if let Some(size) = size.filter(|s| *s > 0) {
            progress((n * 100 / size).min(100) as u8);
        }
    })
    .await?;
    if sums.split_whitespace().next().is_none_or(|s| !s.eq_ignore_ascii_case(&checksum(&bytes))) {
        bail!(damaged());
    }
    Ok(bytes)
}

pub fn damaged() -> &'static str {
    tr("The download is damaged, try again.", "Файл скачался с ошибкой, попробуйте ещё раз.")
}

pub fn checksum(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

/// Downloads a file. `progress` gets the bytes so far and the size, if known.
pub async fn get(url: &str, progress: impl Fn(u64, Option<u64>)) -> Result<Vec<u8>> {
    let mut file = client()?.get(url).send().await?.error_for_status()?;
    let size = file.content_length();
    let mut bytes = Vec::new();
    while let Some(chunk) = file.chunk().await? {
        bytes.extend_from_slice(&chunk);
        if bytes.len() as u64 > MAX_BYTES {
            bail!("{url}: too large");
        }
        progress(bytes.len() as u64, size);
    }
    Ok(bytes)
}

/// The program from a release archive.
#[cfg(windows)]
fn unpack(archive: &[u8]) -> Result<Vec<u8>> {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(archive))?;
    for i in 0..zip.len() {
        let file = zip.by_index(i)?;
        if file.name()?.rsplit(['/', '\\']).next() == Some("nyxar.exe") {
            return read_limited(file);
        }
    }
    bail!("no nyxar.exe in the archive")
}

/// The program from a release archive.
#[cfg(not(windows))]
fn unpack(archive: &[u8]) -> Result<Vec<u8>> {
    let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(archive));
    for file in tar.entries()? {
        let file = file?;
        if file.header().entry_type().is_file() && file.path()?.file_name().is_some_and(|n| n == "nyxar") {
            return read_limited(file);
        }
    }
    bail!("no nyxar in the archive")
}

fn read_limited(file: impl Read) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    file.take(MAX_BYTES).read_to_end(&mut out)?;
    Ok(out)
}

/// Checks that the new program works on this system before relying on it.
fn starts(new: &Path, version: &str) -> Result<()> {
    let out = std::process::Command::new(new).arg("--version").stdin(Stdio::null()).output();
    let problem = match out {
        Ok(o) if String::from_utf8_lossy(&o.stdout).trim() == format!("nyxar {version}") => return Ok(()),
        Ok(o) => String::from_utf8_lossy(&o.stderr).trim().to_string(),
        Err(e) => e.to_string(),
    };
    bail!("{} {problem}", tr("The new version does not start on this system, so the old one stays.", "Новая версия не запускается в этой системе, поэтому осталась прежняя."))
}

/// A file next to the program. A running program can be renamed only within
/// its disk.
fn beside(exe: &Path, what: &str) -> PathBuf {
    exe.with_file_name(format!("nyxar-{what}-{}{}", std::process::id(), std::env::consts::EXE_SUFFIX))
}

fn write_program(path: &Path, program: &[u8]) -> std::io::Result<()> {
    std::fs::write(path, program)?;
    #[cfg(unix)]
    std::fs::set_permissions(path, std::os::unix::fs::PermissionsExt::from_mode(0o755))?;
    Ok(())
}

fn replace(exe: &Path, program: &[u8], check: impl Fn(&Path) -> Result<()>) -> Result<()> {
    let new = beside(exe, "new");
    let result = write_program(&new, program)
        .with_context(|| format!("{} {}", tr("Cannot write to", "Нет доступа на запись:"), exe.parent().unwrap_or(exe).display()))
        .and_then(|()| check(&new))
        .and_then(|()| swap(exe, &new));
    if result.is_err() {
        let _ = std::fs::remove_file(&new);
    }
    result
}

/// Windows does not overwrite a running program, but lets it be renamed.
#[cfg(windows)]
fn swap(exe: &Path, new: &Path) -> Result<()> {
    let old = beside(exe, "old");
    let _ = std::fs::remove_file(&old);
    rename(exe, &old)?;
    if let Err(e) = rename(new, exe) {
        std::fs::rename(&old, exe).with_context(|| format!("{} -> {}", old.display(), exe.display()))?;
        return Err(e.into());
    }
    Ok(())
}

/// An antivirus may hold a new file for a moment.
#[cfg(windows)]
fn rename(from: &Path, to: &Path) -> std::io::Result<()> {
    for _ in 0..10 {
        if std::fs::rename(from, to).is_ok() {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    std::fs::rename(from, to)
}

#[cfg(not(windows))]
fn swap(exe: &Path, new: &Path) -> Result<()> {
    Ok(std::fs::rename(new, exe)?)
}

/// Removes replaced programs, once nothing runs them, and downloads that were
/// cut short more than a day ago.
fn clean(exe: &Path) {
    let Some(files) = exe.parent().and_then(|d| d.read_dir().ok()) else { return };
    for file in files.flatten() {
        let name = file.file_name().to_string_lossy().into_owned();
        let ours = |what: &str| {
            let id = name.strip_prefix(what).and_then(|n| n.strip_suffix(std::env::consts::EXE_SUFFIX));
            id.is_some_and(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()))
        };
        let age = || file.metadata().ok()?.modified().ok()?.elapsed().ok();
        if ours("nyxar-old-") || (ours("nyxar-new-") && age().is_some_and(|a| a.as_secs() > 86_400)) {
            let _ = std::fs::remove_file(file.path());
        }
    }
}

/// Starts the installed version in this terminal instead of this one. Returns
/// only if that fails.
pub fn restart(args: &[String]) -> Result<()> {
    let exe = EXE.get().context("the path of the program is unknown")?;
    let mut new = std::process::Command::new(exe);
    new.args(args).env(UPDATED_FROM, CURRENT);
    #[cfg(unix)]
    return Err(std::os::unix::process::CommandExt::exec(&mut new).into());
    // Windows has no exec: this process waits, so the shell does not wake up.
    #[cfg(not(unix))]
    std::process::exit(new.status()?.code().unwrap_or(1));
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("nyxar-update-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// A tiny site: every path with its status line, headers and body.
    fn serve(pages: Vec<(&'static str, String, Vec<u8>)>) -> String {
        let site = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", site.local_addr().unwrap());
        std::thread::spawn(move || {
            for mut c in site.incoming().flatten() {
                let mut head = Vec::new();
                let mut b = [0u8; 1];
                while !head.ends_with(b"\r\n\r\n") && c.read(&mut b).is_ok_and(|n| n > 0) {
                    head.push(b[0]);
                }
                let head = String::from_utf8(head).unwrap();
                let mut words = head.split_whitespace();
                let (method, path) = (words.next().unwrap_or_default(), words.next().unwrap_or_default());
                let (status, body) = match pages.iter().find(|p| p.0 == path) {
                    Some((_, status, body)) => (status.as_str(), &body[..]),
                    None => ("404 Not Found", &b""[..]),
                };
                let _ = c.write_all(format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()).as_bytes());
                if method != "HEAD" {
                    let _ = c.write_all(body);
                }
            }
        });
        url
    }

    #[test]
    fn compares_versions() {
        assert!(is_newer("0.10.0", "0.9.9"));
        assert!(is_newer("1.0.0", "0.9.9"));
        assert!(!is_newer("0.2.0", "0.2.0"));
        assert!(!is_newer("0.1.9", "0.2.0"));
        assert!(!is_newer("0.3.0-beta", "0.2.0"));
        assert!(!is_newer("../../x", "0.2.0"));
    }

    #[tokio::test]
    async fn finds_the_latest_release() {
        let found = |location: &str| serve(vec![("/latest", format!("302 Found\r\nLocation: {location}"), vec![]), ("/tag/v1.2.3", "200 OK".into(), vec![]), ("/tag/v1.2.3-rc", "200 OK".into(), vec![]), ("/", "200 OK".into(), vec![])]);
        assert_eq!(latest(&found("/tag/v1.2.3")).await.unwrap().as_deref(), Some("1.2.3"));
        assert_eq!(latest(&found("/tag/v1.2.3-rc")).await.unwrap(), None);
        // A repository without releases.
        assert_eq!(latest(&found("/")).await.unwrap(), None);
        assert!(latest(&serve(vec![])).await.is_err());
    }

    #[tokio::test]
    async fn downloads_only_what_matches_the_checksum() {
        let good = "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824  nyxar.zip\n";
        let site = serve(vec![
            ("/good", "200 OK".into(), b"hello".to_vec()),
            ("/good.sha256", "200 OK".into(), good.into()),
            ("/bad", "200 OK".into(), b"hell0".to_vec()),
            ("/bad.sha256", "200 OK".into(), good.into()),
            ("/bare", "200 OK".into(), b"hello".to_vec()),
        ]);
        let percent = std::sync::atomic::AtomicU8::new(0);
        let done = |p| percent.store(p, std::sync::atomic::Ordering::Relaxed);
        assert_eq!(download(&format!("{site}/good"), done).await.unwrap(), b"hello");
        assert_eq!(percent.into_inner(), 100);
        assert!(download(&format!("{site}/bad"), |_| {}).await.is_err());
        assert!(download(&format!("{site}/bare"), |_| {}).await.is_err());
    }

    #[cfg(windows)]
    fn pack(name: &str, content: &[u8]) -> Vec<u8> {
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for (n, c) in [("dir/README.md", &b"text"[..]), (name, content)] {
            zip.start_file(n, zip::write::SimpleFileOptions::default()).unwrap();
            zip.write_all(c).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    #[cfg(not(windows))]
    fn pack(name: &str, content: &[u8]) -> Vec<u8> {
        let mut tar = tar::Builder::new(flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast()));
        for (n, c) in [("dir/README.md", &b"text"[..]), (name, content)] {
            let mut head = tar::Header::new_gnu();
            head.set_size(c.len() as u64);
            tar.append_data(&mut head, n, c).unwrap();
        }
        tar.into_inner().unwrap().finish().unwrap()
    }

    #[test]
    fn unpacks_the_program() {
        let name = format!("dir/nyxar{}", std::env::consts::EXE_SUFFIX);
        assert_eq!(unpack(&pack(&name, b"program")).unwrap(), b"program");
        assert!(unpack(&pack("dir/other", b"program")).is_err());
        assert!(unpack(b"not an archive").is_err());
    }

    #[test]
    fn replaces_the_program_or_leaves_it() {
        let dir = temp("replace");
        let exe = dir.join(format!("nyxar{}", std::env::consts::EXE_SUFFIX));
        std::fs::write(&exe, "old").unwrap();
        assert!(replace(&exe, b"broken", |_| bail!("does not start")).is_err());
        assert_eq!(std::fs::read(&exe).unwrap(), b"old");
        assert_eq!(dir.read_dir().unwrap().count(), 1);

        replace(&exe, b"new", |_| Ok(())).unwrap();
        assert_eq!(std::fs::read(&exe).unwrap(), b"new");
        // Someone else's files stay.
        std::fs::write(dir.join("nyxar-old-notes.txt"), "").unwrap();
        clean(&exe);
        assert_eq!(dir.read_dir().unwrap().count(), 2);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
