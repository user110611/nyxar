//! Interface strings. English and Russian stand side by side in the code; a
//! further language is a table of its own that is looked up by the English.

use std::collections::HashMap;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::italian;

/// The languages of the interface, as the config and `/lang` name them.
pub const LANGUAGES: &[&str] = &["en", "ru", "it"];

/// The place of the current one in `LANGUAGES`.
static CURRENT: AtomicUsize = AtomicUsize::new(0);

static ITALIAN: LazyLock<HashMap<&str, &str>> = LazyLock::new(|| {
    let all = italian::PHRASES.iter();
    #[cfg(test)]
    let all = all.chain(italian::STORY);
    all.copied().collect()
});

/// The language that a name such as `it` or `it_IT.UTF-8` stands for.
pub fn known(name: &str) -> Option<&'static str> {
    let code = name.split(['_', '-', '.']).next().unwrap_or("").to_lowercase();
    LANGUAGES.iter().copied().find(|l| *l == code)
}

pub fn set_language(name: &str) {
    let l = known(name).unwrap_or("en");
    CURRENT.store(LANGUAGES.iter().position(|x| *x == l).unwrap_or(0), Ordering::Relaxed);
}

pub fn language() -> &'static str {
    LANGUAGES[CURRENT.load(Ordering::Relaxed)]
}

/// Picks the string for the current language.
pub fn tr<'a>(en: &'a str, ru: &'a str) -> &'a str {
    match language() {
        "ru" => ru,
        "it" => ITALIAN.get(en).copied().unwrap_or(en),
        _ => en,
    }
}

/// Picks the noun form for a count: `[line, lines]` or `[строка, строки, строк]`.
pub fn plural(n: usize, en: [&'static str; 2], ru: [&'static str; 3]) -> &'static str {
    if language() != "ru" {
        let word = if n == 1 { en[0] } else { en[1] };
        return tr(word, word);
    }
    match (n % 10, n % 100) {
        (_, 11..=14) => ru[2],
        (1, _) => ru[0],
        (2..=4, _) => ru[1],
        _ => ru[2],
    }
}

/// Short words of the interface in English and Russian.
const TERMS: &[(&str, &str)] = &[
    ("Ask nyxar anything · / commands · @ files · ! shell", "Спроси nyxar · / команды · @ файлы · ! shell"),
    ("Thinking", "Думаю"),
    ("Working", "Работаю"),
    ("esc to interrupt", "esc — прервать"),
    ("Permission", "Разрешение"),
    ("Allow once", "Разрешить один раз"),
    ("Allow for this session", "Разрешить на сессию"),
    ("Deny and tell nyxar what to do instead", "Отклонить и объяснить, что делать"),
    ("↑↓ select · enter confirm · esc deny", "↑↓ выбор · enter подтвердить · esc отклонить"),
    ("Connect a provider", "Подключить провайдера"),
    ("Select model", "Выбор модели"),
    ("Who works along", "Кто помогает"),
    ("Resume a session", "Продолжить сессию"),
    ("Rewind to", "Откатить к"),
    ("connected", "подключён"),
    ("from env", "из env"),
    ("not connected", "не подключён"),
    ("no key needed", "ключ не нужен"),
    ("search", "поиск"),
    ("Effort", "Размышление"),
    ("Interrupted", "Прервано"),
    ("queued", "в очереди"),
    ("Press ctrl+c again to exit", "Нажми ctrl+c ещё раз для выхода"),
    ("Stored in the system keychain, never in plain text", "Хранится в системном хранилище, не в открытом виде"),
    ("Loading models…", "Загружаю модели…"),
    ("No sessions yet", "Сессий пока нет"),
    ("Type a message, press enter", "Напиши сообщение и нажми enter"),
];

/// Looks up the translation of a known English string.
pub fn t(en: &'static str) -> &'static str {
    tr(en, TERMS.iter().find(|(from, _)| *from == en).map_or(en, |(_, to)| to))
}

/// Messages in English and Russian; `{}` stands for any text.
const MESSAGES: &[(&str, &str)] = &[
    ("Wait until the current turn ends to switch models.", "Дождись конца ответа, чтобы сменить модель."),
    ("Wait until the current turn ends.", "Дождись конца ответа."),
    ("wait until the current turn ends", "дождись конца ответа"),
    ("No such session.", "Такой сессии нет."),
    ("Nothing to fork yet.", "Копировать пока нечего."),
    ("Nothing to export yet.", "Сохранять пока нечего."),
    ("Forked; you are in the copy.", "Сессия скопирована, ты в копии."),
    ("Forked: you are now in a copy of this session.", "Сессия скопирована, ты в копии."),
    ("Rewound: files and conversation are back to before that prompt.", "Откат готов: файлы и разговор снова такие, как до того запроса."),
    ("Pick a model for this provider with /model.", "Выбери модель этого провайдера через /model."),
    ("Model: {}", "Модель: {}"),
    ("Effort: {}", "Размышление: {}"),
    ("Mode: {}", "Режим: {}"),
    ("Profile: {}", "Профиль: {}"),
    ("Profiles: {}", "Профили: {}"),
    ("No profiles in config.toml.", "В config.toml нет профилей."),
    ("Resumed: untitled session", "Продолжена сессия без названия"),
    ("Resumed: {}", "Продолжена сессия: {}"),
    ("Compacting…", "Сжимаю разговор…"),
    ("Conversation compacted.", "Разговор сжат."),
    ("Earlier conversation was compacted.", "Начало разговора было сжато."),
    ("Context is almost full; compacting first.", "Контекст почти заполнен, сначала сжимаю разговор."),
    (
        "{} holds {} tokens, and the instructions and tools of nyxar alone take about {}. Give it more: see /context.",
        "В {} помещается {} токенов, а одни инструкции и инструменты nyxar занимают около {}. Дай ей больше: /context.",
    ),
    (
        "The server gives {} only {} tokens of context, less than set in nyxar. The smaller number counts.",
        "Сервер даёт модели {} только {} токенов контекста, меньше, чем задано в nyxar. Считается меньшее число.",
    ),
    (
        "The context of this model is too small for this task. Give it more with /context, or pick another model.",
        "Контекст этой модели слишком мал для такой задачи. Увеличь его через /context или выбери другую модель.",
    ),
    ("The reply reached the output limit and was cut off.", "Ответ упёрся в лимит длины и оборвался."),
    ("The model declined; a fallback model is answering.", "Модель отказалась, отвечает запасная."),
    ("The model declined this request ({}).", "Модель отказалась отвечать ({})."),
    ("Budget of {} reached; stopping.", "Бюджет {} исчерпан, останавливаюсь."),
    ("Stopped: {}", "Остановлено: {}"),
    ("{}. Retrying on {}.", "{}. Повторяю на {}."),
    ("{} could not search: {}. Searching with Exa.", "{} не смог найти: {}. Ищу через Exa."),
    ("Running checks…", "Проверяю…"),
    ("Comparing {} and {}…", "Сравниваю {} и {}…"),
    ("Exported to {}", "Сохранено в {}"),
    ("Key for {} removed from the keychain.", "Ключ {} удалён из хранилища."),
    ("Key for {} removed", "Ключ {} удалён"),
    ("Could not save the session: {}", "Не удалось сохранить сессию: {}"),
    ("Compact failed: {}", "Не удалось сжать разговор: {}"),
    ("{} is not connected. Sign in with /login.", "{} не подключён. Войди через /login."),
    ("MCP: {} servers, {} tools", "MCP: серверов {}, инструментов {}"),
    ("This session: {} input, {} output tokens · {}", "Эта сессия: {} токенов на входе, {} на выходе · {}"),
    ("Of the input, {} tokens came from the provider's cache, at a lower price.", "Из них {} токенов на входе взяты из кэша провайдера, по сниженной цене."),
    ("Every request sends the whole conversation again, so the total is larger than the context.", "Каждый запрос заново отправляет весь разговор, поэтому всего токенов больше, чем в контексте."),
    ("Usage: {}", "Как вводить: {}"),
    ("The user declined this call and said: {}", "Отклонено. Твой ответ: {}"),
    ("The user declined this call. Ask what they want instead.", "Отклонено."),
    ("Blocked by a pre_tool hook: {}", "Остановлено хуком pre_tool: {}"),
    ("Session deleted", "Сессия удалена"),
    ("Press ctrl+d again to delete this session for good", "Нажми ctrl+d ещё раз, чтобы удалить сессию навсегда"),
    ("Testing…", "Проверяю…"),
    ("Testing {}…", "Проверяю {}…"),
    ("✓ Connection works.", "✓ Подключение работает."),
    ("✓ Connection works: {} models available.", "✓ Подключение работает, моделей: {}."),
    ("{} Test failed: {}", "{} Проверка не прошла: {}"),
    ("✗ Enter a name", "✗ Введи название"),
    ("✗ Enter a base URL starting with http", "✗ Введи адрес, который начинается с http"),
    ("✗ Paste an API key first", "✗ Сначала вставь ключ API"),
    ("Save the endpoint first, then test it from the list.", "Сначала сохрани адрес, потом проверь его из списка."),
    ("OpenAI-compatible /chat/completions. The key may be empty.", "Адрес, совместимый с OpenAI /chat/completions. Ключ можно не указывать."),
    ("Custom endpoint", "Свой адрес"),
    ("Doctor", "Проверка"),
    ("Todos", "Задачи"),
    ("Permissions", "Права"),
    ("Usage, last 30 days", "Расход за 30 дней"),
    ("↑↓ select · ←→ effort · ctrl+k context · enter apply · esc close", "↑↓ выбор · ←→ размышление · ctrl+k контекст · enter применить · esc закрыть"),
    ("↑↓ select · enter add or remove · type to search · esc close", "↑↓ выбор · enter добавить или убрать · буквы для поиска · esc закрыть"),
    ("enter connect · ctrl+t test · ctrl+x remove key · esc close", "enter подключить · ctrl+t проверить · ctrl+x удалить ключ · esc закрыть"),
    ("type free for models that cost nothing · enter apply · esc close", "набери free, чтобы увидеть бесплатные · enter применить · esc закрыть"),
    ("ChatGPT has signed you out. Sign in again with /login.", "ChatGPT завершил вход. Войди ещё раз через /login."),
    ("The usage limit of your ChatGPT plan is reached. What is left and the limit for nyxar: {}", "Лимит подписки ChatGPT исчерпан. Остаток и лимит для nyxar: {}"),
    ("This ChatGPT account cannot lend its plan to nyxar: that takes Plus or Pro. With /login you can use an API key or OpenRouter.", "Подпиской этого аккаунта ChatGPT в nyxar пользоваться нельзя: нужна Plus или Pro. Через /login можно подключить ключ или OpenRouter."),
    ("{} connected.", "{}: подключено."),
    ("Local servers need no key. Press enter to use it.", "Локальному серверу ключ не нужен. Нажми enter."),
    ("Paste the key and press enter.", "Вставь ключ и нажми enter."),
    ("enter resume · ctrl+f fork · ctrl+d delete · type to search · esc close", "enter продолжить · ctrl+f копия · ctrl+d удалить · буквы для поиска · esc закрыть"),
    ("type to search · enter insert · esc close", "буквы для поиска · enter вставить · esc закрыть"),
    ("enter restore files and conversation to before this prompt · esc close", "enter вернуть файлы и разговор к моменту до запроса · esc закрыть"),
    ("History", "История"),
];

/// Translates a finished message. An unknown one stays as it is.
pub fn msg(en: &str) -> String {
    if language() == "en" {
        return en.to_string();
    }
    MESSAGES.iter().find_map(|(from, ru)| fill(en, from, tr(from, ru))).unwrap_or_else(|| en.to_string())
}

/// Matches `text` against `from` and puts what stood for `{}` into `to`.
fn fill(text: &str, from: &str, to: &str) -> Option<String> {
    let mut parts = from.split("{}");
    let mut rest = text.strip_prefix(parts.next()?)?;
    let parts: Vec<&str> = parts.collect();
    let mut out = to.to_string();
    for (i, part) in parts.iter().enumerate() {
        let end = if i + 1 < parts.len() { rest.find(part)? } else { rest.len().checked_sub(part.len()).filter(|n| rest.is_char_boundary(*n) && rest.ends_with(part))? };
        // A mark that cannot come back in the text that was put in.
        out = out.replacen("{}", &rest[..end].replace("{}", "{\u{0}}"), 1);
        rest = &rest[end + part.len()..];
    }
    rest.is_empty().then(|| out.replace("{\u{0}}", "{}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fills_messages() {
        let f = |t: &str| MESSAGES.iter().find_map(|(from, to)| fill(t, from, to));
        assert_eq!(f("Model: gpt {}").as_deref(), Some("Модель: gpt {}"));
        assert_eq!(f("Comparing a and b…").as_deref(), Some("Сравниваю a и b…"));
        assert_eq!(f("busy. Retrying on x.").as_deref(), Some("busy. Повторяю на x."));
        assert_eq!(f("Session deleted"), Some("Сессия удалена".into()));
        assert_eq!(f("something else"), None);
        for (en, ru) in MESSAGES {
            assert_eq!(en.matches("{}").count(), ru.matches("{}").count(), "{en}");
        }
    }

    #[test]
    fn languages_go_by_their_names() {
        for (name, want) in [("it", Some("it")), ("it_IT.UTF-8", Some("it")), ("RU", Some("ru")), ("en-US", Some("en")), ("item", None), ("", None)] {
            assert_eq!(known(name), want, "{name}");
        }
    }

    /// The string literal that `s` starts with, and what comes after it.
    fn literal(s: &str) -> Option<(String, &str)> {
        let mut out = String::new();
        let mut it = s.trim_start().strip_prefix('"')?.chars();
        loop {
            match it.next()? {
                '"' => return Some((out, it.as_str())),
                '\\' => match it.next()? {
                    'n' => out.push('\n'),
                    '\r' | '\n' => it = it.as_str().trim_start().chars(),
                    c => out.push(c),
                },
                c => out.push(c),
            }
        }
    }

    /// Everything the program says has to be in the Italian table.
    #[test]
    fn italian_is_complete() {
        let mut said: Vec<String> = Vec::new();
        for file in std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/src")).unwrap().flatten() {
            let name = file.file_name();
            // Pictures tell a story of their own, and this file holds the tables.
            if ["shot.rs", "i18n.rs", "italian.rs"].iter().any(|n| name == *n) {
                continue;
            }
            let text = std::fs::read_to_string(file.path()).unwrap();
            for call in ["tr(", "t("] {
                for (at, _) in text.match_indices(call) {
                    if !text[..at].ends_with(|c: char| c.is_alphanumeric() || c == '_' || c == '.') {
                        said.extend(literal(&text[at + call.len()..]).map(|l| l.0));
                    }
                }
            }
            for (at, _) in text.match_indices("plural(") {
                let Some((one, rest)) = text[at..].split_once('[').and_then(|(_, r)| literal(r)) else { continue };
                said.push(one);
                said.extend(literal(rest.trim_start_matches(',')).map(|l| l.0));
            }
        }
        assert!(said.len() > 150, "{}", said.len());
        said.extend(TERMS.iter().chain(MESSAGES).map(|m| m.0.to_string()));
        said.extend(crate::commands::BUILTIN.iter().map(|c| c.1.to_string()));
        said.extend(crate::app::KEYS.iter().map(|k| k.1.to_string()));
        let missing: Vec<_> = said.iter().filter(|s| !ITALIAN.contains_key(s.as_str())).collect();
        assert!(missing.is_empty(), "{missing:#?}");
        // Nothing stale, nothing twice, and every gap in a phrase is still there.
        for (en, it) in italian::PHRASES {
            assert!(said.iter().any(|s| s == en), "no longer said: {en}");
            assert_eq!(italian::PHRASES.iter().filter(|p| p.0 == *en).count(), 1, "twice: {en}");
            for gap in ["{}", "{n}", "{s}", "{lines}", "\n"] {
                assert_eq!(en.matches(gap).count(), it.matches(gap).count(), "{en}");
            }
        }
    }
}
