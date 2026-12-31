//! Configuration, provider presets and API key storage for nyxar.
//!
//! The config lives in `<config dir>/nyxar/config.toml`. API keys never go
//! into that file: they are kept in the system keychain (Windows Credential
//! Manager, macOS Keychain, Secret Service on Linux), with environment
//! variables as a fallback.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

const KEYRING_SERVICE: &str = "nyxar";
/// How many characters go into one entry. Windows takes 2560 bytes, two for
/// each; elsewhere more than one entry could mean more than one question.
const PART: usize = if cfg!(windows) { 1200 } else { i32::MAX as usize };
/// Starts an entry that only says where the parts are.
const PARTS: &str = "nyxar-parts:";

/// The wire protocol a provider speaks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderKind {
    /// The Claude Messages API, through the official Anthropic SDK.
    Anthropic,
    /// Any OpenAI-compatible `/chat/completions` endpoint
    /// (OpenAI, Gemini, OpenRouter, Ollama, LM Studio, vLLM, ...).
    OpenAi,
    /// OpenAI at the expense of the user's ChatGPT plan. The key is the whole
    /// sign-in, as JSON.
    ChatGpt,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProviderEntry {
    pub kind: ProviderKind,
    /// Human-readable name for menus.
    #[serde(default)]
    pub label: String,
    /// Base URL. Empty means the SDK default (Anthropic only).
    #[serde(default)]
    pub base_url: String,
    /// Environment variable checked when no key is stored in the keychain.
    #[serde(default)]
    pub api_key_env: Option<String>,
    /// Whether this provider works without a key (local servers).
    #[serde(default)]
    pub key_optional: bool,
    /// Models to offer when the provider cannot list them itself.
    #[serde(default)]
    pub models: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct McpServerConfig {
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    #[serde(default = "yes")]
    pub enabled: bool,
}

fn yes() -> bool {
    true
}

/// A named set of defaults, such as `work` or `personal`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Profile {
    pub provider: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Active provider id, a key of `providers`.
    pub provider: String,
    /// Active model id.
    pub model: String,
    /// Reasoning effort: low, medium, high, xhigh or max.
    pub effort: String,
    /// ask, accept_edits, plan or bypass.
    pub permission_mode: String,
    /// mono_dark or mono_light.
    pub theme: String,
    /// Status colors: traffic, neon, acid, amber, classic or soft.
    pub palette: String,
    /// Interface language: en, ru or it.
    pub language: String,
    /// Stop a session once it has cost this much, in US dollars.
    pub budget_usd: Option<f64>,
    /// Sampling temperature, 0 to 2. OpenAI-compatible providers only.
    pub temperature: Option<f64>,
    /// Shell command prefixes that never need approval, such as `cargo test`.
    pub allow_commands: Vec<String>,
    /// Folders outside the project that nyxar may use like the project itself.
    pub allow_folders: Vec<String>,
    /// Provider to switch to when the active one fails.
    pub fallback_provider: Option<String>,
    pub fallback_model: Option<String>,
    /// Cheaper model for titles and summaries.
    pub small_model: Option<String>,
    /// Models that work along on `/team`, each as `provider/model`.
    pub team: Vec<String>,
    /// Ring the terminal bell when a turn ends or needs approval.
    pub notify: bool,
    /// Let the mouse wheel scroll the chat. The terminal then selects text
    /// only with shift held.
    pub mouse: bool,
    /// Pastes with more lines than this show as a short label; 0 never folds.
    pub paste_lines: usize,
    /// Ask GitHub from time to time whether there is a newer version.
    pub check_updates: bool,
    /// Show Yux, the bat next to the prompt.
    pub pet: bool,
    /// Speak prompts: hold a key and dictate.
    pub voice: bool,
    /// The language to speak, such as `uk`; empty for that of the interface.
    pub voice_language: String,
    /// Shortcuts moved to other keys, such as `voice = "ctrl+space"`.
    pub keys: BTreeMap<String, String>,
    pub providers: BTreeMap<String, ProviderEntry>,
    pub mcp_servers: BTreeMap<String, McpServerConfig>,
    pub profiles: BTreeMap<String, Profile>,
    /// Hooks: shell commands run around tool calls. Keys: pre_tool, post_tool, stop.
    pub hooks: BTreeMap<String, Vec<String>>,
    /// Context windows in tokens, by the start of the model name.
    pub context_windows: BTreeMap<String, u64>,
    /// The longest answer to ask for in tokens, by the start of the model name.
    pub max_tokens: BTreeMap<String, u64>,
    /// Dollars per million tokens, [input, output], by the start of the model name.
    pub prices: BTreeMap<String, [f64; 2]>,
    /// Dollars per million input tokens that the provider had in its cache, by
    /// the start of the model name.
    pub cache_prices: BTreeMap<String, f64>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            provider: "anthropic".into(),
            model: "claude-opus-5-5".into(),
            effort: "high".into(),
            permission_mode: "ask".into(),
            theme: "mono_dark".into(),
            palette: "traffic".into(),
            language: "en".into(),
            budget_usd: None,
            temperature: None,
            allow_commands: Vec::new(),
            allow_folders: Vec::new(),
            fallback_provider: None,
            fallback_model: None,
            small_model: None,
            team: Vec::new(),
            notify: true,
            mouse: true,
            paste_lines: 5,
            check_updates: true,
            pet: true,
            voice: true,
            voice_language: String::new(),
            keys: BTreeMap::new(),
            providers: BTreeMap::new(),
            mcp_servers: BTreeMap::new(),
            profiles: BTreeMap::new(),
            hooks: BTreeMap::new(),
            context_windows: BTreeMap::new(),
            max_tokens: BTreeMap::new(),
            prices: BTreeMap::new(),
            cache_prices: BTreeMap::new(),
        }
    }
}

/// Providers that work out of the box. Entries in the config file with the
/// same id override these.
pub fn builtin_providers() -> BTreeMap<String, ProviderEntry> {
    let mut m = BTreeMap::new();
    let mut add = |id: &str, kind, label: &str, base: &str, env: Option<&str>, optional: bool| {
        m.insert(
            id.to_string(),
            ProviderEntry {
                kind,
                label: label.into(),
                base_url: base.into(),
                api_key_env: env.map(str::to_string),
                key_optional: optional,
                models: Vec::new(),
            },
        );
    };
    add("anthropic", ProviderKind::Anthropic, "Anthropic", "", Some("ANTHROPIC_API_KEY"), false);
    add("chatgpt", ProviderKind::ChatGpt, "ChatGPT", "https://api.openai.com/v1", None, false);
    add("openai", ProviderKind::OpenAi, "OpenAI", "https://api.openai.com/v1", Some("OPENAI_API_KEY"), false);
    add(
        "gemini",
        ProviderKind::OpenAi,
        "Google Gemini",
        "https://generativelanguage.googleapis.com/v1beta/openai",
        Some("GEMINI_API_KEY"),
        false,
    );
    add("openrouter", ProviderKind::OpenAi, "OpenRouter", "https://openrouter.ai/api/v1", Some("OPENROUTER_API_KEY"), false);
    add("ollama", ProviderKind::OpenAi, "Local · Ollama", "http://localhost:11434/v1", None, true);
    add("lmstudio", ProviderKind::OpenAi, "Local · LM Studio", "http://localhost:1234/v1", None, true);
    m
}

/// `NYXAR_HOME` keeps the config and sessions in one folder of its own.
fn home() -> Option<PathBuf> {
    std::env::var_os("NYXAR_HOME").filter(|h| !h.is_empty()).map(PathBuf::from)
}

impl Config {
    pub fn dir() -> Result<PathBuf> {
        if let Some(h) = home() {
            return Ok(h);
        }
        let base = dirs::config_dir().context("no config directory on this system")?;
        Ok(base.join("nyxar"))
    }

    pub fn path() -> Result<PathBuf> {
        Ok(Self::dir()?.join("config.toml"))
    }

    /// Directory for the session database, checkpoints and logs.
    pub fn data_dir() -> Result<PathBuf> {
        let dir = match home() {
            Some(h) => h,
            None => dirs::data_dir().context("no data directory on this system")?.join("nyxar"),
        };
        std::fs::create_dir_all(&dir)?;
        Ok(dir)
    }

    /// Whether a config file exists yet (false on first run).
    pub fn exists() -> bool {
        Self::path().map(|p| p.exists()).unwrap_or(false)
    }

    pub fn load() -> Result<Self> {
        Self::load_from(&Self::path()?)
    }

    pub fn load_from(path: &Path) -> Result<Self> {
        let mut cfg: Config = if path.exists() {
            let text = std::fs::read_to_string(path)
                .with_context(|| format!("reading {}", path.display()))?;
            toml::from_str(&text).with_context(|| format!("parsing {}", path.display()))?
        } else {
            Config::default()
        };
        for (id, entry) in builtin_providers() {
            cfg.providers.entry(id).or_insert(entry);
        }
        Ok(cfg)
    }

    pub fn save(&self) -> Result<()> {
        self.save_to(&Self::path()?)
    }

    pub fn save_to(&self, path: &Path) -> Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        // Built-in presets are not written back unless the user changed them.
        let builtin = builtin_providers();
        let mut copy = self.clone();
        copy.providers.retain(|id, entry| match builtin.get(id) {
            Some(b) => b.base_url != entry.base_url || !entry.models.is_empty() || b.kind != entry.kind,
            None => true,
        });
        let text = toml::to_string_pretty(&copy)?;
        std::fs::write(path, text)?;
        Ok(())
    }

    pub fn provider_entry(&self, id: &str) -> Option<&ProviderEntry> {
        self.providers.get(id)
    }

    /// Applies a named profile on top of this config.
    pub fn apply_profile(&mut self, name: &str) -> Result<()> {
        let p = self
            .profiles
            .get(name)
            .cloned()
            .with_context(|| format!("no profile named {name}"))?;
        if let Some(v) = p.provider {
            self.provider = v;
        }
        if let Some(v) = p.model {
            self.model = v;
        }
        if let Some(v) = p.effort {
            self.effort = v;
        }
        Ok(())
    }
}

/// Where a provider's key came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeySource {
    Keychain,
    Env,
}

/// API key storage in the system keychain.
pub struct Secrets;

impl Secrets {
    fn entry(provider: &str) -> Result<keyring_core::Entry> {
        // Opens the keychain of the system on first use. Without one, such as
        // on a server, `new` says so, unless a test has set its own.
        let _ = keyring::Entry::store_status();
        keyring_core::Entry::new(KEYRING_SERVICE, provider).map_err(|e| anyhow::anyhow!("keychain: {e}"))
    }

    fn write(name: &str, text: &str) -> Result<()> {
        Self::entry(name)?.set_password(text).map_err(|e| anyhow::anyhow!("could not save the key: {e}"))
    }

    fn remove(name: &str) -> Result<()> {
        match Self::entry(name)?.delete_credential() {
            Ok(()) => Ok(()),
            Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(anyhow::anyhow!("could not delete the key: {e}")),
        }
    }

    fn head(provider: &str) -> Option<String> {
        Self::entry(provider).ok()?.get_password().ok().filter(|k| !k.trim().is_empty())
    }

    /// The names of the parts that an entry refers to, if it is no key itself.
    fn parts(provider: &str, head: &str) -> Option<Vec<String>> {
        let (set, n) = head.strip_prefix(PARTS)?.split_once(':')?;
        Some((0..n.parse::<usize>().ok()?.min(100)).map(|i| format!("{provider}.{set}{i}")).collect())
    }

    /// Saves a key. A long one goes into several entries, which are complete
    /// before the main entry refers to them.
    pub fn set(provider: &str, key: &str) -> Result<()> {
        let key = key.trim();
        let old = Self::head(provider).unwrap_or_default();
        let old_parts = Self::parts(provider, &old).unwrap_or_default();
        if key.len() <= PART {
            Self::write(provider, key)?;
        } else {
            let set = if old.starts_with(&format!("{PARTS}a:")) { 'b' } else { 'a' };
            let chars: Vec<char> = key.chars().collect();
            let parts: Vec<String> = chars.chunks(PART).map(|c| c.iter().collect()).collect();
            for (i, part) in parts.iter().enumerate() {
                Self::write(&format!("{provider}.{set}{i}"), part)?;
            }
            Self::write(provider, &format!("{PARTS}{set}:{}", parts.len()))?;
        }
        for name in old_parts {
            let _ = Self::remove(&name);
        }
        Ok(())
    }

    pub fn delete(provider: &str) -> Result<()> {
        let parts = Self::head(provider).and_then(|h| Self::parts(provider, &h)).unwrap_or_default();
        Self::remove(provider)?;
        parts.iter().try_for_each(|name| Self::remove(name))
    }

    fn saved(provider: &str) -> Option<String> {
        // Another nyxar may be saving a new one: then its parts are there the
        // second time.
        for _ in 0..2 {
            let head = Self::head(provider)?;
            let Some(parts) = Self::parts(provider, &head) else { return Some(head) };
            if let Some(whole) = parts.iter().map(|name| Self::head(name)).collect::<Option<String>>() {
                return Some(whole);
            }
        }
        None
    }

    /// The key for a provider, from the keychain first, then its env variable.
    pub fn get(provider: &str, entry: Option<&ProviderEntry>) -> Option<(String, KeySource)> {
        if let Some(k) = Self::saved(provider) {
            return Some((k, KeySource::Keychain));
        }
        let env = entry.and_then(|e| e.api_key_env.clone())?;
        std::env::var(env).ok().filter(|v| !v.trim().is_empty()).map(|v| (v, KeySource::Env))
    }
}

/// Shows the first and last characters of a key, such as `sk-a…f3k2`.
pub fn mask_key(key: &str) -> String {
    let chars: Vec<char> = key.chars().collect();
    if chars.len() <= 8 {
        return "••••".into();
    }
    let head: String = chars[..4].iter().collect();
    let tail: String = chars[chars.len() - 4..].iter().collect();
    format!("{head}…{tail}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masks_keys() {
        assert_eq!(mask_key("sk-ant-1234567890abcd"), "sk-a…abcd");
        assert_eq!(mask_key("short"), "••••");
    }

    #[test]
    fn long_keys_come_back_whole() {
        // The first use of the keychain picks the real one, so it comes first.
        let _ = Secrets::get("nyxar-test", None);
        keyring_core::set_default_store(keyring_core::mock::Store::new().unwrap());
        let get = || Secrets::get("long", None).map(|k| k.0);
        let long = |c: &str| format!("{c}{}", "0123456789".repeat(400));
        for key in [long("a"), long("b"), "short".into(), long("c")] {
            Secrets::set("long", &key).unwrap();
            assert_eq!(get().unwrap(), key);
        }
        if cfg!(windows) {
            assert!(Secrets::head("long.a0").is_some() && Secrets::head("long.b0").is_none());
        }
        Secrets::delete("long").unwrap();
        assert!(get().is_none() && Secrets::head("long.a0").is_none());
    }

    #[test]
    fn default_config_round_trips() {
        let cfg = Config::default();
        let text = toml::to_string_pretty(&cfg).unwrap();
        let back: Config = toml::from_str(&text).unwrap();
        assert_eq!(back.model, cfg.model);
    }
}
