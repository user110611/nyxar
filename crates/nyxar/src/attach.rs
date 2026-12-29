//! Things attached to a prompt: large pastes and images.
//!
//! An attachment sits in the editor as one private-use character (a "chip"),
//! so the cursor steps over it and backspace removes it whole. Chips are never
//! dropped while nyxar runs, which keeps recalled and queued prompts complete.

use std::borrow::Cow;
use std::io::Cursor;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use base64::Engine;
use image::{DynamicImage, ImageFormat, ImageReader, RgbaImage};
use serde_json::{Value, json};

use crate::i18n::{plural, tr};

/// Chips live at the end of plane 16, away from icon fonts and SF Symbols.
const CHIP_FIRST: u32 = 0x10_E000;
const CHIP_LAST: u32 = 0x10_FFFD;

/// Claude scales larger images down to this long edge anyway.
const MAX_EDGE: u32 = 2576;
/// Raw bytes that stay under the strictest common limit, 5 MB of base64.
const MAX_BYTES: usize = 3_700_000;

pub fn is_chip(c: char) -> bool {
    (CHIP_FIRST..=CHIP_LAST).contains(&(c as u32))
}

/// An image ready to send: a supported format within the size limits.
#[derive(Clone, Debug)]
pub struct Image {
    pub media_type: &'static str,
    pub data: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

impl Image {
    pub fn from_path(path: &Path) -> Result<Self> {
        let bytes = std::fs::read(path).with_context(|| format!("{}", path.display()))?;
        Self::from_bytes(bytes).with_context(|| format!("{}", path.display()))
    }

    /// Reads an encoded image. One that already fits is sent untouched.
    pub fn from_bytes(bytes: Vec<u8>) -> Result<Self> {
        let format = image::guess_format(&bytes).context("not an image nyxar can read")?;
        let reader = || ImageReader::with_format(Cursor::new(&bytes), format);
        let (width, height) = reader().into_dimensions().context("the image is damaged")?;
        let media_type = match format {
            ImageFormat::Png => Some("image/png"),
            ImageFormat::Jpeg => Some("image/jpeg"),
            ImageFormat::Gif => Some("image/gif"),
            ImageFormat::WebP => Some("image/webp"),
            _ => None,
        };
        if let Some(media_type) = media_type
            && width.max(height) <= MAX_EDGE
            && bytes.len() <= MAX_BYTES
        {
            return Ok(Self { media_type, data: bytes, width, height });
        }
        Self::encode(reader().decode().context("the image is damaged")?)
    }

    /// Takes raw pixels, as the clipboard gives them.
    pub fn from_rgba(width: usize, height: usize, pixels: Vec<u8>) -> Result<Self> {
        let img = RgbaImage::from_raw(width as u32, height as u32, pixels).context("the image is damaged")?;
        Self::encode(img.into())
    }

    fn encode(mut img: DynamicImage) -> Result<Self> {
        if img.width().max(img.height()) > MAX_EDGE {
            img = img.resize(MAX_EDGE, MAX_EDGE, image::imageops::FilterType::CatmullRom);
        }
        // Screenshots have no real transparency, and RGB is smaller.
        let img = DynamicImage::from(img.to_rgb8());
        let (width, height) = (img.width(), img.height());
        let mut data = Vec::new();
        img.write_to(&mut Cursor::new(&mut data), ImageFormat::Png)?;
        let mut media_type = "image/png";
        if data.len() > MAX_BYTES {
            data.clear();
            img.write_to(&mut Cursor::new(&mut data), ImageFormat::Jpeg)?;
            media_type = "image/jpeg";
        }
        if data.len() > MAX_BYTES {
            bail!("the image is too large to send");
        }
        Ok(Self { media_type, data, width, height })
    }

    fn block(&self) -> Value {
        let data = base64::engine::general_purpose::STANDARD.encode(&self.data);
        json!({"type": "image", "source": {"type": "base64", "media_type": self.media_type, "data": data}})
    }

    /// Reads back an image block of a stored message.
    fn from_block(block: &Value) -> Option<Self> {
        let data = block["source"]["data"].as_str()?;
        Self::from_bytes(base64::engine::general_purpose::STANDARD.decode(data).ok()?).ok()
    }
}

pub enum Content {
    Text(String),
    Image { number: usize, image: Image },
}

pub struct Chip {
    /// What the editor shows.
    pub label: String,
    pub content: Content,
}

#[derive(Default)]
pub struct Chips {
    all: Vec<Chip>,
    pastes: usize,
    pub images: usize,
}

impl Chips {
    pub fn get(&self, c: char) -> Option<&Chip> {
        self.all.get((c as u32).checked_sub(CHIP_FIRST)? as usize)
    }

    fn add(&mut self, chip: Chip) -> Option<char> {
        let c = CHIP_FIRST + self.all.len() as u32;
        if c > CHIP_LAST {
            return None;
        }
        self.all.push(chip);
        char::from_u32(c)
    }

    /// Restarts paste numbering, for an empty editor.
    pub fn restart_numbers(&mut self) {
        self.pastes = 0;
    }

    pub fn add_text(&mut self, text: String) -> Option<char> {
        self.pastes += 1;
        let lines = text.lines().count();
        let size = if lines > 1 {
            format!("{lines} {}", plural(lines, ["line", "lines"], ["строка", "строки", "строк"]))
        } else {
            let n = text.chars().count();
            format!("{n} {}", plural(n, ["character", "characters"], ["символ", "символа", "символов"]))
        };
        let label = format!("[⇲ {} #{} · {size}]", tr("paste", "вставка"), self.pastes);
        self.add(Chip { label, content: Content::Text(text) })
    }

    /// Image numbers grow through the whole session, so the model can tell
    /// "Image #1" of an earlier message from a new one.
    pub fn add_image(&mut self, image: Image) -> Option<char> {
        self.images += 1;
        let number = self.images;
        let label = format!("[▣ {} #{number} · {}×{}]", tr("image", "картинка"), image.width, image.height);
        self.add(Chip { label, content: Content::Image { number, image } })
    }

    /// Takes over what is attached to a text from another editor.
    pub fn adopt(&mut self, text: &str, from: &Chips) -> String {
        let mut taken = std::collections::HashMap::new();
        let mut one = |c: char| {
            let Some(chip) = from.get(c) else { return Some(c) };
            *taken.entry(c).or_insert_with(|| match &chip.content {
                Content::Text(t) => self.add_text(t.clone()),
                Content::Image { image, .. } => self.add_image(image.clone()),
            })
        };
        text.chars().filter_map(&mut one).collect()
    }

    fn replace<'a>(&'a self, text: &str, with: impl Fn(&'a Chip) -> Cow<'a, str>) -> String {
        let mut out = String::with_capacity(text.len());
        for c in text.chars() {
            match self.get(c) {
                Some(chip) => out.push_str(&with(chip)),
                None => out.push(c),
            }
        }
        out
    }

    /// The text as the editor shows it.
    pub fn labels(&self, text: &str) -> String {
        self.replace(text, |c| Cow::Borrowed(&c.label))
    }

    /// The text as the model reads it.
    pub fn expand(&self, text: &str) -> String {
        self.replace(text, |c| match &c.content {
            Content::Text(t) => Cow::Borrowed(t.as_str()),
            Content::Image { number, .. } => Cow::Owned(format!("[Image #{number}]")),
        })
    }

    /// The text to keep for later runs, where these images no longer exist.
    pub fn history_text(&self, text: &str) -> String {
        let kept = self.replace(text, |c| match &c.content {
            Content::Text(t) => Cow::Borrowed(t.as_str()),
            Content::Image { .. } => Cow::Borrowed(""),
        });
        kept.trim().to_string()
    }

    /// Images in the text, in order, each once.
    fn images_in(&self, text: &str) -> Vec<&Image> {
        let mut seen = Vec::new();
        let mut out = Vec::new();
        for c in text.chars().filter(|c| is_chip(*c)) {
            if let Some(Chip { content: Content::Image { image, .. }, .. }) = self.get(c)
                && !seen.contains(&c)
            {
                seen.push(c);
                out.push(image);
            }
        }
        out
    }
}

/// Paths written as `@path` or `@"path with spaces"`.
pub fn mentions(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut prev = ' ';
    let mut it = text.char_indices();
    while let Some((i, c)) = it.next() {
        let starts = c == '@' && (prev.is_whitespace() || prev == '(' || is_chip(prev));
        prev = c;
        if !starts {
            continue;
        }
        let rest = &text[i + 1..];
        let path = match rest.strip_prefix('"') {
            Some(quoted) => quoted.split('"').next().unwrap_or_default(),
            None => {
                let end = rest.find(|c: char| c.is_whitespace() || is_chip(c)).unwrap_or(rest.len());
                rest[..end].trim_end_matches([',', '.', ';', ':', ')', '?', '!'])
            }
        };
        if !path.is_empty() {
            out.push(path.to_string());
        }
        for _ in 0..path.chars().count() {
            it.next();
        }
    }
    out
}

/// Writes a path as a mention.
pub fn mention(path: &str) -> String {
    if path.contains(char::is_whitespace) { format!("@\"{path}\"") } else { format!("@{path}") }
}

pub fn has_image_extension(path: &Path) -> bool {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or_default().to_lowercase();
    matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp")
}

/// Builds the user message: the prompt, its images, then mentioned files.
/// Also returns what could not be attached.
pub fn message(cwd: &Path, text: &str, chips: &Chips) -> (Value, Vec<String>) {
    let mut blocks = vec![json!({"type": "text", "text": chips.expand(text)})];
    let mut problems = Vec::new();
    blocks.extend(chips.images_in(text).into_iter().map(Image::block));
    for p in mentions(text) {
        let path = cwd.join(&p);
        if !path.is_file() {
            continue;
        }
        if has_image_extension(&path) {
            match Image::from_path(&path) {
                Ok(img) => blocks.push(img.block()),
                Err(e) => problems.push(format!("{e:#}")),
            }
        } else {
            match std::fs::read_to_string(&path) {
                Ok(content) => {
                    let c: String = content.chars().take(200_000).collect();
                    blocks.push(json!({"type": "text", "text": format!("<file path=\"{p}\">\n{c}\n</file>")}));
                }
                Err(e) => problems.push(format!("{p}: {e}")),
            }
        }
    }
    (json!({"role": "user", "content": blocks}), problems)
}

/// Turns a stored message back into editor text, with its images as chips.
pub fn restore(message: &Value, chips: &mut Chips) -> String {
    let Some(blocks) = message["content"].as_array() else { return String::new() };
    let mut rest = blocks.iter().find_map(|b| b["text"].as_str()).unwrap_or_default();
    let mut out = String::new();
    for img in blocks.iter().filter(|b| b["type"] == "image") {
        // Images without a marker come from an @mention, which is still in the text.
        let Some(start) = rest.find("[Image #") else { break };
        let Some(len) = rest[start..].find(']') else { break };
        out.push_str(&rest[..start]);
        if let Some(c) = Image::from_block(img).and_then(|i| chips.add_image(i)) {
            out.push(c);
        }
        rest = &rest[start + len + 1..];
    }
    out + rest
}

/// Image files dropped onto the terminal: it types their paths, quoted or
/// with escaped spaces. None unless the whole text is existing image paths.
pub fn dropped_images(text: &str) -> Option<Vec<PathBuf>> {
    let text = text.trim();
    if text.is_empty() || text.len() > 8_000 {
        return None;
    }
    let is_image = |p: &Path| p.is_absolute() && has_image_extension(p) && p.is_file();
    // A single path with plain spaces, as Windows Terminal may give it.
    let whole = PathBuf::from(text);
    if is_image(&whole) {
        return Some(vec![whole]);
    }
    let mut paths = Vec::new();
    let mut cur = String::new();
    let mut quote = None;
    let mut chars = text.chars();
    let mut finish = |cur: &mut String| {
        if cur.is_empty() {
            return true;
        }
        let word = std::mem::take(cur);
        let path = PathBuf::from(word.strip_prefix("file://").unwrap_or(&word));
        let ok = is_image(&path);
        paths.push(path);
        ok
    };
    while let Some(c) = chars.next() {
        match (c, quote) {
            (c, Some(q)) if c == q => quote = None,
            ('"' | '\'', None) => quote = Some(c),
            ('\\', None) if !cfg!(windows) => cur.extend(chars.next()),
            (c, None) if c.is_whitespace() => {
                if !finish(&mut cur) {
                    return None;
                }
            }
            _ => cur.push(c),
        }
    }
    (finish(&mut cur) && !paths.is_empty()).then_some(paths)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(w: u32, h: u32) -> Vec<u8> {
        let mut out = Vec::new();
        DynamicImage::new_rgb8(w, h).write_to(&mut Cursor::new(&mut out), ImageFormat::Png).unwrap();
        out
    }

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("nyxar-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn small_images_pass_through_and_large_ones_shrink() {
        let small = png(40, 30);
        let i = Image::from_bytes(small.clone()).unwrap();
        assert_eq!((i.width, i.height, i.media_type), (40, 30, "image/png"));
        assert_eq!(i.data, small);

        let big = Image::from_bytes(png(MAX_EDGE * 2, 10)).unwrap();
        assert_eq!((big.width, big.height), (MAX_EDGE, 5));
        assert!(Image::from_bytes(b"plain text".to_vec()).is_err());
    }

    #[test]
    fn clipboard_pixels_become_a_png() {
        let i = Image::from_rgba(2, 1, vec![255, 0, 0, 255, 0, 0, 255, 255]).unwrap();
        assert_eq!(i.media_type, "image/png");
        let back = image::load_from_memory(&i.data).unwrap().to_rgb8();
        assert_eq!(back.get_pixel(0, 0).0, [255, 0, 0]);
        assert_eq!(back.get_pixel(1, 0).0, [0, 0, 255]);
        assert!(Image::from_rgba(5, 5, vec![0; 3]).is_err());
    }

    #[test]
    fn finds_mentions() {
        assert_eq!(mentions("see @src/a.rs, and (@b.png)"), ["src/a.rs", "b.png"]);
        assert_eq!(mentions("look @\"my shot 1.png\" ok"), ["my shot 1.png"]);
        assert_eq!(mentions("mail me@host.com @ "), Vec::<String>::new());
        assert_eq!(mention("my shot.png"), "@\"my shot.png\"");
    }

    #[test]
    fn builds_a_message_and_restores_it() {
        let dir = folder("message");
        std::fs::write(dir.join("my notes.txt"), "remember").unwrap();
        std::fs::write(dir.join("broken.png"), "not a png").unwrap();
        let mut chips = Chips::default();
        let a = chips.add_image(Image::from_bytes(png(8, 8)).unwrap()).unwrap();
        let b = chips.add_text("one\n@\"my notes.txt\"\ntwo".into()).unwrap();
        let raw = format!("compare {a} with {b} @\"my notes.txt\" @broken.png");

        let (m, problems) = message(&dir, &raw, &chips);
        let blocks = m["content"].as_array().unwrap();
        // Text, one image, and one file: a mention inside a paste is just text.
        assert_eq!(blocks.len(), 3);
        assert!(blocks[0]["text"].as_str().unwrap().starts_with("compare [Image #1] with one\n"));
        assert_eq!(blocks[1]["type"], "image");
        assert!(blocks[2]["text"].as_str().unwrap().contains("remember"));
        assert_eq!(problems.len(), 1);

        let mut later = Chips::default();
        let back = restore(&m, &mut later);
        assert_eq!(later.expand(&back), chips.expand(&raw));
        assert_eq!(later.images, 1);
        assert_eq!(chips.history_text(&format!("{a} what is this")), "what is this");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn recognizes_dropped_images() {
        let dir = folder("drop");
        let one = dir.join("one.png");
        let two = dir.join("two words.JPG");
        std::fs::write(&one, "x").unwrap();
        std::fs::write(&two, "x").unwrap();
        assert_eq!(dropped_images(&two.display().to_string()), Some(vec![two.clone()]));
        let both = format!("\"{}\" \"{}\"", one.display(), two.display());
        assert_eq!(dropped_images(&both), Some(vec![one.clone(), two]));
        assert_eq!(dropped_images(&format!("open {}", one.display())), None);
        assert_eq!(dropped_images("one.png"), None);
        assert_eq!(dropped_images("  "), None);
        std::fs::remove_dir_all(&dir).ok();
    }
}
