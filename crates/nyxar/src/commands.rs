//! Slash commands, built in and custom.

use std::path::Path;

use nyxar_config::Config;

use crate::i18n::tr;
use crate::settings::EFFORTS;

pub struct Command {
    pub name: String,
    pub description: String,
    /// For custom commands: the prompt template.
    pub template: Option<String>,
}

/// Name, English and Russian description.
pub const BUILTIN: &[(&str, &str, &str)] = &[
    ("help", "Keys and commands", "Клавиши и команды"),
    ("settings", "Language, theme, mouse, model, permissions", "Язык, тема, мышь, модель, права"),
    ("voice", "Language to speak; hold the key and dictate", "Язык голосового ввода; зажмите клавишу и диктуйте"),
    ("keys", "Move shortcuts to other keys", "Сменить горячие клавиши"),
    ("paste", "Attach an image or text from the clipboard", "Прикрепить картинку или текст из буфера"),
    ("screenshot", "Select a part of the screen and attach it", "Выделить область экрана и прикрепить"),
    ("copy", "Copy the last answer; /copy code: only its last code block", "Скопировать ответ; /copy code: только последний блок кода"),
    ("login", "Sign in or connect a provider with a key", "Войти в аккаунт или подключить провайдера ключом"),
    ("logout", "Remove the active provider's key", "Удалить ключ активного провайдера"),
    ("model", "Switch model and effort", "Сменить модель и размышление"),
    ("effort", "Reasoning effort, from low to ultracode", "Размышление: от low до ultracode"),
    ("ultracode", "Think as long as it takes and share the work with sub-agents", "Думать сколько нужно и делить работу с субагентами"),
    ("mode", "Permission mode: ask, auto, plan, bypass", "Режим прав: ask, auto, plan, bypass"),
    ("plan", "Toggle plan mode (read only)", "Режим плана (только чтение)"),
    ("resume", "Open a past session", "Открыть прошлую сессию"),
    ("new", "Start a new session", "Начать новую сессию"),
    ("fork", "Copy this session and continue in the copy", "Скопировать сессию и продолжить в копии"),
    ("rewind", "Undo files and conversation to an earlier prompt", "Откатить файлы и разговор к прошлому запросу"),
    ("compact", "Summarize the conversation to free context", "Сжать разговор, чтобы освободить контекст"),
    ("context", "Context size of the model; /context 200k sets it, /context auto goes back", "Размер контекста модели; /context 200k задаёт его, /context auto возвращает автоматический"),
    ("btw", "Side chat: ask while nyxar works, outside the context", "Чат сбоку: спросить, пока nyxar работает, не меняя контекст"),
    ("compare", "Ask the same question to two models", "Задать один вопрос двум моделям"),
    ("agents", "Split a task between sub-agents that work at the same time", "Разделить задачу между субагентами, которые работают одновременно"),
    ("team", "Several models do one task together; without a task: pick them", "Несколько моделей делают одну задачу вместе; без задачи: выбрать их"),
    ("cost", "Tokens and cost of this session", "Токены и стоимость сессии"),
    ("recount", "Count the price of this chat again; /recount 90: with 90% of the input from the cache", "Пересчитать цену чата; /recount 90: считать, что из кэша 90% входа"),
    ("usage", "Usage by day and model", "Расход по дням и моделям"),
    ("todos", "Show the task list", "Список задач"),
    ("diff", "Show uncommitted git changes", "Незакоммиченные изменения git"),
    ("commit", "Commit changes with a written message", "Закоммитить изменения с описанием"),
    ("init", "Write a NYXAR.md for this project", "Написать NYXAR.md для проекта"),
    ("title", "Rename this session", "Переименовать сессию"),
    ("export", "Save this session as Markdown", "Сохранить сессию в Markdown"),
    ("mcp", "MCP servers and their tools", "MCP-серверы и их инструменты"),
    ("permissions", "Allowed tools and commands", "Разрешённые инструменты и команды"),
    ("profile", "Switch to a named profile", "Переключить профиль"),
    ("theme", "Switch between dark and light", "Тёмная или светлая тема"),
    ("lang", "Interface language: en, ru, it", "Язык интерфейса: en, ru, it"),
    ("doctor", "Check keys, network and MCP", "Проверить ключи, сеть и MCP"),
    ("update", "Install the new version and restart in this session", "Поставить новую версию и вернуться в эту сессию"),
    ("yux", "Pet the bat", "Погладить Юкса"),
    ("clear", "Clear the screen", "Очистить экран"),
    ("quit", "Exit nyxar", "Выйти из nyxar"),
];

/// Built-in commands plus Markdown files from `.nyxar/commands` in the
/// project and `commands` in the config folder.
pub fn all(cwd: &Path) -> Vec<Command> {
    let mut out: Vec<Command> = BUILTIN
        .iter()
        .map(|(n, en, ru)| Command { name: (*n).into(), description: tr(en, ru).into(), template: None })
        .collect();
    let mut dirs = vec![cwd.join(".nyxar").join("commands")];
    if let Ok(d) = nyxar_config::Config::dir() {
        dirs.push(d.join("commands"));
    }
    for dir in dirs {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            if p.extension().and_then(|x| x.to_str()) != Some("md") {
                continue;
            }
            let Some(name) = p.file_stem().and_then(|s| s.to_str()) else { continue };
            if out.iter().any(|c| c.name == name) {
                continue;
            }
            let Ok(body) = std::fs::read_to_string(&p) else { continue };
            let description = body
                .lines()
                .find(|l| !l.trim().is_empty())
                .map(|l| l.trim_start_matches('#').trim().chars().take(60).collect())
                .unwrap_or_else(|| "Custom command".into());
            out.push(Command { name: name.to_string(), description, template: Some(body) });
        }
    }
    out
}

/// Commands whose name starts with what was typed after `/`.
pub fn matching<'a>(cmds: &'a [Command], typed: &str) -> Vec<&'a Command> {
    let t = typed.trim_start_matches('/').split_whitespace().next().unwrap_or("").to_lowercase();
    let mut v: Vec<&Command> = cmds.iter().filter(|c| c.name.starts_with(&t)).collect();
    if v.is_empty() {
        v = cmds.iter().filter(|c| fuzzy(&c.name, &t)).collect();
    }
    v
}

/// The command that a name stands for: itself, or the only one that starts so.
pub fn resolve<'a>(cmds: &'a [Command], name: &'a str) -> &'a str {
    let low = name.to_lowercase();
    let mut hits = cmds.iter().filter(|c| c.name.starts_with(&low));
    match (hits.next(), hits.next()) {
        (Some(c), None) => &c.name,
        _ => name,
    }
}

/// What can stand after a command, with a word about each. Empty for commands
/// that take something else, or nothing.
pub fn choices(name: &str, cfg: &Config) -> Vec<(String, String)> {
    let list: Vec<(&str, &str)> = match name {
        "effort" => EFFORTS
            .iter()
            .map(|e| {
                let about = match *e {
                    "low" => tr("quick answers", "быстрые ответы"),
                    "medium" => tr("everyday work", "обычная работа"),
                    "high" => tr("thinks things through", "обдумывает как следует"),
                    "xhigh" => tr("for hard tasks", "для сложных задач"),
                    "max" => tr("as long as it takes", "сколько потребуется"),
                    _ => tr("max, and sub-agents share the work", "max, и работу делят субагенты"),
                };
                (*e, about)
            })
            .collect(),
        "mode" => vec![
            ("ask", tr("asks before changes and commands", "спрашивает перед правками и командами")),
            ("auto", tr("edits files without asking", "правит файлы без вопросов")),
            ("plan", tr("only reads and makes a plan", "только читает и составляет план")),
            ("bypass", tr("never asks", "ни о чём не спрашивает")),
        ],
        "lang" => vec![("en", "English"), ("ru", "Русский"), ("it", "Italiano")],
        "profile" => cfg.profiles.keys().map(|p| (p.as_str(), "")).collect(),
        _ => vec![],
    };
    list.into_iter().map(|(v, d)| (v.to_string(), d.to_string())).collect()
}

/// The entry that was meant: in full, or by its first letters.
pub fn pick<'a>(list: impl Iterator<Item = &'a str> + Clone, typed: &str) -> Option<&'a str> {
    let low = typed.trim().to_lowercase();
    if low.is_empty() {
        return None;
    }
    list.clone().find(|v| v.to_lowercase() == low).or_else(|| list.clone().find(|v| v.to_lowercase().starts_with(&low)))
}

/// The task in a prompt that calls the team, such as `/team fix the build`.
pub fn team_task(prompt: &str) -> Option<&str> {
    let task = prompt.trim_start().strip_prefix("/team")?;
    (task.starts_with(char::is_whitespace) && !task.trim().is_empty()).then(|| task.trim())
}

/// True when the letters of `needle` appear in `hay` in order.
pub fn fuzzy(hay: &str, needle: &str) -> bool {
    let mut it = hay.chars().flat_map(char::to_lowercase);
    needle.chars().flat_map(char::to_lowercase).all(|c| it.any(|h| h == c))
}

/// Fills `$ARGUMENTS` in a custom command.
pub fn expand(template: &str, args: &str) -> String {
    if template.contains("$ARGUMENTS") {
        template.replace("$ARGUMENTS", args)
    } else if args.is_empty() {
        template.to_string()
    } else {
        format!("{template}\n\n{args}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_prefix_then_fuzzy() {
        let cmds = all(Path::new("."));
        assert_eq!(matching(&cmds, "/mod")[0].name, "model");
        assert!(matching(&cmds, "/rsm").iter().any(|c| c.name == "resume"));
    }

    #[test]
    fn the_first_letters_are_enough() {
        for (typed, want) in [("lo", "low"), ("me", "medium"), ("Hi", "high"), ("xh", "xhigh"), ("ma", "max"), ("ul", "ultracode"), ("max", "max")] {
            assert_eq!(pick(EFFORTS.iter().copied(), typed), Some(want));
        }
        assert_eq!((pick(EFFORTS.iter().copied(), "zz"), pick(EFFORTS.iter().copied(), " ")), (None, None));
        let cmds = all(Path::new("."));
        assert_eq!((resolve(&cmds, "ef"), resolve(&cmds, "effort")), ("effort", "effort"));
        // Two commands start like this, and /undo is another name of /rewind.
        assert_eq!((resolve(&cmds, "mod"), resolve(&cmds, "undo")), ("mod", "undo"));
    }

    #[test]
    fn a_team_needs_a_task() {
        assert_eq!(team_task("/team fix it\nnow"), Some("fix it\nnow"));
        for no in ["/team", "/team  ", "/teams go", "the /team go"] {
            assert_eq!(team_task(no), None, "{no}");
        }
    }

    #[test]
    fn expands_arguments() {
        assert_eq!(expand("Review $ARGUMENTS", "main.rs"), "Review main.rs");
    }
}
