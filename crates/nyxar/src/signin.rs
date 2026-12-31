//! Signing in to a provider with an account, in the browser.
//!
//! It is OAuth with PKCE: the browser comes back to a port on this computer
//! with a code. At OpenRouter the code is worth a key of the user's own account.
//! At OpenAI it is worth tokens that use the user's ChatGPT plan, as described
//! in <https://developers.openai.com/siwc/token-sharing-open-source/sign-in>.
//!
//! Anthropic does not let other programs offer the login of claude.ai, and
//! Google lends its plans only to programs that it has approved. So the rest
//! take a key: `key_page` says where to get one, and `is_key` knows it when the
//! user has copied it.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, anyhow, bail};
use aws_lc_rs::signature::{RSA_PKCS1_2048_8192_SHA256, RsaPublicKeyComponents};
use base64::Engine;
use base64::prelude::BASE64_URL_SAFE_NO_PAD;
use nyxar_config::{Config, KeySource, ProviderEntry, ProviderKind, Secrets, mask_key};
use nyxar_providers::chatgpt::{self, Account, ISSUER, PLAN_SCOPE, RESOURCE};
use reqwest::Url;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::task::JoinSet;

use crate::i18n::tr;

/// The providers with a sign-in. The first one suits everybody: it has models
/// that cost nothing.
pub const PROVIDER: &str = "openrouter";
pub const CHATGPT: &str = "chatgpt";
/// Stands for a client that OpenAI does not know yet.
const NEW_CLIENT: &str = "dynamic_agent_client";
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
    match id {
        PROVIDER => entry.base_url.starts_with("https://openrouter.ai/"),
        CHATGPT => entry.kind == ProviderKind::ChatGpt && entry.base_url.starts_with("https://api.openai.com/"),
        _ => false,
    }
}

/// The key of a provider. An account that was signed out is none.
pub fn key(id: &str, entry: &ProviderEntry) -> Option<(String, KeySource)> {
    Secrets::get(id, Some(entry)).filter(|(k, _)| entry.kind != ProviderKind::ChatGpt || Account::parse(k).is_some_and(|a| a.is_signed_in()))
}

/// What to show in place of the key.
pub fn shown(entry: &ProviderEntry, key: &str) -> String {
    match entry.kind {
        ProviderKind::ChatGpt => Account::parse(key).map(|a| a.email).unwrap_or_default(),
        _ => mask_key(key),
    }
}

/// The ChatGPT account that was used last, also after signing out.
pub fn known_account(id: &str) -> Option<Account> {
    (id == CHATGPT).then(|| Account::saved(id)).flatten()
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

/// Makes `provider` the active one if the current one has no key. Returns
/// whether it did.
pub fn adopt(cfg: &mut Config, provider: &str, model: &str) -> bool {
    let needed = crate::app::make_provider(cfg, &cfg.provider).is_err();
    if needed {
        (cfg.provider, cfg.model) = (provider.into(), model.into());
    }
    needed
}

/// Saves what a sign-in brought. Returns the model to start with.
pub async fn connect(id: &str, entry: &ProviderEntry, key: &str) -> Result<String> {
    if id != CHATGPT {
        Secrets::set(id, key)?;
        return Ok(FIRST_MODEL.into());
    }
    let account = Account::parse(key).context("no account")?;
    if !account.is_signed_in() {
        chatgpt::sign_in(id, &account, false).await?;
        bail!("{}", tr("You signed in but did not allow nyxar to use your ChatGPT plan. Sign in again to allow it, or use a key.", "Вход выполнен, но nyxar не разрешено пользоваться подпиской ChatGPT. Войди ещё раз и разреши или введи ключ."));
    }
    let models = async {
        let list = nyxar_providers::build_provider(id, entry, Some(key.into()))?;
        tokio::time::timeout(Duration::from_secs(20), list.list_models()).await.map_err(|_| anyhow!("timed out"))?
    };
    let models = models.await;
    let replaced = chatgpt::sign_in(id, &account, models.is_ok()).await?;
    let models = models.with_context(|| {
        if replaced {
            tr("You are signed in, but the models of ChatGPT did not come", "Вход выполнен, но список моделей ChatGPT не пришёл")
        } else {
            tr("This account gives no models, so the one before stays connected", "Этот аккаунт не даёт моделей, поэтому подключён прежний")
        }
    })?;
    Ok(models.first().map(|m| m.id.clone()).unwrap_or_default())
}

/// Names this computer to OpenAI. The same name goes with every sign-in.
fn host_id() -> Result<String> {
    let path = Config::data_dir()?.join("host-id");
    if let Ok(id) = std::fs::read_to_string(&path)
        && id.starts_with("urn:uuid:")
    {
        return Ok(id.trim().into());
    }
    let mut b = [0; 16];
    getrandom::fill(&mut b).map_err(|e| anyhow!("no random numbers: {e}"))?;
    (b[6], b[8]) = (b[6] & 0x0f | 0x40, b[8] & 0x3f | 0x80);
    let hex: String = b.iter().map(|x| format!("{x:02x}")).collect();
    let id = format!("urn:uuid:{}-{}-{}-{}-{}", &hex[..8], &hex[8..12], &hex[12..16], &hex[16..20], &hex[20..]);
    std::fs::create_dir_all(Config::data_dir()?)?;
    std::fs::write(path, &id)?;
    Ok(id)
}

/// The answer of the sign-in page.
#[derive(Debug, PartialEq)]
enum Answer {
    Denied,
    /// With the name for nyxar that OpenAI has chosen.
    Code(String, Option<String>),
}

/// What the browser came back with, and the connection to answer on.
type Visit = (Result<Answer, String>, TcpStream);

/// One attempt to sign in.
pub struct SignIn {
    /// The page to open.
    pub link: String,
    site: String,
    verifier: String,
    state: String,
    /// What only OpenAI wants to know.
    openai: Option<OpenAi>,
    visits: UnboundedReceiver<Visit>,
    /// Ends with the attempt, and the port closes.
    _listening: JoinSet<()>,
}

struct OpenAi {
    /// The account to sign in to again.
    account: Option<Account>,
    nonce: String,
    /// Where the browser comes back to.
    back: String,
}

impl SignIn {
    /// Without `here` the browser is somewhere else and the user pastes what it
    /// shows. With `other` the user wants another account than the known one.
    pub async fn start(id: &str, here: bool, other: bool) -> Result<Self> {
        match id {
            CHATGPT => Self::at_openai(ISSUER, &host_id()?, known_account(id).filter(|_| !other)).await,
            _ => Self::at(SITE, here).await,
        }
    }

    async fn at(site: &str, here: bool) -> Result<Self> {
        let (verifier, challenge) = pkce()?;
        let state = random()?;
        let (tx, visits) = unbounded_channel();
        let mut listening = JoinSet::new();
        let mut query = vec![("code_challenge", challenge), ("code_challenge_method", "S256".into()), ("key_label", "nyxar".into())];
        if here && let Ok(first) = TcpListener::bind("127.0.0.1:0").await {
            let port = first.local_addr()?.port();
            // The browser may take `localhost` for either address.
            let second = TcpListener::bind(("::1", port)).await.ok();
            for l in [Some(first), second].into_iter().flatten() {
                listening.spawn(listen(l, "/callback", state.clone(), tx.clone()));
            }
            query.extend([("callback_url", format!("http://localhost:{port}/callback")), ("state", state.clone())]);
        }
        let link = Url::parse_with_params(&format!("{site}/auth"), query)?.into();
        Ok(Self { link, site: site.into(), verifier, state, openai: None, visits, _listening: listening })
    }

    async fn at_openai(site: &str, host: &str, account: Option<Account>) -> Result<Self> {
        let (verifier, challenge) = pkce()?;
        let (state, nonce) = (random()?, random()?);
        let (tx, visits) = unbounded_channel();
        let server = TcpListener::bind("127.0.0.1:0").await?;
        // OpenAI takes this path and no `localhost`; only the port may vary.
        let back = format!("http://127.0.0.1:{}/auth/callback", server.local_addr()?.port());
        let mut listening = JoinSet::new();
        listening.spawn(listen(server, "/auth/callback", state.clone(), tx));
        let scope = format!("openid profile email offline_access resource.invoke {PLAN_SCOPE}");
        let mut query = vec![
            ("client_id", account.as_ref().map_or(NEW_CLIENT, |a| &a.client_id)),
            ("ext_agent_host_id", host),
            ("response_type", "code"),
            ("redirect_uri", &back),
            ("scope", &scope),
            ("resource", RESOURCE),
            ("state", &state),
            ("nonce", &nonce),
            ("code_challenge_method", "S256"),
            ("code_challenge", &challenge),
        ];
        match &account {
            None => query.push(("agent_name_hint", "nyxar")),
            Some(a) if a.ask_consent => query.push(("prompt", "consent")),
            Some(_) => {}
        }
        let link = Url::parse_with_params(&format!("{site}/api/accounts/authorize"), query)?.into();
        let openai = Some(OpenAi { account, nonce, back });
        Ok(Self { link, site: site.into(), verifier, state, openai, visits, _listening: listening })
    }

    /// Waits for the browser, or for a code from `pasted`, and trades it for a
    /// key. What did not work out but can be tried again goes to `say`. An
    /// attempt at OpenAI ends with the first answer: its secrets work once.
    pub async fn key(mut self, mut pasted: UnboundedReceiver<String>, say: impl Fn(String)) -> Result<String> {
        let end = tokio::time::sleep(PATIENCE);
        tokio::pin!(end);
        loop {
            let (got, browser) = tokio::select! {
                Some((got, browser)) = self.visits.recv() => (got, Some(browser)),
                Some(text) = pasted.recv() => (code_in(&text, &self.state, self.openai.is_some()), None),
                () = &mut end => bail!("{}", tr("Nobody signed in for 10 minutes. Start the sign-in again.", "За 10 минут никто не вошёл. Начни вход заново.")),
            };
            let answered = got.is_ok();
            let key = match (got, &self.openai) {
                (Ok(Answer::Denied), Some(_)) => Err(tr("Access was not granted. Start the sign-in again to retry.", "Доступ не выдан. Начни вход заново, чтобы повторить.").into()),
                (Ok(Answer::Denied), None) => Err(tr("Access was not granted. Open the link again to retry.", "Доступ не выдан. Открой ссылку ещё раз, чтобы повторить.").into()),
                (Ok(Answer::Code(code, client)), Some(o)) => self.account(o, &code, client).await.map(|a| a.to_text()).map_err(|e| format!("{e:#}")),
                (Ok(Answer::Code(code, _)), None) => self.exchange(&code).await.map_err(|e| format!("{e:#}")),
                (Err(e), _) => Err(e),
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
                Err(e) if answered && self.openai.is_some() => bail!(e),
                Err(e) => say(e),
            }
        }
    }

    /// Trades a code of OpenAI for the account.
    async fn account(&self, o: &OpenAi, code: &str, client: Option<String>) -> Result<Account> {
        let known = o.account.as_ref();
        let other = || anyhow!("{}", tr("This is another ChatGPT account. To switch to it, press ctrl+n in the sign-in window or run nyxar login chatgpt --other.", "Это другой аккаунт ChatGPT. Чтобы перейти на него, нажми ctrl+n в окне входа или запусти nyxar login chatgpt --other."));
        let client = match (known, client) {
            (Some(k), Some(c)) if c != k.client_id => return Err(other()),
            (Some(k), _) => k.client_id.clone(),
            (None, Some(c)) if !c.is_empty() && c != NEW_CLIENT => c,
            (None, _) => bail!("{}", tr("OpenAI did not finish the registration. Try again.", "OpenAI не завершил регистрацию. Попробуй ещё раз.")),
        };
        let http = reqwest::Client::builder().timeout(Duration::from_secs(30)).build()?;
        let form = [("grant_type", "authorization_code"), ("client_id", &client), ("code", code), ("code_verifier", &self.verifier), ("redirect_uri", &o.back), ("resource", RESOURCE)];
        let no_link = || tr("OpenAI cannot be reached", "Нет связи с OpenAI");
        let resp = http.post(format!("{}/api/accounts/oauth/token", self.site)).form(&form).send().await.context(no_link())?;
        let status = resp.status();
        let v: Value = serde_json::from_str(&resp.text().await?).unwrap_or_default();
        if !status.is_success() {
            let why = v["error_description"].as_str().or(v["error"]["message"].as_str()).or(v["error"].as_str()).unwrap_or_default();
            bail!("{} ({status}) {why}", tr("OpenAI did not take the code", "OpenAI не принял код"));
        }
        let keys = http.get(format!("{}/.well-known/jwks.json", self.site)).send().await.context(no_link())?.text().await?;
        let keys = serde_json::from_str(&keys).unwrap_or_default();
        let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
        let who = identity(v["id_token"].as_str().unwrap_or_default(), &keys, &client, &o.nonce, now)
            .with_context(|| tr("The answer of OpenAI does not prove who signed in", "Ответ OpenAI не подтверждает, кто вошёл"))?;
        let text = |name: &str| who[name].as_str().unwrap_or_default().to_string();
        if known.is_some_and(|k| !k.subject.is_empty() && k.subject != text("sub")) {
            return Err(other());
        }
        let mut account = Account { client_id: client, subject: text("sub"), email: text("email"), ..Default::default() };
        // Without a list of scopes all of them were granted.
        if v["scope"].as_str().is_none_or(|s| s.split_whitespace().any(|s| s == PLAN_SCOPE)) {
            account.take_tokens(&v)?;
        } else {
            account.ask_consent = true;
        }
        Ok(account)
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

/// A secret and what the sign-in page gets to see of it.
fn pkce() -> Result<(String, String)> {
    let verifier = random()?;
    let challenge = BASE64_URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    Ok((verifier, challenge))
}

/// Checks an ID token of OpenAI and returns what it says about the user.
fn identity(token: &str, keys: &Value, client: &str, nonce: &str, now: u64) -> Result<Value> {
    let decode = |part: &str| BASE64_URL_SAFE_NO_PAD.decode(part).ok();
    let read = |part: &str| serde_json::from_slice::<Value>(&decode(part)?).ok();
    let (signed, signature) = token.rsplit_once('.').context("no ID token")?;
    let (head, body) = signed.split_once('.').context("no ID token")?;
    let (head, claims) = (read(head).context("bad ID token")?, read(body).context("bad ID token")?);
    if head["alg"] != "RS256" {
        bail!("unexpected algorithm");
    }
    let key = keys["keys"].as_array().into_iter().flatten().find(|k| k["kty"] == "RSA" && k["kid"] == head["kid"]).context("unknown key")?;
    let part = |name: &str| decode(key[name].as_str().unwrap_or_default()).context("bad key");
    let key = RsaPublicKeyComponents { n: part("n")?, e: part("e")? };
    let signature = decode(signature).context("bad signature")?;
    key.verify(&RSA_PKCS1_2048_8192_SHA256, signed.as_bytes(), &signature).map_err(|_| anyhow!("wrong signature"))?;
    let for_us = claims["aud"] == client || claims["aud"].as_array().is_some_and(|a| a.iter().any(|a| a == client));
    // A minute for clocks that disagree.
    let fresh = claims["exp"].as_u64().is_some_and(|exp| exp + 60 > now);
    if claims["iss"] != ISSUER || !for_us || claims["nonce"] != nonce || claims["sub"].as_str().is_none_or(str::is_empty) {
        bail!("it is for somebody else");
    }
    if !fresh {
        bail!("it is too old: check the clock of this computer");
    }
    Ok(claims)
}

/// The code in what the user pasted: the code itself, or the address of the
/// page that the browser on another computer could not open.
fn code_in(text: &str, state: &str, whole: bool) -> Result<Answer, String> {
    let text = text.trim();
    match Url::parse(text) {
        Ok(url) => answer_in(&url, state).unwrap_or_else(|| Err(tr("There is no code in this address.", "В этом адресе нет кода.").into())),
        Err(_) if whole => Err(tr("Paste the whole address of the page, not only the code.", "Вставь адрес страницы целиком, а не только код.").into()),
        Err(_) => Ok(Answer::Code(text.into(), None)),
    }
}

/// The answer in the address the browser was sent to. `None` if it is no answer.
fn answer_in(url: &Url, state: &str) -> Option<Result<Answer, String>> {
    let get = |name: &str| url.query_pairs().find(|(k, _)| k == name).map(|(_, v)| v.into_owned());
    let code = get("code").filter(|c| !c.is_empty());
    let denied = get("error").is_some();
    if code.is_none() && !denied {
        return None;
    }
    // A page that nyxar did not send the user to cannot know this. OpenRouter
    // does not promise to send it back with a refusal, which does no harm there.
    let theirs = get("state");
    if theirs.as_deref() != Some(state) && !(denied && theirs.is_none() && url.path() == "/callback") {
        return Some(Err(tr("This answer belongs to another sign-in. Open the link again.", "Этот ответ от другой попытки входа. Открой ссылку ещё раз.").into()));
    }
    Some(Ok(code.filter(|_| !denied).map_or(Answer::Denied, |c| Answer::Code(c, get("client_id")))))
}

async fn listen(server: TcpListener, path: &'static str, state: String, visits: UnboundedSender<Visit>) {
    loop {
        let Ok((browser, _)) = server.accept().await else {
            tokio::time::sleep(Duration::from_millis(100)).await;
            continue;
        };
        // Browsers open connections ahead of time and leave them silent.
        tokio::spawn(visit(browser, path, state.clone(), visits.clone()));
    }
}

async fn visit(mut browser: TcpStream, wanted: &str, state: String, visits: UnboundedSender<Visit>) {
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
    let path = head.strip_prefix("GET ").and_then(|r| r.split(' ').next());
    let url = path.and_then(|p| Url::parse(&format!("http://localhost{p}")).ok()).filter(|u| u.path() == wanted);
    match url.and_then(|u| answer_in(&u, &state)) {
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
pub async fn in_terminal(cfg: &mut Config, id: &str, other: bool) -> Result<()> {
    let entry = cfg.provider_entry(id).filter(|e| offered(id, e)).cloned();
    let Some(entry) = entry else { bail!("{}: {PROVIDER}, {CHATGPT}", tr("You can sign in with an account to", "Войти по аккаунту можно в")) };
    let here = !is_remote();
    let attempt = SignIn::start(id, here, other).await?;
    println!("{} {}:\n\n{}\n", tr("Open this link and sign in to", "Открой ссылку и войди в"), entry.label, attempt.link);
    if here {
        let _ = open_in_browser(&attempt.link);
        println!("{}", tr("Waiting for the browser. If it is on another computer, paste the address it ended up at:", "Жду браузер. Если он на другом компьютере, вставь адрес, на котором он остановился:"));
    } else if id == CHATGPT {
        println!("{}", tr("The last page will not open. Paste its address here:", "Последняя страница не откроется. Вставь сюда её адрес:"));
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
    let model = connect(id, &entry, &key).await?;
    if adopt(cfg, id, &model) {
        cfg.save()?;
    }
    if id == CHATGPT && cfg.provider == id {
        println!("✓ {} {}", tr("You're using your ChatGPT plan. Usage and limits:", "Запросы идут по подписке ChatGPT. Расход и лимиты:"), chatgpt::USAGE_PAGE);
    }
    println!("✓ {} {}", entry.label, tr("is connected. Start nyxar and choose a model with /model.", "подключён. Запусти nyxar и выбери модель через /model."));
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

    /// OpenAI as its guide describes it. The code says what the answer is like.
    struct OpenAiMock {
        url: String,
        nonce: std::sync::Arc<std::sync::Mutex<String>>,
        /// The forms that came to the token endpoint.
        forms: std::sync::Arc<std::sync::Mutex<Vec<HashMap<String, String>>>>,
    }

    impl OpenAiMock {
        async fn new() -> Self {
            use aws_lc_rs::rsa::{KeyPair, KeySize};
            use aws_lc_rs::signature::{KeyPair as _, RSA_PKCS1_SHA256};
            let server = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let mock = Self { url: format!("http://{}", server.local_addr().unwrap()), nonce: Default::default(), forms: Default::default() };
            let (nonce, forms) = (mock.nonce.clone(), mock.forms.clone());
            let own = KeyPair::generate(KeySize::Rsa2048).unwrap();
            let b64 = |b: &[u8]| BASE64_URL_SAFE_NO_PAD.encode(b);
            let keys = json!({"keys": [{"kty": "RSA", "kid": "k1", "n": b64(own.public_key().modulus().big_endian_without_leading_zero()), "e": b64(own.public_key().exponent().big_endian_without_leading_zero())}]});
            tokio::spawn(async move {
                while let Ok((mut s, _)) = server.accept().await {
                    let mut raw = String::new();
                    let body = loop {
                        let mut buf = [0; 4096];
                        let n = s.read(&mut buf).await.unwrap();
                        raw.push_str(std::str::from_utf8(&buf[..n]).unwrap());
                        let Some((head, body)) = raw.split_once("\r\n\r\n") else { continue };
                        let len = head.to_lowercase().lines().find_map(|l| l.strip_prefix("content-length: ")?.parse().ok()).unwrap_or(0);
                        if body.len() >= len {
                            break body.to_string();
                        }
                    };
                    let (status, answer) = if raw.starts_with("GET /.well-known/jwks.json ") {
                        (200, keys.clone())
                    } else {
                        assert!(raw.starts_with("POST /api/accounts/oauth/token "), "{raw}");
                        let form: HashMap<String, String> = Url::parse(&format!("http://x/?{body}")).unwrap().query_pairs().into_owned().collect();
                        let code = form["code"].clone();
                        let of = |code_is: &str, bad: &str, good: &str| if code == code_is { bad.to_string() } else { good.to_string() };
                        let claims = json!({
                            "iss": of("issuer", "https://example.com", ISSUER), "aud": [of("audience", "oaiapp_other", &form["client_id"])],
                            "sub": of("stranger", "user-2", "user-1"), "email": "me@example.com",
                            "nonce": of("nonce", "guess", &nonce.lock().unwrap()), "exp": if code == "old" { 1000 } else { 9_999_999_999_u64 },
                        });
                        let signed = format!("{}.{}", b64(br#"{"alg":"RS256","kid":"k1"}"#), b64(claims.to_string().as_bytes()));
                        let mut signature = vec![0; own.public_modulus_len()];
                        own.sign(&RSA_PKCS1_SHA256, &aws_lc_rs::rand::SystemRandom::new(), signed.as_bytes(), &mut signature).unwrap();
                        signature[9] ^= u8::from(code == "forged");
                        let scope = format!("openid email {}", of("no-plan", "", PLAN_SCOPE));
                        forms.lock().unwrap().push(form);
                        if code == "refused" {
                            (400, json!({"error": "invalid_grant", "error_description": "code expired"}))
                        } else {
                            (200, json!({"access_token": "at", "refresh_token": "rt", "expires_in": 3600, "scope": scope, "id_token": format!("{signed}.{}", b64(&signature))}))
                        }
                    };
                    let answer = answer.to_string();
                    let _ = s.write_all(format!("HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{answer}", answer.len()).as_bytes()).await;
                }
            });
            mock
        }

        /// Signs in with this code. `client` is what the page adds about nyxar.
        async fn sign_in(&self, account: Option<Account>, code: &str, client: &str) -> (HashMap<String, String>, Result<Account, String>) {
            let s = SignIn::at_openai(&self.url, "urn:uuid:1", account).await.unwrap();
            let link = Url::parse(&s.link).unwrap();
            assert_eq!(link.path(), "/api/accounts/authorize");
            let query: HashMap<String, String> = link.query_pairs().into_owned().collect();
            *self.nonce.lock().unwrap() = query["nonce"].clone();
            let end = tokio::spawn(s.key(unbounded_channel().1, |_| {}));
            get(&format!("{}?{code}&state={}{client}", query["redirect_uri"], query["state"])).await;
            let end = end.await.unwrap();
            (query, end.map(|text| Account::parse(&text).unwrap()).map_err(|e| format!("{e:#}")))
        }
    }

    #[tokio::test]
    async fn chatgpt_registers_nyxar_and_lends_the_plan() {
        let openai = OpenAiMock::new().await;
        let (q, end) = openai.sign_in(None, "code=good", "&client_id=oaiapp_1").await;
        assert!(q["redirect_uri"].starts_with("http://127.0.0.1:") && q["redirect_uri"].ends_with("/auth/callback"), "{q:?}");
        assert_eq!((q["client_id"].as_str(), q["agent_name_hint"].as_str(), q["ext_agent_host_id"].as_str()), (NEW_CLIENT, "nyxar", "urn:uuid:1"));
        assert!(q["scope"].contains(PLAN_SCOPE) && q["resource"] == RESOURCE && q["response_type"] == "code");
        let account = end.unwrap();
        assert!(account.is_signed_in());
        assert_eq!((account.client_id.as_str(), account.subject.as_str(), account.email.as_str()), ("oaiapp_1", "user-1", "me@example.com"));
        let form = openai.forms.lock().unwrap()[0].clone();
        assert_eq!((form["client_id"].as_str(), form["grant_type"].as_str(), &form["redirect_uri"]), ("oaiapp_1", "authorization_code", &q["redirect_uri"]));
        assert_eq!(BASE64_URL_SAFE_NO_PAD.encode(Sha256::digest(&form["code_verifier"])), q["code_challenge"]);

        // The next time it is the same client, and the page need not repeat it.
        let (q, end) = openai.sign_in(Some(account.clone()), "code=good", "").await;
        assert!(q["client_id"] == "oaiapp_1" && !q.contains_key("agent_name_hint") && !q.contains_key("prompt"));
        assert_eq!(end.unwrap().client_id, "oaiapp_1");
        // Without the permission there is an account but no tokens, and it asks again.
        let (_, end) = openai.sign_in(Some(account), "code=no-plan", "").await;
        let half = end.unwrap();
        assert!(!half.is_signed_in() && half.access_token.is_empty() && half.client_id == "oaiapp_1");
        let (q, _) = openai.sign_in(Some(half), "code=good", "").await;
        assert_eq!(q["prompt"], "consent");
    }

    #[tokio::test]
    async fn chatgpt_answers_that_prove_nothing_are_refused() {
        let openai = OpenAiMock::new().await;
        for (code, says) in [("forged", "wrong signature"), ("issuer", "somebody else"), ("audience", "somebody else"), ("nonce", "somebody else"), ("old", "clock"), ("refused", "code expired")] {
            let e = openai.sign_in(None, &format!("code={code}"), "&client_id=oaiapp_1").await.1.err().unwrap();
            assert!(e.contains(says), "{code}: {e}");
        }
        let asked = openai.forms.lock().unwrap().len();
        let known = Account { client_id: "oaiapp_1".into(), subject: "user-1".into(), ..Default::default() };
        for (account, answer, client, says) in [
            (None, "code=good", "", "registration"),
            (None, "code=good", "&client_id=dynamic_agent_client", "registration"),
            (None, "error=access_denied", "", "not granted"),
            (Some(known.clone()), "code=good", "&client_id=oaiapp_2", "another ChatGPT account"),
        ] {
            let e = openai.sign_in(account, answer, client).await.1.err().unwrap();
            assert!(e.contains(says), "{says}: {e}");
        }
        assert_eq!(openai.forms.lock().unwrap().len(), asked);
        let e = openai.sign_in(Some(known), "code=stranger", "").await.1.err().unwrap();
        assert!(e.contains("another ChatGPT account"), "{e}");
    }

    #[tokio::test]
    async fn a_stranger_cannot_end_a_chatgpt_sign_in() {
        let openai = OpenAiMock::new().await;
        let s = SignIn::at_openai(&openai.url, "urn:uuid:1", None).await.unwrap();
        let query: HashMap<String, String> = Url::parse(&s.link).unwrap().query_pairs().into_owned().collect();
        *openai.nonce.lock().unwrap() = query["nonce"].clone();
        let (tx, rx) = unbounded_channel();
        let (say, mut said) = unbounded_channel();
        let end = tokio::spawn(s.key(rx, move |e| say.send(e).unwrap()));
        let back = &query["redirect_uri"];
        assert_eq!(get(&back.replace("/auth/callback", "/callback?code=x")).await.0, 404);
        for bad in ["error=access_denied", "error=access_denied&state=guess", "code=good&state=guess"] {
            get(&format!("{back}?{bad}")).await;
            assert!(said.recv().await.unwrap().contains("another sign-in"));
        }
        // From another computer it takes the whole address.
        tx.send("good".into()).unwrap();
        assert!(said.recv().await.unwrap().contains("whole address"));
        tx.send(format!("{back}?code=good&state={}&client_id=oaiapp_1", query["state"])).unwrap();
        assert!(end.await.unwrap().is_ok());
    }

    #[test]
    fn only_the_real_ones_have_a_sign_in() {
        let mut all = nyxar_config::builtin_providers();
        let with: Vec<_> = all.iter().filter(|(id, e)| offered(id, e)).map(|(id, _)| id.clone()).collect();
        assert_eq!(with, [CHATGPT, PROVIDER]);
        all.get_mut(CHATGPT).unwrap().base_url = "https://api.openai.com.example.com/v1".into();
        assert!(!offered(CHATGPT, &all[CHATGPT]));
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
