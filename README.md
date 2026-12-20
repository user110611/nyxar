<pre>
█▄  █  ▀▄ ▄▀  ▀▄ ▄▀  ▄▀▀▀▄  █▀▀▀▄
█ ▀▄█    █     ▄▀▄   █▀▀▀█  █▀▀█
▀   ▀    ▀    ▀   ▀  ▀   ▀  ▀   ▀
</pre>

**nyxar** — агентный CLI для работы с кодом через любую нейросеть. Читает и правит файлы, запускает команды, ищет по проекту, а перед каждым рискованным шагом спрашивает разрешение. Написан на Rust, интерфейс черно-белый.

*English summary below.*

## Установка

```sh
cargo install --git https://github.com/user110611/nyxar nyxar --locked
```

Нужен Rust 1.90+ (https://rustup.rs).

## Быстрый старт

```sh
nyxar            # интерактивный режим; при первом запуске откроется /login
nyxar -c         # продолжить последнюю сессию в этой папке
nyxar -p "объясни src/main.rs"          # один запрос без интерфейса
nyxar -p "найди TODO" --json            # события в JSON, для скриптов и CI
nyxar doctor     # проверить ключи, сеть и MCP
```

## Провайдеры и ключи

`/login` — выбрать провайдера и вставить ключ. Ключ хранится в системном хранилище (Windows Credential Manager, macOS Keychain, Secret Service), а не в файле. Ключ из переменной окружения тоже подхватывается.

Из коробки: Anthropic (Claude), OpenAI, Google Gemini, OpenRouter, Ollama, LM Studio, а также любой OpenAI-совместимый адрес через «Custom endpoint».

Для Claude можно не вводить ключ, а войти через `ant auth login` или задать `ANTHROPIC_API_KEY`.

`/model` — список моделей по провайдерам, `←→` меняет effort, `ctrl+d` делает модель моделью по умолчанию.

## Клавиши

| Клавиша | Действие |
|---|---|
| `enter` | отправить (пока nyxar работает, сообщение встает в очередь) |
| `shift+enter`, `alt+enter`, `ctrl+j` | новая строка |
| `shift+tab` | режим: ask → auto-edit → plan |
| `esc` | прервать; на пустом вводе — откат (`/rewind`) |
| `ctrl+r` | поиск по истории ввода |
| `ctrl+o` | развернуть diff, вывод и размышления |
| `ctrl+t` | список задач |
| `@путь` | приложить файл или картинку |
| `!команда` | выполнить в shell; вывод уйдет в следующий запрос |

## Команды

`/login` `/model` `/effort` `/mode` `/plan` `/resume` `/new` `/fork` `/rewind` `/compact` `/btw` `/compare` `/cost` `/usage` `/todos` `/diff` `/commit` `/init` `/title` `/export` `/mcp` `/permissions` `/profile` `/theme` `/lang` `/doctor` `/config` `/clear` `/quit`

Свои команды — Markdown-файлы в `.nyxar/commands/имя.md` (в проекте) или в папке конфига `commands/`. `$ARGUMENTS` заменяется текстом после команды.

## Конфигурация

`nyxar config` выводит путь к файлу. Пример:

```toml
provider = "anthropic"
model = "claude-opus-5-5"
effort = "high"
permission_mode = "ask"        # ask | auto | plan | bypass
language = "ru"
budget_usd = 5.0
allow_commands = ["cargo test", "git status"]
fallback_provider = "openrouter"
fallback_model = "anthropic/claude-sonnet-5-5"
small_model = "claude-haiku-5-5"   # для названий сессий

[profiles.cheap]
model = "claude-haiku-5-5"
effort = "low"

[mcp_servers.github]
command = "npx"
args = ["-y", "@modelcontextprotocol/server-github"]
env = { GITHUB_TOKEN = "..." }

[hooks]
post_tool = ["cargo fmt"]
```

Инструкции для проекта nyxar читает из `NYXAR.md` или `AGENTS.md` (от корня репозитория до текущей папки) и из глобального `NYXAR.md` в папке конфига.

## English

nyxar is an agentic coding CLI for any LLM, written in Rust. It reads and edits files, runs commands and searches your project. It asks before every risky step. It works with Claude, OpenAI, Gemini, OpenRouter, Ollama, LM Studio or any OpenAI-compatible endpoint. Keys live in the system keychain. Sessions are stored locally in SQLite: resume with `/resume` or `nyxar -c`. Run `nyxar --help` for flags and `/help` inside for keys.

See [ROADMAP.md](ROADMAP.md) for what works today and what is planned.

## License

MIT
