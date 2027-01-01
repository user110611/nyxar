//! What the /settings menu offers, and how each setting maps to the config.

use anyhow::{Result, bail};
use nyxar_config::Config;
use nyxar_core::{PermissionMode, cache_price_per_mtok, for_model, own_price, price_per_mtok};

use crate::i18n::{self, tr};

pub const EFFORTS: [&str; 6] = ["low", "medium", "high", "xhigh", "max", nyxar_core::ULTRACODE];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Id {
    Language,
    Theme,
    Palette,
    Mouse,
    Bell,
    PasteLines,
    Updates,
    Pet,
    Voice,
    VoiceLanguage,
    VoiceKey,
    Shortcuts,
    Model,
    Effort,
    SmallModel,
    Answer,
    Window,
    PriceIn,
    PriceCached,
    PriceOut,
    Temperature,
    Fallback,
    Team,
    Keys,
    Mode,
    Allow,
    Budget,
    File,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    /// One of a few values, switched with the arrows.
    Choice(&'static [&'static str]),
    /// Typed in.
    Text,
    /// Opens another menu.
    Open,
}

/// The menu: sections in order, with their settings.
pub const SECTIONS: [&[Id]; 5] = [
    &[Id::Language, Id::Theme, Id::Palette, Id::Mouse, Id::PasteLines, Id::Bell, Id::Pet, Id::Updates, Id::Shortcuts],
    &[Id::Voice, Id::VoiceLanguage, Id::VoiceKey],
    &[Id::Model, Id::Answer, Id::Window, Id::PriceIn, Id::PriceCached, Id::PriceOut, Id::Effort, Id::Temperature, Id::Fallback, Id::Team, Id::SmallModel, Id::Keys],
    &[Id::Mode, Id::Allow, Id::Budget],
    &[Id::File],
];

pub fn section_title(i: usize) -> &'static str {
    [tr("Interface", "Интерфейс"), tr("Voice", "Голос"), tr("Model", "Модель"), tr("Permissions and limits", "Права и лимиты"), tr("Everything else", "Всё остальное")][i]
}

pub fn all() -> Vec<Id> {
    SECTIONS.concat()
}

const ON_OFF: &[&str] = &["on", "off"];

fn on_off(v: bool) -> String {
    if v { "on" } else { "off" }.into()
}

/// Reads a number of tokens: 8192, 16 000, 32k. Empty means none.
fn tokens(value: &str) -> Result<Option<u64>> {
    let v: String = value.to_lowercase().chars().filter(|c| !matches!(c, ' ' | '_' | '\u{a0}')).collect();
    if v.is_empty() {
        return Ok(None);
    }
    let (digits, unit) = match (v.strip_suffix(['k', 'к']), v.strip_suffix(['m', 'м'])) {
        (Some(d), _) => (d, 1000),
        (_, Some(d)) => (d, 1_000_000),
        _ => (v.as_str(), 1),
    };
    match digits.parse::<u64>().ok().and_then(|n| n.checked_mul(unit)) {
        Some(n) if (16..=10_000_000).contains(&n) => Ok(Some(n)),
        _ => bail!(tr("Enter a number of tokens such as 8192 or 32k, at least 16", "Введите число токенов, например 8192 или 32k, не меньше 16")),
    }
}

fn set_for_model(map: &mut std::collections::BTreeMap<String, u64>, model: &str, value: &str) -> Result<()> {
    match tokens(value)? {
        Some(n) => map.insert(model.into(), n),
        None => map.remove(model),
    };
    Ok(())
}

/// With less not even the instructions fit.
const SMALLEST_WINDOW: u64 = 2_000;

/// Sets how many tokens a model holds. Empty or `auto`: back to what the
/// provider says.
pub fn set_window(c: &mut Config, model: &str, value: &str) -> Result<()> {
    let value = if is_auto(value) { "" } else { value };
    if tokens(value)?.is_some_and(|n| n < SMALLEST_WINDOW) {
        bail!("{} {SMALLEST_WINDOW}", tr("The context cannot be smaller than", "Контекст не может быть меньше"));
    }
    // A setting for the start of the name stays in force, so say which one.
    if value.is_empty() && !c.context_windows.contains_key(model) {
        let bare = model.rsplit('/').next().unwrap_or(model);
        let whole = c.context_windows.keys().filter(|k| model.starts_with(k.as_str()) || bare.starts_with(k.as_str())).max_by_key(|k| k.len());
        if let Some(k) = whole {
            bail!("{} /context {k} auto", tr("This size is set for all names that start like that. Take it back with", "Этот размер задан для всех имён с таким началом. Убрать его:"));
        }
    }
    set_for_model(&mut c.context_windows, model, value)
}

pub fn is_auto(value: &str) -> bool {
    ["auto", "авто"].contains(&value.trim().to_lowercase().as_str())
}

/// Whether this is a number of tokens, or asks for the automatic one.
pub fn is_window(value: &str) -> bool {
    is_auto(value) || matches!(tokens(value), Ok(Some(_)))
}

/// Reads dollars per million tokens. Empty means none.
fn dollars(value: &str) -> Result<Option<f64>> {
    let amount = value.trim_start_matches('$').trim().replace(',', ".");
    match amount.parse::<f64>() {
        _ if amount.is_empty() => Ok(None),
        Ok(p) if p >= 0.0 && p.is_finite() => Ok(Some(p)),
        _ => bail!(tr("Enter dollars per million tokens, such as 3 or 0.15", "Введите доллары за миллион токенов, например 3 или 0.15")),
    }
}

/// Sets one of the two prices of the active model. Empty: back to the known price.
fn set_price(c: &mut Config, side: usize, value: &str) -> Result<()> {
    let Some(price) = dollars(value)? else {
        c.prices.remove(&c.model);
        return Ok(());
    };
    let known = || price_per_mtok(&c.model).map_or([0.0; 2], |(i, o)| [i, o]);
    let mut both = own_price(&c.prices, &c.model).unwrap_or_else(known);
    both[side] = price;
    c.prices.insert(c.model.clone(), both);
    Ok(())
}

/// Takes `provider/model` apart. The model may hold slashes of its own.
pub fn split_model<'a>(c: &Config, value: &'a str) -> Result<(&'a str, &'a str)> {
    match value.split_once('/') {
        Some((p, m)) if c.providers.contains_key(p) && !m.is_empty() => Ok((p, m)),
        _ => {
            let known = c.providers.keys().map(String::as_str).collect::<Vec<_>>().join(", ");
            bail!("{}: {known}", tr("Enter provider/model. Providers", "Введите провайдер/модель. Провайдеры"))
        }
    }
}

impl Id {
    /// Whether the value belongs to the active model.
    pub fn is_per_model(self) -> bool {
        matches!(self, Self::Answer | Self::Window | Self::PriceIn | Self::PriceCached | Self::PriceOut)
    }

    pub fn kind(self) -> Kind {
        match self {
            Self::Language => Kind::Choice(i18n::LANGUAGES),
            Self::Theme => Kind::Choice(&["mono_dark", "mono_light"]),
            Self::Palette => Kind::Choice(&["traffic", "neon", "acid", "amber", "classic", "soft"]),
            Self::Mouse | Self::Bell | Self::Updates | Self::Pet | Self::Voice => Kind::Choice(ON_OFF),
            Self::PasteLines => Kind::Choice(&["1", "3", "5", "10", "20", "0"]),
            Self::Effort => Kind::Choice(&EFFORTS),
            Self::Mode => Kind::Choice(&["ask", "accept_edits", "bypass", "plan"]),
            Self::SmallModel | Self::Allow | Self::Budget | Self::Answer | Self::Window | Self::PriceIn | Self::PriceCached | Self::PriceOut | Self::Temperature | Self::Fallback => Kind::Text,
            Self::Model | Self::Team | Self::Keys | Self::File | Self::VoiceLanguage | Self::VoiceKey | Self::Shortcuts => Kind::Open,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Language => tr("Language", "Язык"),
            Self::Theme => tr("Theme", "Тема"),
            Self::Palette => tr("Status colors", "Цвета меток"),
            Self::Mouse => tr("Mouse", "Мышь"),
            Self::Bell => tr("Sound", "Звук"),
            Self::PasteLines => tr("Fold pastes", "Сворачивать вставки"),
            Self::Pet => tr("Yux the bat", "Летучая мышь Юкс"),
            Self::Voice => tr("Voice input", "Голосовой ввод"),
            Self::VoiceLanguage => tr("Language to speak", "Язык голосового ввода"),
            Self::VoiceKey => tr("Key to hold", "Клавиша записи"),
            Self::Shortcuts => tr("Shortcuts", "Горячие клавиши"),
            Self::Updates => tr("Look for updates", "Искать обновления"),
            Self::Model => tr("Model", "Модель"),
            Self::Effort => tr("Effort", "Размышление"),
            Self::SmallModel => tr("Model for titles", "Модель для названий"),
            Self::Answer => tr("Longest answer", "Длина ответа"),
            Self::Window => tr("Context window", "Размер контекста"),
            Self::PriceIn => tr("Input price", "Цена входа"),
            Self::PriceCached => tr("Cached input price", "Цена входа из кэша"),
            Self::PriceOut => tr("Output price", "Цена выхода"),
            Self::Temperature => tr("Temperature", "Температура"),
            Self::Fallback => tr("Spare model", "Запасная модель"),
            Self::Team => tr("Team", "Команда"),
            Self::File => tr("Config file", "Файл настроек"),
            Self::Keys => tr("Providers and keys", "Провайдеры и ключи"),
            Self::Mode => tr("Permission mode", "Режим прав"),
            Self::Allow => tr("Allowed commands", "Разрешённые команды"),
            Self::Budget => tr("Budget per session", "Бюджет на сессию"),
        }
    }

    pub fn help(self) -> &'static str {
        match self {
            Self::Language => tr("Language of the interface.", "Язык интерфейса."),
            Self::Theme => tr("Colors for a dark or a light terminal.", "Цвета для тёмного или светлого терминала."),
            Self::Palette => tr("Green, yellow and red for done, limits and errors.", "Зелёный, жёлтый и красный для готового, лимитов и ошибок."),
            Self::Mouse => tr(
                "The wheel scrolls the chat, dragging selects text and copies it. Off: the terminal handles the mouse.",
                "Колесо листает чат, выделенный текст сразу копируется. Выкл: мышью управляет терминал.",
            ),
            Self::Bell => tr(
                "Ring when a long turn ends or nyxar needs an answer.",
                "Сигнал, когда долгий ответ готов или нужно разрешение.",
            ),
            Self::PasteLines => tr(
                "Longer pastes show as one short label. The model still gets the full text.",
                "Более длинные вставки видны как короткая метка. Модель получает текст целиком.",
            ),
            Self::Pet => tr(
                "Yux sits next to the prompt and shows what nyxar is doing. Needs a window 76 columns wide.",
                "Юкс сидит рядом с полем ввода и показывает, чем занят nyxar. Нужно окно шириной от 76 символов.",
            ),
            Self::Voice => tr(
                "Hold the key, or press the button at the prompt, and speak. The text is made on this computer.",
                "Зажмите клавишу или нажмите кнопку у поля ввода и говорите. Речь распознаётся на вашем компьютере.",
            ),
            Self::VoiceLanguage => tr(
                "What you speak, whatever the interface is in. A new language downloads once, 30 to 40 MB.",
                "На каком языке вы говорите, независимо от языка интерфейса. Новый язык скачается один раз, 30–40 МБ.",
            ),
            Self::VoiceKey => tr(
                "Held, it records until you let go. Tapped, until you press it again.",
                "Зажата: запись идёт, пока не отпустите. Нажата коротко: до следующего нажатия.",
            ),
            Self::Shortcuts => tr("Move any shortcut to another key.", "Любую горячую клавишу можно сменить."),
            Self::Updates => tr(
                "Asks GitHub about a new version now and then. Nothing is installed until you enter /update.",
                "Иногда спрашивает GitHub о новой версии. Ничего не ставится, пока вы не введёте /update.",
            ),
            Self::Model => tr("Pick a model. nyxar also starts with it next time.", "Выбор модели. С ней nyxar запустится и в следующий раз."),
            Self::Effort => tr(
                "How long the model thinks before it answers. ultracode: as long as it takes, and sub-agents share the work.",
                "Сколько модель думает перед ответом. ultracode: сколько нужно, а работу делят субагенты.",
            ),
            Self::SmallModel => tr(
                "A cheap model that names sessions. Empty: the main model.",
                "Дешёвая модель, которая называет сессии. Пусто: основная модель.",
            ),
            Self::Answer => tr(
                "max_tokens for the active model, such as 8192 or 32k. Empty: as much as the provider allows.",
                "max_tokens для текущей модели, например 8192 или 32k. Пусто: сколько разрешает провайдер.",
            ),
            Self::Window => tr(
                "How many tokens the active model holds, such as 32k or 1M. At 85% nyxar compacts the conversation. Empty: automatic.",
                "Сколько токенов помещается в текущую модель, например 32k или 1M. На 85% nyxar сжимает разговор. Пусто: автоматически.",
            ),
            Self::PriceIn => tr(
                "Dollars per million input tokens of the active model, such as 3 or 0.15. Empty: the known prices.",
                "Доллары за миллион входных токенов текущей модели, например 3 или 0.15. Пусто: известные цены.",
            ),
            Self::PriceCached => tr(
                "Dollars per million input tokens that the provider still had in its cache: most of a long chat. Empty: a tenth of the input price for most models.",
                "Доллары за миллион входных токенов, которые провайдер взял из кэша: в длинном чате их большинство. Пусто: для большинства моделей десятая часть цены входа.",
            ),
            Self::PriceOut => tr(
                "Dollars per million output tokens of the active model, such as 15 or 0.60. Empty: the known prices.",
                "Доллары за миллион выходных токенов текущей модели, например 15 или 0.60. Пусто: известные цены.",
            ),
            Self::Temperature => tr(
                "0 is strict, 1 is lively, up to 2. Claude and some OpenAI models do not take it. Empty: the model's own.",
                "0 строже, 1 живее, до 2. Claude и часть моделей OpenAI её не принимают. Пусто: как у модели.",
            ),
            Self::Fallback => tr(
                "Takes over when the main one fails. Provider and model: openrouter/anthropic/claude-sonnet-5-5",
                "Отвечает, если основная не смогла. Провайдер и модель: openrouter/anthropic/claude-sonnet-5-5",
            ),
            Self::Team => tr(
                "Models that work along when a prompt starts with /team. The active model leads and shares out the work.",
                "Модели, которые помогают, если запрос начинается с /team. Главная модель делит между ними работу.",
            ),
            Self::File => tr(
                "Opens it in an editor: providers, hooks, MCP servers, profiles. Applies once saved; MCP after a restart.",
                "Откроется в редакторе: провайдеры, хуки, MCP-серверы, профили. Применится при сохранении, MCP после перезапуска.",
            ),
            Self::Keys => tr("Connect a provider, change or test a key.", "Подключить провайдера, сменить или проверить ключ."),
            Self::Mode => tr(
                "ask: confirm everything · auto-edit: edits run freely · auto-accept: everything runs · plan: read only.",
                "ask: спрашивать всё · auto-edit: правки без вопросов · auto-accept: всё без вопросов · plan: только чтение.",
            ),
            Self::Allow => tr(
                "Shell commands that never ask, separated by commas: cargo test, git status",
                "Команды, которые не требуют разрешения, через запятую: cargo test, git status",
            ),
            Self::Budget => tr("Stop after this many dollars. Empty: no limit.", "Остановиться после этой суммы в долларах. Пусто: без лимита."),
        }
    }

    /// The value as the config stores it.
    pub fn get(self, c: &Config) -> String {
        match self {
            Self::Language => i18n::known(&c.language).unwrap_or("en").into(),
            Self::Theme => if c.theme.ends_with("light") { "mono_light" } else { "mono_dark" }.into(),
            Self::Palette => crate::theme::PALETTES.iter().find(|p| p.0 == c.palette).map_or("traffic", |p| p.0).into(),
            Self::Mouse => on_off(c.mouse),
            Self::Bell => on_off(c.notify),
            Self::PasteLines => c.paste_lines.to_string(),
            Self::Updates => on_off(c.check_updates),
            Self::Pet => on_off(c.pet),
            Self::Voice => on_off(c.voice),
            Self::VoiceLanguage => c.voice_language.clone(),
            Self::VoiceKey => c.keys.get("voice").cloned().unwrap_or_else(|| crate::keys::SHORTCUTS[crate::keys::VOICE].1.into()),
            // All but the one above, which has a row of its own.
            Self::Shortcuts => c.keys.iter().filter(|(n, _)| *n != "voice").map(|(_, k)| k.as_str()).collect::<Vec<_>>().join(", "),
            Self::Model => c.model.clone(),
            Self::Effort => c.effort.clone(),
            Self::SmallModel => c.small_model.clone().unwrap_or_default(),
            Self::Keys => c.provider.clone(),
            Self::Mode => PermissionMode::parse(&c.permission_mode).as_str().into(),
            Self::Allow => c.allow_commands.join(", "),
            Self::Budget => c.budget_usd.map(|b| b.to_string()).unwrap_or_default(),
            Self::Answer => for_model(&c.max_tokens, &c.model).map(|n| n.to_string()).unwrap_or_default(),
            Self::Window => for_model(&c.context_windows, &c.model).map(|n| n.to_string()).unwrap_or_default(),
            Self::PriceIn => own_price(&c.prices, &c.model).map(|p| p[0].to_string()).unwrap_or_default(),
            Self::PriceCached => own_price(&c.cache_prices, &c.model).map(|p| p.to_string()).unwrap_or_default(),
            Self::PriceOut => own_price(&c.prices, &c.model).map(|p| p[1].to_string()).unwrap_or_default(),
            Self::Temperature => c.temperature.map(|t| t.to_string()).unwrap_or_default(),
            Self::Fallback => match (&c.fallback_provider, &c.fallback_model) {
                (Some(p), Some(m)) => format!("{p}/{m}"),
                _ => String::new(),
            },
            Self::Team => c.team.join(", "),
            Self::File => String::new(),
        }
    }

    pub fn set(self, c: &mut Config, value: &str) -> Result<()> {
        let value = value.trim();
        match self {
            Self::Language => c.language = value.into(),
            Self::Theme => c.theme = value.into(),
            Self::Palette => c.palette = value.into(),
            Self::Mouse => c.mouse = value == "on",
            Self::Bell => c.notify = value == "on",
            Self::PasteLines => c.paste_lines = value.parse()?,
            Self::Updates => c.check_updates = value == "on",
            Self::Pet => c.pet = value == "on",
            Self::Voice => c.voice = value == "on",
            Self::VoiceLanguage => c.voice_language = value.into(),
            Self::Effort => c.effort = value.into(),
            Self::SmallModel => c.small_model = (!value.is_empty()).then(|| value.into()),
            Self::Mode => c.permission_mode = value.into(),
            Self::Allow => {
                c.allow_commands = value.split(',').map(str::trim).filter(|s| !s.is_empty()).map(String::from).collect();
            }
            Self::Budget => {
                let amount = value.trim_start_matches('$').replace(',', ".");
                c.budget_usd = match amount.parse::<f64>() {
                    _ if amount.is_empty() => None,
                    Ok(b) if b > 0.0 && b.is_finite() => Some(b),
                    _ => bail!(tr("Enter an amount such as 5 or 2.50", "Введите сумму, например 5 или 2.50")),
                };
            }
            Self::Answer => set_for_model(&mut c.max_tokens, &c.model, value)?,
            Self::Window => {
                let model = c.model.clone();
                set_window(c, &model, value)?;
            }
            Self::PriceIn => set_price(c, 0, value)?,
            Self::PriceCached => {
                match dollars(value)? {
                    Some(p) => c.cache_prices.insert(c.model.clone(), p),
                    None => c.cache_prices.remove(&c.model),
                };
            }
            Self::PriceOut => set_price(c, 1, value)?,
            Self::Temperature => {
                c.temperature = match value.replace(',', ".").parse::<f64>() {
                    _ if value.is_empty() => None,
                    Ok(t) if (0.0..=2.0).contains(&t) => Some(t),
                    _ => bail!(tr("Enter a number from 0 to 2", "Введите число от 0 до 2")),
                };
            }
            Self::Fallback => {
                (c.fallback_provider, c.fallback_model) = match value {
                    "" => (None, None),
                    v => split_model(c, v).map(|(p, m)| (Some(p.into()), Some(m.into())))?,
                };
            }
            Self::Team => {
                let mut team: Vec<String> = Vec::new();
                for v in value.split(',').map(str::trim).filter(|v| !v.is_empty()) {
                    split_model(c, v)?;
                    if !team.iter().any(|t| t == v) {
                        team.push(v.into());
                    }
                }
                c.team = team;
            }
            // Chosen in their own menus.
            Self::Model | Self::Keys | Self::File | Self::VoiceKey | Self::Shortcuts => {}
        }
        Ok(())
    }

    /// The value as the menu shows it.
    pub fn show(self, c: &Config) -> String {
        let v = self.get(c);
        match (self, v.as_str()) {
            (Self::Language, "ru") => "Русский".into(),
            (Self::Language, "it") => "Italiano".into(),
            (Self::Language, _) => "English".into(),
            (Self::Theme, "mono_light") => tr("light", "светлая").into(),
            (Self::Theme, _) => tr("dark", "тёмная").into(),
            (Self::Palette, "traffic") => tr("traffic light", "светофор").into(),
            (Self::Palette, "neon") => tr("neon", "неон").into(),
            (Self::Palette, "acid") => tr("acid", "кислота").into(),
            (Self::Palette, "amber") => tr("amber", "янтарь").into(),
            (Self::Palette, "classic") => tr("classic terminal", "классика терминала").into(),
            (Self::Palette, "soft") => tr("soft", "мягкие").into(),
            (Self::Mouse | Self::Bell | Self::Updates | Self::Pet | Self::Voice, "on") => tr("on", "вкл").into(),
            (Self::Mouse | Self::Bell | Self::Updates | Self::Pet | Self::Voice, _) => tr("off", "выкл").into(),
            (Self::VoiceLanguage, "") => format!("{} · {}", tr("as the interface", "как интерфейс"), crate::voice::language(c).name),
            (Self::VoiceLanguage, _) => crate::voice::language(c).name.into(),
            (Self::Shortcuts, "") => tr("the usual ones", "обычные").into(),
            (Self::PasteLines, "0") => tr("never", "никогда").into(),
            (Self::PasteLines, "1") => tr("over 1 line", "длиннее 1 строки").into(),
            (Self::PasteLines, n) => format!("{} {n} {}", tr("over", "длиннее"), tr("lines", "строк")),
            (Self::Mode, m) => PermissionMode::parse(m).label().into(),
            (Self::Budget, "") => tr("no limit", "без лимита").into(),
            (Self::Budget, b) => format!("${b}"),
            (Self::Answer, "") => format!("{} · {}", tr("auto", "авто"), nyxar_core::answer_tokens(&c.model, nyxar_core::MAX_ANSWER)),
            (Self::Window, "") => format!("{} · {}", tr("auto", "авто"), nyxar_core::context_window(&c.provider, &c.model)),
            (Self::Window, n) => match nyxar_core::window_and_source(&c.provider, &c.model) {
                (real, nyxar_core::WindowFrom::Server) => format!("{n} · {} {real}", tr("the server gives", "сервер даёт")),
                _ => n.into(),
            },
            (Self::PriceIn | Self::PriceOut, "") => match price_per_mtok(&c.model) {
                Some((i, o)) => format!("{} · ${}", tr("auto", "авто"), if self == Self::PriceIn { i } else { o }),
                None => tr("not set", "не задана").into(),
            },
            (Self::PriceCached, "") => match cache_price_per_mtok(&c.model) {
                // Without the tail that a product of two fractions can have.
                Some(p) => format!("{} · ${}", tr("auto", "авто"), (p * 1e6).round() / 1e6),
                None => tr("not set", "не задана").into(),
            },
            (Self::PriceIn | Self::PriceCached | Self::PriceOut, p) => format!("${p}"),
            (Self::Temperature, "") => tr("the model's own", "как у модели").into(),
            (Self::Team, "") => tr("nobody yet", "пока никого").into(),
            (Self::Team, _) => c.team.iter().map(|m| m.rsplit('/').next().unwrap_or(m)).collect::<Vec<_>>().join(", "),
            (Self::Fallback, "") => tr("none", "нет").into(),
            (Self::File, _) => "config.toml".into(),
            (Self::SmallModel, "") => tr("main model", "основная").into(),
            (Self::Allow, "") => tr("none", "нет").into(),
            _ => v,
        }
    }

    /// The choice `by` steps away from the current one, going around.
    pub fn step(self, c: &Config, by: isize) -> Option<&'static str> {
        let Kind::Choice(all) = self.kind() else { return None };
        let now = self.get(c);
        let i = all.iter().position(|v| *v == now).unwrap_or(0) as isize;
        Some(all[(i + by).rem_euclid(all.len() as isize) as usize])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_choice_can_be_stored_and_read_back() {
        for id in all() {
            let Kind::Choice(values) = id.kind() else { continue };
            for v in values {
                let mut c = Config::default();
                id.set(&mut c, v).unwrap();
                assert_eq!(id.get(&c), *v, "{id:?}");
            }
        }
    }

    #[test]
    fn choices_go_around() {
        let c = Config::default();
        assert_eq!(Id::Language.step(&c, 1), Some("ru"));
        assert_eq!(Id::Language.step(&c, -1), Some("it"));
        assert_eq!(Id::Budget.step(&c, 1), None);
    }

    #[test]
    fn typed_values_are_checked() {
        let mut c = Config::default();
        Id::Budget.set(&mut c, "$2,50").unwrap();
        assert_eq!(c.budget_usd, Some(2.5));
        assert!(Id::Budget.set(&mut c, "a lot").is_err());
        assert!(Id::Budget.set(&mut c, "-1").is_err());
        Id::Budget.set(&mut c, "").unwrap();
        assert_eq!(c.budget_usd, None);
        Id::Allow.set(&mut c, " cargo test, ,git status ").unwrap();
        assert_eq!(c.allow_commands, ["cargo test", "git status"]);
        Id::Temperature.set(&mut c, "0,7").unwrap();
        assert_eq!(c.temperature, Some(0.7));
        assert!(Id::Temperature.set(&mut c, "3").is_err());
    }

    #[test]
    fn token_limits_belong_to_the_model() {
        let mut c = Config { model: "acme/big-7b.gguf".into(), ..Default::default() };
        c.max_tokens.insert("big".into(), 4096);
        assert_eq!(Id::Answer.get(&c), "4096");
        for (typed, n) in [("8192", 8192), ("16 000", 16_000), ("32k", 32_000), ("2К", 2_000)] {
            Id::Answer.set(&mut c, typed).unwrap();
            assert_eq!(Id::Answer.get(&c), n.to_string());
        }
        for typed in ["много", "5", "-1", "k", "99999999999999999999k"] {
            assert!(Id::Answer.set(&mut c, typed).is_err(), "{typed}");
        }
        // Dots and slashes in the name survive the file.
        let path = std::env::temp_dir().join(format!("nyxar-limits-{}.toml", std::process::id()));
        c.save_to(&path).unwrap();
        let back = Config::load_from(&path).unwrap();
        std::fs::remove_file(&path).ok();
        assert_eq!(Id::Answer.get(&back), "2000");
        c.model = "other".into();
        assert_eq!(Id::Answer.get(&c), "");
        c.model = "acme/big-7b.gguf".into();
        Id::Answer.set(&mut c, "").unwrap();
        assert_eq!(Id::Answer.get(&c), "4096");
    }

    #[test]
    fn a_window_belongs_to_the_model() {
        let mut c = Config { model: "acme/big".into(), ..Default::default() };
        for (typed, n) in [("1M", 1_000_000), ("200к", 200_000), ("2м", 2_000_000), ("32 768", 32_768)] {
            set_window(&mut c, "other", typed).unwrap();
            assert_eq!(c.context_windows["other"], n);
        }
        assert_eq!(Id::Window.get(&c), "");
        assert!(set_window(&mut c, "other", "500").is_err() && Id::Window.set(&mut c, "lots").is_err());
        assert!(is_window("64k") && is_window("Auto") && !is_window("") && !is_window("qwen3"));
        // A size that comes from a shorter name is not taken back unnoticed.
        let e = set_window(&mut c, "acme/other:7b", "auto").unwrap_err().to_string();
        assert!(e.contains("/context other auto") && c.context_windows.len() == 1, "{e}");
        set_window(&mut c, "other", "авто").unwrap();
        set_window(&mut c, "other", "").unwrap();
        assert!(c.context_windows.is_empty());
    }

    #[test]
    fn prices_belong_to_the_model() {
        let mut c = Config { model: "acme/new-1.5".into(), ..Default::default() };
        Id::PriceIn.set(&mut c, "$0,15").unwrap();
        Id::PriceOut.set(&mut c, "3").unwrap();
        assert!(Id::PriceOut.set(&mut c, "-1").is_err() && Id::PriceIn.set(&mut c, "дорого").is_err());
        let path = std::env::temp_dir().join(format!("nyxar-prices-{}.toml", std::process::id()));
        c.save_to(&path).unwrap();
        let mut back = Config::load_from(&path).unwrap();
        std::fs::remove_file(&path).ok();
        assert_eq!((Id::PriceIn.show(&back), Id::PriceOut.show(&back)), ("$0.15".into(), "$3".into()));
        Id::PriceIn.set(&mut back, "").unwrap();
        assert!(back.prices.is_empty());
        Id::PriceCached.set(&mut back, "0,0045").unwrap();
        assert_eq!((Id::PriceCached.show(&back), back.cache_prices.len()), ("$0.0045".into(), 1));
        assert!(Id::PriceCached.set(&mut back, "-1").is_err());
        Id::PriceCached.set(&mut back, "").unwrap();
        assert!(back.cache_prices.is_empty());
        // One price of a known model leaves the other as it is.
        c.model = "claude-opus-5-5".into();
        Id::PriceIn.set(&mut c, "1").unwrap();
        assert_eq!(Id::PriceOut.get(&c), "20");
    }

    #[test]
    fn spare_model_needs_a_known_provider() {
        let mut c = Config { providers: nyxar_config::builtin_providers(), ..Default::default() };
        Id::Fallback.set(&mut c, "openrouter/google/gemini-2.5-pro").unwrap();
        assert_eq!((c.fallback_provider.as_deref(), c.fallback_model.as_deref()), (Some("openrouter"), Some("google/gemini-2.5-pro")));
        assert_eq!(Id::Fallback.get(&c), "openrouter/google/gemini-2.5-pro");
        for bad in ["nobody/x", "openrouter", "openrouter/"] {
            assert!(Id::Fallback.set(&mut c, bad).is_err(), "{bad}");
        }
        Id::Fallback.set(&mut c, "").unwrap();
        assert_eq!(c.fallback_provider, None);
    }

    #[test]
    fn a_team_is_a_list_of_models() {
        let mut c = Config { providers: nyxar_config::builtin_providers(), ..Default::default() };
        Id::Team.set(&mut c, "openrouter/google/gemini-2.5-pro, openai/gpt-5.1,openai/gpt-5.1,").unwrap();
        assert_eq!(c.team, ["openrouter/google/gemini-2.5-pro", "openai/gpt-5.1"]);
        assert_eq!(Id::Team.show(&c), "gemini-2.5-pro, gpt-5.1");
        assert!(Id::Team.set(&mut c, "openai/gpt-5.1, nobody/x").is_err());
        assert_eq!(c.team.len(), 2);
        let path = std::env::temp_dir().join(format!("nyxar-team-{}.toml", std::process::id()));
        c.save_to(&path).unwrap();
        let back = Config::load_from(&path).unwrap();
        std::fs::remove_file(&path).ok();
        assert_eq!(back.team, c.team);
        Id::Team.set(&mut c, "").unwrap();
        assert!(c.team.is_empty());
    }
}
