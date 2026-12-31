//! Signing in to a provider with an account, in the browser.
//!
//! OpenRouter lets any program do this: OAuth with PKCE. The browser comes back
//! to a port on this computer with a code, and the code is worth a key of the
//! user's own account. No other provider in the list gives that to a program
//! without a server of its own, so the rest take a key: `key_page` says where
//! to get one, and `is_key` knows it when the user has copied it.

use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use base64::Engine;
use base64::prelude::BASE64_URL_SAFE_NO_PAD;
use nyxar_config::{Config, ProviderEntry};
use reqwest::Url;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::task::JoinSet;

use crate::i18n::tr;

/// The provider with a sign-in.
pub const PROVIDER: &str = "openrouter";
/// What a new account can use at once: a router to models that cost nothing.
pub const FIRST_MODEL: &str = "openrouter/free";
const SITE: &str = "https://openrouter.ai";
/// Stands in the middle of the keys of OpenAI.
const OPENAI_MARK: &str = "T3BlbkFJ";
/// A code is good for ten minutes, and nobody needs longer to sign in.
const PATIENCE: Duration = Duration::from_secs(600);

/// Whether this provider has a sign-in. One that was pointed at another server
/// keeps its name but not its account.
pub fn offered(id: &str, entry: &ProviderEntry) -> bool {
    id == PROVIDER && entry.base_url.starts_with("https://openrouter.ai/")
}

/// Where a provider hands out its keys. One that was pointed at another server
/// takes other keys.
pub fn key_page(id: &str, entry: &ProviderEntry) -> Option<&'static str> {
    let page = match id {
        "anthropic" => "https://platform.claude.com/keys/api-keys",
        "openai" => "https://platform.openai.com/api-keys",
        "gemini" => "https://aistudio.google.com/apikey",
        PROVIDER => "https://openrouter.ai/settings/keys",
        _ => return None,
    };
    let plain = |url: &str| url.trim_end_matches('/').to_string();
    nyxar_config::builtin_providers().get(id).filter(|b| plain(&b.base_url) == plain(&entry.base_url)).map(|_| page)
}

/// Whether `text` is a whole key from the key page of this provider, and one
/// that can call its models.
pub fn is_key(id: &str, text: &str) -> bool {
    let (starts, others): (&[&str], &[&str]) = match id {
        "anthropic" => (&["sk-ant-api"], &[]),
        // Many services have keys with a plain `sk-`. The mark in the middle
        // tells those of OpenAI, so that no other key is sent there.
        "openai" if text.contains(OPENAI_MARK) => (&["sk-"], &["sk-ant-", "sk-or-", "sk-admin-"]),
        "openai" => (&["sk-proj-", "sk-svcacct-"], &[]),
        "gemini" => (&["AIza", "AQ."], &[]),
        PROVIDER => (&["sk-or-"], &[]),
        _ => return false,
    };
    let starts_with = |list: &[&str]| list.iter().any(|p| text.starts_with(p));
    (30..=400).contains(&text.len()) && text.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)) && starts_with(starts) && !starts_with(others)
}

/// Asks OpenRouter about a key. The list of models there is open to everyone,
/// so it says nothing about the key.
pub async fn check_key(entry: &ProviderEntry, key: &str) -> Result<()> {
    let client = reqwest::Client::builder().timeout(Duration::from_secs(15)).build()?;
    let resp = client.get(format!("{}/key", entry.base_url.trim_end_matches('/'))).bearer_auth(key).send().await?;
    if !resp.status().is_success() {
        bail!("{} returned {}", entry.label, resp.status());
    }
    Ok(())
}

/// Whether the browser is on another computer, because this is a remote shell.
pub fn is_remote() -> bool {
    ["SSH_CONNECTION", "SSH_TTY"].iter().any(|v| std::env::var_os(v).is_some())
}

pub fn open_in_browser(url: &str) -> Result<()> {
    if cfg!(test) {
        return Ok(());
    }
    let (tool, args): (_, &[&str]) = match std::env::consts::OS {
        // Unlike `start`, this leaves an & in the address alone.
        "windows" => ("rundll32.exe", &["url.dll,FileProtocolHandler"]),
        "macos" => ("open", &[]),
        _ => ("xdg-open", &[]),
    };
    let quiet = std::process::Stdio::null;
    let run = std::process::Command::new(tool).args(args).arg(url).stdin(quiet()).stdout(quiet()).stderr(quiet()).spawn();
    run.map(|_| ()).map_err(|e| anyhow!("{tool}: {e}"))
}

/// Makes the provider of the sign-in the active one if the current one has no
/// key. Returns whether it did.
pub fn adopt(cfg: &mut Config) -> bool {
    let needed = crate::app::make_provider(cfg, &cfg.provider).is_err();
    if needed {
        (cfg.provider, cfg.model) = (PROVIDER.into(), FIRST_MODEL.into());
    }
    needed
}

/// What the browser came back with, and the connection to answer on.
type Visit = (Result<String, String>, TcpStream);

/// One attempt to sign in.
pub struct SignIn {
    /// The page to open.
    pub link: String,
    site: String,
    verifier: String,
    state: String,
    visits: UnboundedReceiver<Visit>,
    /// Ends with the attempt, and the port closes.
    _listening: JoinSet<()>,
}

impl SignIn {
    /// Without `here` the browser is somewhere else and shows the code to copy.
    pub async fn start(here: bool) -> Result<Self> {
        Self::at(SITE, here).await
    }

    async fn at(site: &str, here: bool) -> Result<Self> {
        let (verifier, state) = (random()?, random()?);
        let challenge = BASE64_URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
        let (tx, visits) = unbounded_channel();
        let mut listening = JoinSet::new();
        let mut query = vec![("code_challenge", challenge), ("code_challenge_method", "S256".into()), ("key_label", "nyxar".into())];
        if here && let Ok(first) = TcpListener::bind("127.0.0.1:0").await {
            let port = first.local_addr()?.port();
            // The browser may take `localhost` for either address.
            let second = TcpListener::bind(("::1", port)).await.ok();
            for l in [Some(first), second].into_iter().flatten() {
                listening.spawn(listen(l, state.clone(), tx.clone()));
            }
            query.extend([("callback_url", format!("http://localhost:{port}/callback")), ("state", state.clone())]);
        }
        let link = Url::parse_with_params(&format!("{site}/auth"), query)?.into();
        Ok(Self { link, site: site.into(), verifier, state, visits, _listening: listening })
    }

    /// Waits for the browser, or for a code from `pasted`, and trades it for a
    /// key. What did not work out but can be tried again goes to `say`.
    pub async fn key(mut self, mut pasted: UnboundedReceiver<String>, say: impl Fn(String)) -> Result<String> {
        let end = tokio::time::sleep(PATIENCE);
        tokio::pin!(end);
        loop {
            let (code, browser) = tokio::select! {
                Some((code, browser)) = self.visits.recv() => (code, Some(browser)),
                Some(text) = pasted.recv() => (code_in(&text, &self.state), None),
                () = &mut end => bail!("{}", tr("Nobody signed in for 10 minutes. Press esc and start again.", "За 10 минут никто не вошёл. Нажми esc и начни заново.")),
            };
            let key = match code {
                Ok(code) => self.exchange(&code).await.map_err(|e| format!("{e:#}")),
                Err(e) => Err(e),
            };
            if let Some(browser) = browser {
                let (title, text) = match &key {
                    Ok(_) => (tr("You are signed in", "Вход выполнен"), tr("Close this tab and go back to nyxar.", "Закрой вкладку и возвращайся в nyxar.")),
                    Err(e) => (tr("That did not work", "Войти не получилось"), e.as_str()),
                };
                answer(browser, "200 OK", title, text).await;
            }
            match key {
                Ok(key) => return Ok(key),
                Err(e) => say(e),
            }
        }
    }

    async fn exchange(&self, code: &str) -> Result<String> {
        let body = json!({"code": code, "code_verifier": self.verifier, "code_challenge_method": "S256"});
        let client = reqwest::Client::builder().timeout(Duration::from_secs(30)).build()?;
        let sent = client.post(format!("{}/api/v1/auth/keys", self.site)).header("content-type", "application/json").body(body.to_string());
        let resp = sent.send().await.context(tr("OpenRouter cannot be reached", "Нет связи с OpenRouter"))?;
        let status = resp.status();
        let v: Value = serde_json::from_str(&resp.text().await?).unwrap_or_default();
        if let Some(key) = v["key"].as_str().filter(|k| !k.is_empty() && status.is_success()) {
            return Ok(key.into());
        }
        let why = v["error"]["message"].as_str().or(v["error"].as_str()).unwrap_or_default();
        bail!("{} ({status}) {why}", tr("OpenRouter did not take the code", "OpenRouter не принял код"))
    }
}

fn random() -> Result<String> {
    let mut bytes = [0; 32];
    getrandom::fill(&mut bytes).map_err(|e| anyhow!("no random numbers: {e}"))?;
    Ok(BASE64_URL_SAFE_NO_PAD.encode(bytes))
}

/// The code in what the user pasted: the code itself, or the address of the
/// page that the browser on another computer could not open.
fn code_in(text: &str, state: &str) -> Result<String, String> {
    let text = text.trim();
    match Url::parse(text) {
        Ok(url) => code_of(&url, state).unwrap_or_else(|| Err(tr("There is no code in this address.", "В этом адресе нет кода.").into())),
        Err(_) => Ok(text.into()),
    }
}

/// The answer in the address the browser was sent to. `None` if it is no answer.
fn code_of(url: &Url, state: &str) -> Option<Result<String, String>> {
    let get = |name: &str| url.query_pairs().find(|(k, _)| k == name).map(|(_, v)| v.into_owned());
    if get("error").is_some() {
        return Some(Err(tr("Access was not granted. Open the link again to retry.", "Доступ не выдан. Открой ссылку ещё раз, чтобы повторить.").into()));
    }
    let code = get("code").filter(|c| !c.is_empty())?;
    // A page that nyxar did not send the user to cannot know this.
    if get("state").as_deref() != Some(state) {
        return Some(Err(tr("This answer belongs to another sign-in. Open the link again.", "Этот ответ от другой попытки входа. Открой ссылку ещё раз.").into()));
    }
    Some(Ok(code))
}

async fn listen(server: TcpListener, state: String, visits: UnboundedSender<Visit>) {
    loop {
        let Ok((browser, _)) = server.accept().await else {
            tokio::time::sleep(Duration::from_millis(100)).await;
            continue;
        };
        // Browsers open connections ahead of time and leave them silent.
        tokio::spawn(visit(browser, state.clone(), visits.clone()));
    }
}

async fn visit(mut browser: TcpStream, state: String, visits: UnboundedSender<Visit>) {
    let mut raw = Vec::new();
    let read = async {
        while !raw.windows(4).any(|w| w == b"\r\n\r\n") && raw.len() < 16_384 {
            let mut buf = [0; 2048];
            match browser.read(&mut buf).await {
                Ok(n) if n > 0 => raw.extend_from_slice(&buf[..n]),
                _ => return,
            }
        }
    };
    if tokio::time::timeout(Duration::from_secs(10), read).await.is_err() {
        return;
    }
    let head = String::from_utf8_lossy(&raw);
    let path = head.strip_prefix("GET ").and_then(|r| r.split(' ').next()).filter(|p| p.starts_with("/callback?"));
    let url = path.and_then(|p| Url::parse(&format!("http://localhost{p}")).ok());
    match url.and_then(|u| code_of(&u, &state)) {
        Some(answer) => {
            let _ = visits.send((answer, browser));
        }
        None => answer(browser, "404 Not Found", "nyxar", tr("There is nothing here.", "Здесь ничего нет.")).await,
    }
}

async fn answer(mut browser: TcpStream, status: &str, title: &str, text: &str) {
    let safe = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    let (title, text) = (safe(title), safe(text));
    let page = format!(
        "<!doctype html><meta charset=utf-8><meta name=viewport content=\"width=device-width\"><title>nyxar</title>\
         <style>:root{{color-scheme:light dark}}body{{font:18px/1.5 system-ui,sans-serif;max-width:32em;margin:28vh auto 0;padding:0 24px}}\
         h1{{font-size:30px;line-height:1.2;margin:0 0 8px}}</style><h1>{title}</h1><p>{text}"
    );
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\n\
         Referrer-Policy: no-referrer\r\nContent-Security-Policy: default-src 'none'; style-src 'unsafe-inline'\r\nConnection: close\r\n\r\n",
        page.len()
    );
    let send = async {
        browser.write_all((head + &page).as_bytes()).await?;
        browser.shutdown().await
    };
    let _ = tokio::time::timeout(Duration::from_secs(5), send).await;
}

/// `nyxar login`: the same without the interface.
pub async fn in_terminal(cfg: &mut Config) -> Result<()> {
    let here = !is_remote();
    let attempt = SignIn::start(here).await?;
    println!("{}\n\n{}\n", tr("Open this link and sign in to OpenRouter:", "Открой ссылку и войди в OpenRouter:"), attempt.link);
    if here {
        let _ = open_in_browser(&attempt.link);
        println!("{}", tr("Waiting for the browser. If it is on another computer, paste the address it ended up at:", "Жду браузер. Если он на другом компьютере, вставь адрес, на котором он остановился:"));
    } else {
        println!("{}", tr("Then paste the code from that page here:", "Потом вставь сюда код с той страницы:"));
    }
    let (tx, pasted) = unbounded_channel();
    std::thread::spawn(move || {
        for line in std::io::stdin().lines().map_while(Result::ok).filter(|l| !l.trim().is_empty()) {
            if tx.send(line).is_err() {
                break;
            }
        }
    });
    let key = attempt.key(pasted, |problem| eprintln!("✗ {problem}")).await?;
    nyxar_config::Secrets::set(PROVIDER, &key)?;
    if adopt(cfg) {
        cfg.save()?;
    }
    println!("✓ {}", tr("OpenRouter is connected. Start nyxar and choose a model with /model.", "OpenRouter подключён. Запусти nyxar и выбери модель через /model."));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    async fn get(url: &str) -> (u16, String) {
        let r = reqwest::get(url).await.unwrap();
        (r.status().as_u16(), r.text().await.unwrap())
    }

    /// OpenRouter as its guide describes it: takes the code "good" together
    /// with the verifier that fits the challenge.
    async fn openrouter(challenge: std::sync::Arc<std::sync::Mutex<String>>) -> String {
        let server = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", server.local_addr().unwrap());
        tokio::spawn(async move {
            while let Ok((mut s, _)) = server.accept().await {
                let mut raw = String::new();
                while !raw.ends_with('}') {
                    let mut buf = [0; 4096];
                    let n = s.read(&mut buf).await.unwrap();
                    raw.push_str(std::str::from_utf8(&buf[..n]).unwrap());
                }
                assert!(raw.starts_with("POST /api/v1/auth/keys "), "{raw}");
                let v: Value = serde_json::from_str(raw.split_once("\r\n\r\n").unwrap().1).unwrap();
                let hash = BASE64_URL_SAFE_NO_PAD.encode(Sha256::digest(v["code_verifier"].as_str().unwrap()));
                let ok = v["code"] == "good" && v["code_challenge_method"] == "S256" && hash == *challenge.lock().unwrap();
                let (status, body) = if ok { ("200 OK", json!({"key": "sk-or-test"})) } else { ("403 Forbidden", json!({"error": {"message": "Invalid code or code_verifier"}})) };
                let body = body.to_string();
                let _ = s.write_all(format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes()).await;
            }
        });
        url
    }

    /// Starts an attempt; returns the parameters of its link, where to paste,
    /// the problems it tells and its end.
    async fn attempt(here: bool) -> (HashMap<String, String>, UnboundedSender<String>, UnboundedReceiver<String>, tokio::task::JoinHandle<Result<String>>) {
        let challenge = std::sync::Arc::default();
        let s = SignIn::at(&openrouter(std::sync::Arc::clone(&challenge)).await, here).await.unwrap();
        let link = Url::parse(&s.link).unwrap();
        assert_eq!(link.path(), "/auth");
        let query: HashMap<String, String> = link.query_pairs().into_owned().collect();
        *challenge.lock().unwrap() = query["code_challenge"].clone();
        let (tx, rx) = unbounded_channel();
        let (say, said) = unbounded_channel();
        let end = tokio::spawn(s.key(rx, move |e| say.send(e).unwrap()));
        (query, tx, said, end)
    }

    #[tokio::test]
    async fn the_browser_brings_the_key() {
        let (q, _paste, mut said, end) = attempt(true).await;
        let back = &q["callback_url"];
        assert!(back.starts_with("http://localhost:") && back.ends_with("/callback"), "{back}");
        // A connection that says nothing holds nobody up.
        let _silent = TcpStream::connect(back.trim_start_matches("http://").trim_end_matches("/callback")).await.unwrap();
        assert_eq!(get(&back.replace("/callback", "/favicon.ico")).await.0, 404);
        // Another page cannot slip in its own account.
        let (_, page) = get(&format!("{back}?code=good&state=guess")).await;
        assert!(page.contains("another sign-in"), "{page}");
        get(&format!("{back}?error=access_denied")).await;
        get(&format!("{back}?code=bad%3Cb%3E&state={}", q["state"])).await;
        for part in ["another sign-in", "not granted", "Invalid code"] {
            let e = said.recv().await.unwrap();
            assert!(e.contains(part), "{e}");
        }
        assert!(!end.is_finished());
        let (status, page) = get(&format!("{back}?code=good&state={}", q["state"])).await;
        assert!(status == 200 && page.contains("You are signed in") && !page.contains("sk-or"), "{page}");
        assert_eq!(end.await.unwrap().unwrap(), "sk-or-test");
        // The port is closed again.
        assert!(reqwest::get(back).await.is_err());
    }

    #[tokio::test]
    async fn a_code_from_another_computer_works_too() {
        let (q, paste, _said, end) = attempt(false).await;
        assert!(!q.contains_key("callback_url") && !q.contains_key("state"));
        paste.send(" good\n".into()).unwrap();
        assert_eq!(end.await.unwrap().unwrap(), "sk-or-test");

        let (q, paste, mut said, end) = attempt(true).await;
        paste.send("https://openrouter.ai/".into()).unwrap();
        assert!(said.recv().await.unwrap().contains("no code"));
        paste.send(format!("{}?code=good&state={}", q["callback_url"], q["state"])).unwrap();
        assert_eq!(end.await.unwrap().unwrap(), "sk-or-test");
    }

    #[test]
    fn only_the_real_openrouter_has_a_sign_in() {
        let mut all = nyxar_config::builtin_providers();
        let with: Vec<_> = all.iter().filter(|(id, e)| offered(id, e)).map(|(id, _)| id.clone()).collect();
        assert_eq!(with, [PROVIDER]);
        let entry = all.get_mut(PROVIDER).unwrap();
        assert!(key_page(PROVIDER, entry).is_some());
        entry.base_url = "https://openrouter.ai.example.com/v1".into();
        assert!(!offered(PROVIDER, entry) && key_page(PROVIDER, entry).is_none());
    }

    #[test]
    fn a_copied_key_is_told_from_other_text() {
        let tail = "Ab1-_".repeat(8);
        for (id, start) in [("anthropic", "sk-ant-api03-"), ("openai", "sk-proj-"), ("gemini", "AIzaSy"), ("gemini", "AQ."), (PROVIDER, "sk-or-v1-")] {
            let key = format!("{start}{tail}");
            assert!(is_key(id, &key), "{id} {key}");
            assert!(!is_key(id, &format!("{key} and more")) && !is_key(id, start) && !is_key("ollama", &key));
        }
        // Keys of others, and those that cannot call a model.
        for (id, start) in [("openai", "sk-ant-api03-"), ("openai", "sk-or-v1-"), ("openai", "sk-"), ("anthropic", "sk-ant-admin01-"), ("anthropic", "sk-ant-oat01-"), ("anthropic", "sk-")] {
            assert!(!is_key(id, &format!("{start}{tail}")), "{id} {start}");
        }
        // The mark tells an old key of OpenAI, but not one for administration.
        let marked = |start: &str| format!("{start}{OPENAI_MARK}{tail}");
        assert!(is_key("openai", &marked("sk-")) && !is_key("openai", &marked("sk-admin-")));
    }
}
