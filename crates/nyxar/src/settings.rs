//! What the /settings menu offers, and how each setting maps to the config.

use anyhow::{Result, bail};
use nyxar_config::Config;
use nyxar_core::PermissionMode;

use crate::i18n::tr;

pub const EFFORTS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];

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
    Model,
    Effort,
    SmallModel,
    Keys,
    Mode,
    Allow,
    Budget,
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
pub const SECTIONS: [&[Id]; 3] = [
    &[Id::Language, Id::Theme, Id::Palette, Id::Mouse, Id::PasteLines, Id::Bell, Id::Pet, Id::Updates],
    &[Id::Model, Id::Effort, Id::SmallModel, Id::Keys],
    &[Id::Mode, Id::Allow, Id::Budget],
];

pub fn section_title(i: usize) -> &'static str {
    [tr("Interface", "Интерфейс"), tr("Model", "Модель"), tr("Permissions and limits", "Права и лимиты")][i]
}

pub fn all() -> Vec<Id> {
    SECTIONS.concat()
}

const ON_OFF: &[&str] = &["on", "off"];

fn on_off(v: bool) -> String {
    if v { "on" } else { "off" }.into()
}

impl Id {
    pub fn kind(self) -> Kind {
        match self {
            Self::Language => Kind::Choice(&["en", "ru"]),
            Self::Theme => Kind::Choice(&["mono_dark", "mono_light"]),
            Self::Palette => Kind::Choice(&["traffic", "neon", "acid", "amber", "classic", "soft"]),
            Self::Mouse | Self::Bell | Self::Updates | Self::Pet => Kind::Choice(ON_OFF),
            Self::PasteLines => Kind::Choice(&["1", "3", "5", "10", "20", "0"]),
            Self::Effort => Kind::Choice(&EFFORTS),
            Self::Mode => Kind::Choice(&["ask", "accept_edits", "bypass", "plan"]),
            Self::SmallModel | Self::Allow | Self::Budget => Kind::Text,
            Self::Model | Self::Keys => Kind::Open,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Language => tr("Language", "Язык"),
            Self::Theme => tr("Theme", "Тема"),
            Self::Palette => tr("Status colors", "Цвета меток"),
            Self::Mouse => tr("Mouse wheel", "Колесо мыши"),
            Self::Bell => tr("Sound", "Звук"),
            Self::PasteLines => tr("Fold pastes", "Сворачивать вставки"),
            Self::Pet => tr("Yux the bat", "Летучая мышь Юкс"),
            Self::Updates => tr("Look for updates", "Искать обновления"),
            Self::Model => tr("Model", "Модель"),
            Self::Effort => tr("Effort", "Размышление"),
            Self::SmallModel => tr("Model for titles", "Модель для названий"),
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
                "The wheel scrolls the chat. Select text with shift held. Off: the terminal handles the mouse.",
                "Колесо листает чат, текст выделяется с зажатым shift. Выкл: мышью управляет терминал.",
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
            Self::Updates => tr(
                "Asks GitHub about a new version now and then. Nothing is installed until you enter /update.",
                "Иногда спрашивает GitHub о новой версии. Ничего не ставится, пока вы не введёте /update.",
            ),
            Self::Model => tr("Pick a model. ctrl+d in the list makes it the default.", "Выбор модели. ctrl+d в списке делает её моделью по умолчанию."),
            Self::Effort => tr("How long the model thinks before it answers.", "Сколько модель думает перед ответом."),
            Self::SmallModel => tr(
                "A cheap model that names sessions. Empty: the main model.",
                "Дешёвая модель, которая называет сессии. Пусто: основная модель.",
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
            Self::Language => if c.language.starts_with("ru") { "ru" } else { "en" }.into(),
            Self::Theme => if c.theme.ends_with("light") { "mono_light" } else { "mono_dark" }.into(),
            Self::Palette => crate::theme::PALETTES.iter().find(|p| p.0 == c.palette).map_or("traffic", |p| p.0).into(),
            Self::Mouse => on_off(c.mouse),
            Self::Bell => on_off(c.notify),
            Self::PasteLines => c.paste_lines.to_string(),
            Self::Updates => on_off(c.check_updates),
            Self::Pet => on_off(c.pet),
            Self::Model => c.model.clone(),
            Self::Effort => c.effort.clone(),
            Self::SmallModel => c.small_model.clone().unwrap_or_default(),
            Self::Keys => c.provider.clone(),
            Self::Mode => PermissionMode::parse(&c.permission_mode).as_str().into(),
            Self::Allow => c.allow_commands.join(", "),
            Self::Budget => c.budget_usd.map(|b| b.to_string()).unwrap_or_default(),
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
            // Chosen in their own menus.
            Self::Model | Self::Keys => {}
        }
        Ok(())
    }

    /// The value as the menu shows it.
    pub fn show(self, c: &Config) -> String {
        let v = self.get(c);
        match (self, v.as_str()) {
            (Self::Language, "ru") => "Русский".into(),
            (Self::Language, _) => "English".into(),
            (Self::Theme, "mono_light") => tr("light", "светлая").into(),
            (Self::Theme, _) => tr("dark", "тёмная").into(),
            (Self::Palette, "traffic") => tr("traffic light", "светофор").into(),
            (Self::Palette, "neon") => tr("neon", "неон").into(),
            (Self::Palette, "acid") => tr("acid", "кислота").into(),
            (Self::Palette, "amber") => tr("amber", "янтарь").into(),
            (Self::Palette, "classic") => tr("classic terminal", "классика терминала").into(),
            (Self::Palette, "soft") => tr("soft", "мягкие").into(),
            (Self::Mouse | Self::Bell | Self::Updates | Self::Pet, "on") => tr("on", "вкл").into(),
            (Self::Mouse | Self::Bell | Self::Updates | Self::Pet, _) => tr("off", "выкл").into(),
            (Self::PasteLines, "0") => tr("never", "никогда").into(),
            (Self::PasteLines, "1") => tr("over 1 line", "длиннее 1 строки").into(),
            (Self::PasteLines, n) => format!("{} {n} {}", tr("over", "длиннее"), tr("lines", "строк")),
            (Self::Mode, m) => PermissionMode::parse(m).label().into(),
            (Self::Budget, "") => tr("no limit", "без лимита").into(),
            (Self::Budget, b) => format!("${b}"),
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
        assert_eq!(Id::Language.step(&c, -1), Some("ru"));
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
    }
}
