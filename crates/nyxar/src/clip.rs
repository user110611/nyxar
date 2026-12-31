//! The system clipboard and screenshots.

use std::path::PathBuf;
use std::sync::Mutex;

use anyhow::{Result, anyhow, bail};
use arboard::Clipboard;

use crate::attach::{Image, has_image_extension};
use crate::i18n::tr;

pub enum Clip {
    Image(Image),
    /// Copied files: pictures among them, and the others.
    Files(Vec<Image>, Vec<PathBuf>),
    Text(String),
    Empty,
}

/// Runs `f` on the clipboard. It stays open for the life of the process: on
/// Linux the copied text belongs to the program that copied it.
fn with<T>(f: impl FnOnce(&mut Clipboard) -> T) -> Result<T> {
    static CLIPBOARD: Mutex<Option<Clipboard>> = Mutex::new(None);
    let mut slot = CLIPBOARD.lock().unwrap_or_else(|e| e.into_inner());
    if slot.is_none() {
        *slot = Some(Clipboard::new().map_err(|e| anyhow!("{}: {e}", tr("No clipboard", "Буфер обмена недоступен")))?);
    }
    slot.as_mut().map(f).ok_or_else(|| anyhow!("no clipboard"))
}

pub fn copy(text: &str) -> Result<()> {
    with(|c| c.set_text(text))?.map_err(|e| anyhow!("{e}"))
}

/// Reads the clipboard. Office apps put text and a picture of it there at
/// once; `prefer_image` says which one the user is after.
pub fn read(prefer_image: bool) -> Result<Clip> {
    let files: Vec<PathBuf> = with(|c| c.get().file_list())?.unwrap_or_default();
    if !files.is_empty() {
        let (images, others): (Vec<_>, Vec<_>) = files.into_iter().partition(|p| has_image_extension(p));
        return Ok(Clip::Files(images.iter().map(|p| Image::from_path(p)).collect::<Result<_>>()?, others));
    }
    let text = with(|c| c.get_text())?.ok().filter(|t| !t.is_empty());
    if !prefer_image && let Some(t) = text {
        return Ok(Clip::Text(t));
    }
    if let Ok(p) = with(|c| c.get_image())? {
        return Ok(Clip::Image(Image::from_rgba(p.width, p.height, p.bytes.into_owned())?));
    }
    Ok(text.map_or(Clip::Empty, Clip::Text))
}

/// The text on the clipboard. An error if another program holds it right now.
pub fn text() -> Result<Option<String>> {
    match with(|c| c.get_text())? {
        Ok(t) => Ok(Some(t)),
        Err(arboard::Error::ClipboardOccupied) => bail!("the clipboard is busy"),
        Err(_) => Ok(None),
    }
}

/// A number that grows with every clipboard change, where the system has one.
pub fn change_count() -> Option<u32> {
    #[cfg(windows)]
    return clipboard_win::raw::seq_num().map(|n| n.get());
    #[cfg(not(windows))]
    None
}

/// Whether the clipboard holds a picture, without reading it.
pub fn has_image() -> bool {
    #[cfg(windows)]
    return clipboard_win::raw::is_format_avail(clipboard_win::formats::CF_DIB);
    #[cfg(not(windows))]
    false
}

/// Whether there is a picture and nothing that a terminal would paste.
pub fn has_only_image() -> bool {
    #[cfg(windows)]
    {
        use clipboard_win::formats::{CF_HDROP, CF_UNICODETEXT};
        has_image() && ![CF_HDROP, CF_UNICODETEXT].into_iter().any(clipboard_win::raw::is_format_avail)
    }
    #[cfg(not(windows))]
    false
}

/// Lets the user select a part of the screen. None when they cancel.
#[cfg(windows)]
pub async fn screenshot() -> Result<Option<Image>> {
    use std::time::Duration;

    let mut seen = change_count();
    // The system snipping tool puts the picture on the clipboard.
    let started = tokio::process::Command::new("explorer.exe").arg("ms-screenclip:").spawn();
    if let Err(e) = started {
        bail!("ms-screenclip: {e}");
    }
    for _ in 0..240 {
        tokio::time::sleep(Duration::from_millis(250)).await;
        let now = change_count();
        if now == seen {
            continue;
        }
        seen = now;
        // The picture may land a moment after the first change.
        tokio::time::sleep(Duration::from_millis(150)).await;
        if has_image()
            && let Clip::Image(image) = tokio::task::spawn_blocking(|| read(true)).await??
        {
            return Ok(Some(image));
        }
    }
    Ok(None)
}

/// Lets the user select a part of the screen. None when they cancel.
#[cfg(not(windows))]
pub async fn screenshot() -> Result<Option<Image>> {
    let file = std::env::temp_dir().join(format!("nyxar-shot-{}.png", std::process::id()));
    let _ = std::fs::remove_file(&file);
    let path = file.display().to_string();
    let grim = format!("grim -g \"$(slurp)\" '{path}'");
    let tools: &[(&str, &[&str])] = if cfg!(target_os = "macos") {
        &[("screencapture", &["-i", &path])]
    } else {
        &[
            ("sh", &["-c", &grim]),
            ("gnome-screenshot", &["-a", "-f", &path]),
            ("spectacle", &["-r", "-b", "-n", "-o", &path]),
            ("maim", &["-s", &path]),
            ("scrot", &["-s", &path]),
        ]
    };
    let mut ran = false;
    for (tool, args) in tools {
        // `sh` always starts, so look for the tool it needs.
        if *tool == "sh" && !on_path("grim") {
            continue;
        }
        let Ok(out) = tokio::process::Command::new(tool).args(*args).output().await else { continue };
        ran = true;
        if out.status.success() {
            break;
        }
    }
    if !ran {
        bail!(tr(
            "No screenshot tool found; install grim and slurp, gnome-screenshot, spectacle, maim or scrot",
            "Не найдена программа для скриншотов: установите grim и slurp, gnome-screenshot, spectacle, maim или scrot",
        ));
    }
    let image = if file.exists() { Some(Image::from_path(&file)?) } else { None };
    let _ = std::fs::remove_file(&file);
    Ok(image)
}

#[cfg(not(windows))]
fn on_path(tool: &str) -> bool {
    std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| d.join(tool).is_file()))
}
