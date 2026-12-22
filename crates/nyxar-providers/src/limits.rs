//! Context windows, and telling a limit that passes from one that stays.

use std::collections::BTreeMap;
use std::sync::RwLock;

/// Set in the config, by the start of the model name.
static CONFIGURED: RwLock<BTreeMap<String, u64>> = RwLock::new(BTreeMap::new());
/// Reported by a provider's model list.
static REPORTED: RwLock<BTreeMap<String, u64>> = RwLock::new(BTreeMap::new());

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

pub fn set_context_windows(windows: &BTreeMap<String, u64>) {
    *CONFIGURED.write().unwrap_or_else(|e| e.into_inner()) = windows.clone();
}

pub(crate) fn report_context_window(model: &str, tokens: u64) {
    if tokens > 0 {
        REPORTED.write().unwrap_or_else(|e| e.into_inner()).insert(model.to_string(), tokens);
    }
}

/// How many tokens a model can hold: from the config, from the provider, or
/// what is known about its family.
pub fn context_window(model: &str) -> u64 {
    // OpenRouter puts the maker first: google/gemini-…
    let bare = model.rsplit('/').next().unwrap_or(model);
    let set = CONFIGURED.read().unwrap_or_else(|e| e.into_inner());
    let own = set.iter().filter(|(k, v)| **v > 0 && (model.starts_with(k.as_str()) || bare.starts_with(k.as_str()))).max_by_key(|(k, _)| k.len());
    if let Some((_, n)) = own {
        return *n;
    }
    if let Some(n) = REPORTED.read().unwrap_or_else(|e| e.into_inner()).get(model) {
        return *n;
    }
    KNOWN.iter().filter(|(k, _)| bare.starts_with(k)).max_by_key(|(k, _)| k.len()).map_or(DEFAULT, |(_, n)| *n)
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
        assert_eq!(context_window("claude-opus-5-5"), 1_000_000);
        assert_eq!(context_window("google/gemini-2.5-pro"), 1_048_576);
        assert_eq!(context_window("some-local-model"), DEFAULT);
        report_context_window("test-reported", 32_768);
        assert_eq!(context_window("test-reported"), 32_768);
        set_context_windows(&BTreeMap::from([("test-".into(), 8_192), ("test-own".into(), 16_384)]));
        assert_eq!(context_window("test-own:7b"), 16_384);
        assert_eq!(context_window("test-reported"), 8_192);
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
