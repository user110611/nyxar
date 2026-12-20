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
