//! Interface strings in English and Russian.

use std::sync::atomic::{AtomicBool, Ordering};

static RUSSIAN: AtomicBool = AtomicBool::new(false);

pub fn set_language(lang: &str) {
    RUSSIAN.store(lang.starts_with("ru"), Ordering::Relaxed);
}

pub fn is_russian() -> bool {
    RUSSIAN.load(Ordering::Relaxed)
}

/// Picks the string for the current language.
pub fn tr<'a>(en: &'a str, ru: &'a str) -> &'a str {
    if is_russian() { ru } else { en }
}

/// Picks the noun form for a count: `[line, lines]` or `[строка, строки, строк]`.
pub fn plural(n: usize, en: [&'static str; 2], ru: [&'static str; 3]) -> &'static str {
    if !is_russian() {
        return if n == 1 { en[0] } else { en[1] };
    }
    match (n % 10, n % 100) {
        (_, 11..=14) => ru[2],
        (1, _) => ru[0],
        (2..=4, _) => ru[1],
        _ => ru[2],
    }
}

/// Looks up the translation of a known English string.
pub fn t(en: &'static str) -> &'static str {
    if !is_russian() {
        return en;
    }
    match en {
        "Ask nyxar anything · / commands · @ files · ! shell" => "Спроси nyxar · / команды · @ файлы · ! shell",
        "Thinking" => "Думаю",
        "Working" => "Работаю",
        "esc to interrupt" => "esc — прервать",
        "Permission" => "Разрешение",
        "Allow once" => "Разрешить один раз",
        "Allow for this session" => "Разрешить на сессию",
        "Deny and tell nyxar what to do instead" => "Отклонить и объяснить, что делать",
        "↑↓ select · enter confirm · esc deny" => "↑↓ выбор · enter подтвердить · esc отклонить",
        "Connect a provider" => "Подключить провайдера",
        "Select model" => "Выбор модели",
        "Resume a session" => "Продолжить сессию",
        "Rewind to" => "Откатить к",
        "connected" => "подключён",
        "from env" => "из env",
        "not connected" => "не подключён",
        "no key needed" => "ключ не нужен",
        "search" => "поиск",
        "Effort" => "Размышление",
        "Interrupted" => "Прервано",
        "queued" => "в очереди",
        "Press ctrl+c again to exit" => "Нажми ctrl+c ещё раз для выхода",
        "Stored in the system keychain, never in plain text" => "Хранится в системном хранилище, не в открытом виде",
        "Loading models…" => "Загружаю модели…",
        "No sessions yet" => "Сессий пока нет",
        "Type a message, press enter" => "Напиши сообщение и нажми enter",
        _ => en,
    }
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
    ("Default model: {}", "Модель по умолчанию: {}"),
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
    ("The reply reached the output limit and was cut off.", "Ответ упёрся в лимит длины и оборвался."),
    ("The model declined; a fallback model is answering.", "Модель отказалась, отвечает запасная."),
    ("The model declined this request ({}).", "Модель отказалась отвечать ({})."),
    ("Budget of {} reached; stopping.", "Бюджет {} исчерпан, останавливаюсь."),
    ("Stopped: {}", "Остановлено: {}"),
    ("{}. Retrying on {}.", "{}. Повторяю на {}."),
    ("Running checks…", "Проверяю…"),
    ("Comparing {} and {}…", "Сравниваю {} и {}…"),
    ("Exported to {}", "Сохранено в {}"),
    ("Key for {} removed from the keychain.", "Ключ {} удалён из хранилища."),
    ("Key for {} removed", "Ключ {} удалён"),
    ("Could not save the session: {}", "Не удалось сохранить сессию: {}"),
    ("Compact failed: {}", "Не удалось сжать разговор: {}"),
    ("No API key for {}. Run /login to add one.", "Нет ключа для {}. Добавь его через /login."),
    ("MCP: {} servers, {} tools", "MCP: серверов {}, инструментов {}"),
    ("This session: {} input, {} output tokens · {}", "Эта сессия: {} токенов на входе, {} на выходе · {}"),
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
    ("↑↓ select · ←→ effort · enter apply · ctrl+d set as default · esc close", "↑↓ выбор · ←→ размышление · enter применить · ctrl+d по умолчанию · esc закрыть"),
];

/// Translates a finished message. An unknown one stays as it is.
pub fn msg(en: &str) -> String {
    if !is_russian() {
        return en.to_string();
    }
    MESSAGES.iter().find_map(|(from, to)| fill(en, from, to)).unwrap_or_else(|| en.to_string())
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
}
