<p align="center">
  <img src="assets/social-preview.png" alt="nyxar" width="640">
</p>

<p align="center">
  <a href="https://github.com/user110611/nyxar/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/user110611/nyxar/ci.yml?branch=main&style=flat-square&label=CI&color=555" alt="CI"></a>
  <a href="https://github.com/user110611/nyxar/releases/latest"><img src="https://img.shields.io/github/v/release/user110611/nyxar?style=flat-square&color=333" alt="Release"></a>
  <a href="https://github.com/user110611/nyxar/releases"><img src="https://img.shields.io/github/downloads/user110611/nyxar/total?style=flat-square&color=333" alt="Downloads"></a>
  <a href="https://github.com/user110611/nyxar/stargazers"><img src="https://img.shields.io/github/stars/user110611/nyxar?style=flat-square&color=333" alt="Stars"></a>
  <a href="LICENSE"><img src="https://img.shields.io/github/license/user110611/nyxar?style=flat-square&color=333" alt="License"></a>
  <img src="https://img.shields.io/badge/rust-2024-333?style=flat-square&logo=rust" alt="Rust">
</p>

<p align="center"><b>Агентный CLI для работы с кодом через любую нейросеть.</b><br>
Claude · OpenAI · Gemini · OpenRouter · Ollama · LM Studio · любой OpenAI-совместимый API · MCP</p>

<p align="center"><a href="#english">English</a> · <a href="#установка">Установка</a> · <a href="ROADMAP.md">Roadmap</a></p>

<p align="center">
  <img src="assets/screenshot-chat.svg" alt="nyxar: правка файла с diff" width="820">
</p>

nyxar читает и правит файлы, запускает команды, ищет по проекту и перед каждым рискованным шагом спрашивает разрешение. Один бинарник на Rust, без Node и Python. Черно-белый интерфейс в терминале.

## Возможности

- **Любая модель.** Claude (официальный SDK, adaptive thinking, effort), OpenAI, Gemini, OpenRouter, локальные Ollama и LM Studio, свой адрес. Модель и провайдер меняются на лету через `/model`.
- **Ключи в системном хранилище.** `/login` кладет ключ в Windows Credential Manager, macOS Keychain или Secret Service, а не в файл.
- **Права под контролем.** Режимы ask, auto-edit, plan и bypass. Варианты ответа: разрешить один раз, разрешить на сессию, отклонить и объяснить, что делать вместо этого.
- **История и откат.** Сессии хранятся локально в SQLite. Есть `/resume` с поиском, форк, `nyxar -c`. `/rewind` откатывает и файлы, и разговор к любому запросу.
- **Деньги и контекст на виду.** Токены и стоимость считаются в реальном времени. Есть лимит бюджета, индикатор контекста и автосжатие.
- **Удобный ввод.** `@файл` с автодополнением, картинки, `!команда` в shell, многострочный ввод, история через `ctrl+r`, очередь сообщений.
- **Расширяемость.** MCP-серверы, свои slash-команды из Markdown, хуки, профили, резервный провайдер.
- **Для скриптов и CI.** `nyxar -p "..." --json`.

<p align="center">
  <img src="assets/screenshot-models.svg" alt="Выбор модели" width="49%">
  <img src="assets/screenshot-permission.svg" alt="Запрос разрешения" width="49%">
</p>

## Установка

**Windows** (PowerShell). Ставит nyxar в PATH и создает ярлык в меню Пуск:

```powershell
irm https://raw.githubusercontent.com/user110611/nyxar/main/install.ps1 | iex
```

**macOS / Linux:**

```sh
curl -fsSL https://raw.githubusercontent.com/user110611/nyxar/main/install.sh | sh
```

**Из исходников** (нужен свежий stable Rust, https://rustup.rs):

```sh
cargo install --git https://github.com/user110611/nyxar nyxar --locked
```

Готовые архивы для Windows, Linux (x86_64, arm64) и macOS (Intel, Apple Silicon) лежат на странице [Releases](https://github.com/user110611/nyxar/releases).

## Быстрый старт

```sh
nyxar                                   # интерактивный режим; при первом запуске откроется /login
nyxar -c                                # продолжить последнюю сессию в этой папке
nyxar -p "объясни src/main.rs"          # один запрос без интерфейса
nyxar -p "найди TODO" --json            # события в JSON для скриптов и CI
nyxar doctor                            # проверить ключи, сеть и MCP
nyxar update                            # обновиться до последней версии
```

Для Claude можно не вводить ключ: достаточно войти через `ant auth login` или задать `ANTHROPIC_API_KEY`.

## Клавиши

| Клавиша | Действие |
|---|---|
| `enter` | отправить; пока nyxar работает, сообщение встает в очередь |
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

Свои команды пишутся как Markdown-файлы в `.nyxar/commands/имя.md` (в проекте) или в папке конфига `commands/`. `$ARGUMENTS` заменяется текстом после команды.

## Конфигурация

`nyxar config` показывает путь к файлу. Пример:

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

Инструкции для проекта nyxar берет из `NYXAR.md` или `AGENTS.md` (на пути от корня репозитория до текущей папки) и из глобального `NYXAR.md` в папке конфига.

## English

nyxar is an agentic coding CLI for any LLM, written in Rust. It reads and edits files, runs commands and searches your project. It asks before every risky step.

- Works with Claude, OpenAI, Gemini, OpenRouter, Ollama, LM Studio or any OpenAI-compatible endpoint. Switch models live with `/model`.
- API keys live in the system keychain.
- Permission modes ask, auto-edit, plan and bypass. Answers: allow once, allow for the session, or deny and explain.
- Local SQLite sessions with search, fork and `nyxar -c`. `/rewind` restores both files and conversation.
- Live token and cost tracking, budget limit, context meter, auto-compact.
- `@file` mentions, images, `!shell`, input history, message queue.
- MCP servers, custom Markdown slash commands, hooks, profiles, fallback provider. Headless mode: `nyxar -p "..." --json`.

Install on Windows: `irm https://raw.githubusercontent.com/user110611/nyxar/main/install.ps1 | iex`. On macOS or Linux: `curl -fsSL https://raw.githubusercontent.com/user110611/nyxar/main/install.sh | sh`. From source: `cargo install --git https://github.com/user110611/nyxar nyxar --locked`.

Screenshots are real frames from nyxar's renderer with staged example content (`cargo test -p nyxar screenshots` with `NYXAR_SCREENSHOTS=1`).

## Статистика

<a href="https://star-history.com/#user110611/nyxar&Date">
  <img src="https://api.star-history.com/svg?repos=user110611/nyxar&type=Date&theme=dark" alt="Star history" width="600">
</a>

## Участие

Баги и идеи — в [Issues](https://github.com/user110611/nyxar/issues). Как собрать и прислать изменения, описано в [CONTRIBUTING.md](CONTRIBUTING.md). Об уязвимостях пишите по инструкции из [SECURITY.md](SECURITY.md).

## Лицензия

[MIT](LICENSE)
