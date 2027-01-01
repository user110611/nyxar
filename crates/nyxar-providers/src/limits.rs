//! Context windows and answer lengths, and telling a limit that passes from one that stays.

use std::collections::BTreeMap;
use std::sync::RwLock;

/// Set in the config, by the start of the model name.
static CONFIGURED: RwLock<BTreeMap<String, u64>> = RwLock::new(BTreeMap::new());
/// Reported by a provider's model list.
static REPORTED: RwLock<BTreeMap<String, u64>> = RwLock::new(BTreeMap::new());
/// What the server turned out to take: from a refusal, or from a local server
/// that says how it has loaded the model. Nothing else can go above it. The
/// same model may have more room elsewhere, so the provider is in the key.
static REAL: RwLock<BTreeMap<String, u64>> = RwLock::new(BTreeMap::new());

/// The same three for the longest answer; the last comes from a refusal.
static ANSWER_SET: RwLock<BTreeMap<String, u64>> = RwLock::new(BTreeMap::new());
static ANSWER_REPORTED: RwLock<BTreeMap<String, u64>> = RwLock::new(BTreeMap::new());
static ANSWER_LEARNED: RwLock<BTreeMap<String, u64>> = RwLock::new(BTreeMap::new());

type Limits = RwLock<BTreeMap<String, u64>>;

fn read(m: &Limits) -> std::sync::RwLockReadGuard<'_, BTreeMap<String, u64>> {
    m.read().unwrap_or_else(|e| e.into_inner())
}

fn put(m: &Limits, model: &str, tokens: u64) {
    if tokens > 0 {
        m.write().unwrap_or_else(|e| e.into_inner()).insert(model.to_string(), tokens);
    }
}

/// Model families whose window differs from the default. The longest match wins.
const KNOWN: &[(&str, u64)] = &[
    ("claude-", 1_000_000),
    ("claude-3", 200_000),
    ("claude-haiku-4", 200_000),
    ("gemini-", 1_048_576),
    ("gpt-4.1", 1_047_576),
    ("gpt-5", 400_000),
    ("o3", 200_000),
    ("o4", 200_000),
];
const DEFAULT: u64 = 128_000;

/// Takes over what the config says about models.
pub fn set_limits(windows: &BTreeMap<String, u64>, answers: &BTreeMap<String, u64>) {
    let before = std::mem::replace(&mut *CONFIGURED.write().unwrap_or_else(|e| e.into_inner()), windows.clone());
    if before != *windows {
        forget_real_windows();
    }
    *ANSWER_SET.write().unwrap_or_else(|e| e.into_inner()) = answers.clone();
}

/// The user may have given a model more room on the server, so every one gets
/// another try.
pub fn forget_real_windows() {
    REAL.write().unwrap_or_else(|e| e.into_inner()).clear();
}

/// The entry for a model: the longest key that its name starts with.
pub fn for_model(map: &BTreeMap<String, u64>, model: &str) -> Option<u64> {
    // OpenRouter puts the maker first: google/gemini-…
    let bare = model.rsplit('/').next().unwrap_or(model);
    let own = map.iter().filter(|(k, v)| **v > 0 && (model.starts_with(k.as_str()) || bare.starts_with(k.as_str())));
    own.max_by_key(|(k, _)| k.len()).map(|(_, n)| *n)
}

pub(crate) fn report_answer_limit(model: &str, tokens: u64) {
    put(&ANSWER_REPORTED, model, tokens);
}

pub(crate) fn learn_answer_limit(model: &str, tokens: u32) {
    put(&ANSWER_LEARNED, model, tokens.into());
}

/// How long an answer to ask for when `wanted` tokens would be welcome. The
/// config may raise it, unless the provider refused that much before.
pub fn answer_tokens(model: &str, wanted: u32) -> u32 {
    let set = for_model(&read(&ANSWER_SET), model);
    let base = set.map_or(wanted, |n| n.try_into().unwrap_or(u32::MAX));
    fit_answer(model, base)
}

/// `wanted`, or less if the model does not take that much.
pub(crate) fn fit_answer(model: &str, wanted: u32) -> u32 {
    let most = for_model(&read(&ANSWER_SET), model).or_else(|| read(&ANSWER_REPORTED).get(model).copied());
    let learned = read(&ANSWER_LEARNED).get(model).copied();
    [most, learned].into_iter().flatten().fold(wanted, |a, n| a.min(n.try_into().unwrap_or(u32::MAX)))
}

/// What a provider that found `max_tokens` too high would take instead.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Room {
    /// The model never writes more than this.
    Answer(u32),
    /// This much is left beside the conversation in a window of `window`.
    Beside { left: u32, window: u64 },
}

/// Reads that from the error; `asked` is what was refused.
pub(crate) fn room_for_answer(error: &str, model: &str, asked: u32) -> Option<Room> {
    if is_limit(error) {
        return None;
    }
    // Before the first colon stand the provider and the HTTP status.
    let e = error.split_once(": ").map_or(error, |(_, r)| r).replace(model, "").to_lowercase();
    let signs = ["max_tokens", "max_completion_tokens", "max_new_tokens", "completion tokens", "in the completion", "token limit must"];
    if !signs.iter().any(|s| e.contains(s)) {
        return None;
    }
    if let Some((_, rest)) = e.split_once("context length") {
        let window = numbers(rest).next()?;
        let before = |mark: &str| e.split_once(mark).and_then(|(head, _)| numbers(head).last());
        let used = [" in the messages", " input tokens", " tokens from the input", " of text input"].iter().find_map(|m| before(m))?;
        let left = window.checked_sub(used).filter(|n| *n >= 256)?.min(asked.checked_sub(1)?.into());
        return Some(Room::Beside { left: left as u32, window });
    }
    let named = numbers(&e).filter(|n| (16..asked.into()).contains(n)).max();
    // Some only say that it is too much.
    let guess = (asked > 1024).then_some(u64::from(asked) / 4);
    named.or(guess).map(|n| Room::Answer(n as u32))
}

/// The whole numbers in a text; 8,192 is one of them.
fn numbers(text: &str) -> impl Iterator<Item = u64> + '_ {
    let b = text.as_bytes();
    let joins = |i: usize| b[i] == b',' && i > 0 && b[i - 1].is_ascii_digit() && b.get(i + 1..i + 4).is_some_and(|d| d.iter().all(u8::is_ascii_digit));
    let mut i = 0;
    std::iter::from_fn(move || {
        while i < b.len() && !b[i].is_ascii_digit() {
            i += 1;
        }
        let mut digits = String::new();
        while i < b.len() && (b[i].is_ascii_digit() || joins(i)) {
            if b[i] != b',' {
                digits.push(b[i] as char);
            }
            i += 1;
        }
        (!digits.is_empty()).then(|| digits.parse().unwrap_or(u64::MAX))
    })
}

pub(crate) fn report_context_window(model: &str, tokens: u64) {
    put(&REPORTED, model, tokens);
}

/// Whether the provider or the user has said how much a model can hold.
pub(crate) fn is_window_known(model: &str) -> bool {
    for_model(&read(&CONFIGURED), model).is_some() || read(&REPORTED).contains_key(model)
}

/// The smallest window that a refusal may teach. A lower number in it means
/// something else.
const SMALLEST: u64 = 1_024;

pub(crate) fn learn_context_window(provider: &str, model: &str, tokens: u64) {
    if tokens >= SMALLEST {
        put(&REAL, &at(provider, model), tokens);
    }
}

fn at(provider: &str, model: &str) -> String {
    format!("{provider}\0{model}")
}

/// Where the size of a window comes from.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum WindowFrom {
    /// The user set it.
    Config,
    /// The server takes no more than this.
    Server,
    /// The provider says so, or it is known about the family.
    Model,
    /// Nobody knows.
    Guess,
}

/// What the user has set for a model.
pub fn own_window(model: &str) -> Option<u64> {
    for_model(&read(&CONFIGURED), model)
}

/// How many tokens a model can hold at a provider: from the config, from the
/// provider, or what is known about its family.
pub fn context_window(provider: &str, model: &str) -> u64 {
    window_and_source(provider, model).0
}

pub fn window_and_source(provider: &str, model: &str) -> (u64, WindowFrom) {
    let known = || {
        let bare = model.rsplit('/').next().unwrap_or(model);
        KNOWN.iter().filter(|(k, _)| bare.starts_with(k)).max_by_key(|(k, _)| k.len()).map(|(_, n)| *n)
    };
    let set = own_window(model).map(|n| (n, WindowFrom::Config));
    let said = set.or_else(|| read(&REPORTED).get(model).copied().or_else(known).map(|n| (n, WindowFrom::Model)));
    match (said, read(&REAL).get(&at(provider, model)).copied()) {
        (Some((n, _)), Some(real)) if real < n => (real, WindowFrom::Server),
        (Some(said), _) => said,
        (None, Some(real)) => (real, WindowFrom::Server),
        (None, None) => (DEFAULT, WindowFrom::Guess),
    }
}

/// Whether a provider refused because the conversation does not fit into the
/// model. A shorter one would do.
pub fn is_too_long(error: &str) -> bool {
    let e = error.to_lowercase();
    let signs = [
        "prompt is too long",
        "input tokens exceed",
        "context_length_exceeded",
        "maximum context length",
        "context length of",
        "context window",
        "available context size",
        "context size has been exceeded",
        "context overflow",
        "input token count",
        "input is too long",
        "exceeds the maximum number of tokens",
        "greater than the context length",
    ];
    !is_limit(error) && signs.iter().any(|s| e.contains(s))
}

/// The size of the window that such a refusal names.
pub(crate) fn window_in(error: &str) -> Option<u64> {
    let e = error.to_lowercase();
    let after = |mark: &str| e.split_once(mark).and_then(|(_, rest)| numbers(rest).next());
    let named = [
        // OpenAI, vLLM, OpenRouter: maximum context length is 8192 tokens.
        "maximum context length is ",
        "maximum context length of ",
        // GPT-5: input tokens exceed the configured limit of 272000 tokens.
        "configured limit of ",
        // LM Studio: the model is loaded with context length of only 4096 tokens.
        "context length of only ",
        // llama.cpp: exceeds the available context size (8192 tokens).
        "available context size (",
        // Gemini: exceeds the maximum number of tokens allowed (1048576).
        "maximum number of tokens allowed (",
    ];
    let named = named.iter().find_map(|m| after(m));
    // Anthropic: prompt is too long: 210000 tokens > 200000 maximum.
    named.or_else(|| after("prompt is too long").and_then(|_| after(" > "))).filter(|n| *n >= SMALLEST)
}

/// Whether a provider refused because of a limit: too many requests, no
/// credit left or no free capacity.
pub fn is_limit(error: &str) -> bool {
    is_temporary(error) || is_spent(error)
}

/// The account ran out; waiting does not help.
fn is_spent(error: &str) -> bool {
    let e = error.to_lowercase();
    ["quota", "credit balance", "insufficient credit", "insufficient_quota", "usage limit", "billing"].iter().any(|s| e.contains(s))
}

/// Whether the same request may work a little later.
pub fn is_temporary(error: &str) -> bool {
    let e = error.to_lowercase();
    let signs = ["rate limit", "rate_limit", "ratelimit", "too many requests", "returned 429", "overloaded", "returned 529", "returned 503"];
    signs.iter().any(|s| e.contains(s)) && !is_spent(error)
}

/// The wait a provider asked for, in seconds: "retry after 20", "try again in 1.5s".
pub fn asked_wait(error: &str) -> Option<u64> {
    let e = error.to_lowercase();
    let rest = ["retry after ", "try again in ", "retry in "].iter().find_map(|s| e.split_once(s)).map(|(_, r)| r)?;
    let end = rest.find(|c: char| !c.is_ascii_digit() && c != '.').unwrap_or(rest.len());
    let n: f64 = rest[..end].trim_end_matches('.').parse().ok()?;
    let unit = rest[end..].trim_start();
    let secs = if unit.starts_with("ms") {
        n / 1000.0
    } else if unit.starts_with('m') {
        n * 60.0
    } else if unit.starts_with('h') {
        n * 3600.0
    } else {
        n
    };
    Some(secs.ceil() as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_context_windows() {
        assert_eq!(context_window("a", "claude-opus-5-5"), 1_000_000);
        assert_eq!(context_window("a", "google/gemini-2.5-pro"), 1_048_576);
        assert_eq!(context_window("a", "some-local-model"), DEFAULT);
        report_context_window("test-reported", 32_768);
        assert_eq!(context_window("a", "test-reported"), 32_768);
        set_limits(&BTreeMap::from([("test-".into(), 8_192), ("test-own".into(), 16_384)]), &BTreeMap::from([("answer-set".into(), 2_000)]));
        assert_eq!(context_window("a", "test-own:7b"), 16_384);
        assert_eq!(window_and_source("a", "test-reported"), (8_192, WindowFrom::Config));
        // The server has the last word, but only to make it smaller.
        learn_context_window("a", "test-own:7b", 4_096);
        learn_context_window("a", "test-reported", 65_536);
        learn_context_window("a", "found-out", 40_000);
        assert_eq!(window_and_source("a", "test-own:7b"), (4_096, WindowFrom::Server));
        assert_eq!(window_and_source("a", "test-reported"), (8_192, WindowFrom::Config));
        assert_eq!(window_and_source("a", "found-out"), (40_000, WindowFrom::Server));
        // And only for itself.
        assert_eq!(context_window("b", "test-own:7b"), 16_384);
        assert_eq!(window_and_source("a", "nobody-knows").1, WindowFrom::Guess);

        assert_eq!(answer_tokens("answer-free", 64_000), 64_000);
        report_answer_limit("answer-reported", 512);
        assert_eq!((answer_tokens("answer-reported", 64_000), fit_answer("answer-reported", 100)), (512, 100));
        // The config wins over the list of models, but not over a refusal.
        report_answer_limit("answer-set:7b", 512);
        assert_eq!((answer_tokens("x/answer-set:7b", 100), answer_tokens("answer-set:7b", 64_000)), (2_000, 2_000));
        learn_answer_limit("answer-set:7b", 1_024);
        assert_eq!(answer_tokens("answer-set:7b", 64_000), 1_024);
    }

    #[test]
    fn reads_how_long_an_answer_may_be() {
        let room = |e: &str| room_for_answer(e, "acme/m-900", 64_000);
        for (e, n) in [
            (r#"horde returned 400 Bad Request: {"error":{"message":"max_tokens: The token limit must be between 16 and 16384.","param":"max_tokens"}}"#, 16_384),
            ("x returned 400 Bad Request: Invalid max_tokens value, the valid range of max_tokens is [1, 8192]", 8_192),
            ("x returned 400 Bad Request: max_tokens is too large: 64000. This model supports at most 4,096 completion tokens, whereas you provided 64000.", 4_096),
            ("x returned 400 Bad Request: `max_tokens` must be less than or equal to `8192`, the maximum value for this model", 8_192),
            ("Anthropic: max_tokens: 64000 > 32000, which is the maximum allowed number of output tokens for acme/m-900", 32_000),
            // The number in the name and the status are not limits.
            ("x returned 400 Bad Request: max_tokens is too large for acme/m-900", 16_000),
        ] {
            assert_eq!(room(e), Some(Room::Answer(n)), "{e}");
        }
        let beside = |left, window| Some(Room::Beside { left, window });
        assert_eq!(
            room("x returned 400: This model's maximum context length is 32768 tokens. However, you requested 65200 tokens (1200 in the messages, 64000 in the completion)."),
            beside(31_568, 32_768)
        );
        assert_eq!(
            room("x returned 400: 'max_tokens' or 'max_completion_tokens' is too large: 64000. This model's maximum context length is 8192 tokens and your request has 1000 input tokens (64000 > 8192 - 1000)."),
            beside(7_192, 8_192)
        );
        // Nothing to gain from a shorter answer.
        for e in [
            "x returned 400: This model's maximum context length is 8192 tokens. However, your messages resulted in 9000 tokens.",
            "x returned 400: This model's maximum context length is 8192 tokens. However, you requested 73000 tokens (9000 in the messages, 64000 in the completion).",
            "x returned 429: Rate limit reached for max_tokens, limit 30000 per minute",
            "x returned 401 Unauthorized: bad key",
        ] {
            assert_eq!(room(e), None, "{e}");
        }
        assert_eq!(room_for_answer("x: max_tokens is wrong", "m", 512), None);
    }

    #[test]
    fn knows_when_a_conversation_does_not_fit() {
        for (e, window) in [
            ("Anthropic: prompt is too long: 210000 tokens > 200000 maximum", Some(200_000)),
            ("x returned 400: This model's maximum context length is 8,192 tokens. However, your messages resulted in 9000 tokens.", Some(8_192)),
            ("x returned 400: Input tokens exceed the configured limit of 272000 tokens. Your messages resulted in 274000 tokens.", Some(272_000)),
            ("x returned 400: request (9000 tokens) exceeds the available context size (4096 tokens), try increasing it", Some(4_096)),
            ("x returned 400: Trying to keep the first 9000 tokens, but the model is loaded with context length of only 4096 tokens", Some(4_096)),
            ("x returned 400: The input token count (1200000) exceeds the maximum number of tokens allowed (1048576).", Some(1_048_576)),
            (r#"x returned 400: {"error":{"code":"context_length_exceeded","message":"Your input exceeds the context window of this model."}}"#, None),
            ("x returned 400: The number of tokens to keep from the initial prompt is greater than the context length.", None),
        ] {
            assert!(is_too_long(e), "{e}");
            assert_eq!(window_in(e), window, "{e}");
        }
        for e in ["x returned 429: Rate limit reached: the input token count per minute is 30000", "x returned 401 Unauthorized", "connection refused"] {
            assert!(!is_too_long(e), "{e}");
        }
    }

    #[test]
    fn tells_limits_from_failures() {
        for e in ["openai returned 429 Too Many Requests: slow down", "Anthropic: rate_limit_error", "Overloaded"] {
            assert!(is_temporary(e) && is_limit(e), "{e}");
        }
        for e in ["openai returned 429: You exceeded your current quota", "Your credit balance is too low"] {
            assert!(!is_temporary(e) && is_limit(e), "{e}");
        }
        for e in ["openai returned 401 Unauthorized", "no such file: notes-429.txt", "connection refused"] {
            assert!(!is_limit(e), "{e}");
        }
    }

    #[test]
    fn reads_the_asked_wait() {
        assert_eq!(asked_wait("Rate limit reached. Please try again in 1.5s."), Some(2));
        assert_eq!(asked_wait("returned 429 (retry after 20): slow down"), Some(20));
        assert_eq!(asked_wait("try again in 250ms"), Some(1));
        assert_eq!(asked_wait("try again in 2m"), Some(120));
        assert_eq!(asked_wait("try again later"), None);
    }
}
