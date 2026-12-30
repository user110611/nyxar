<p align="center">
  <img src="assets/social-preview.png" alt="nyxar" width="640">
</p>

<p align="center">
  <a href="https://github.com/user110611/nyxar/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/user110611/nyxar/ci.yml?branch=main&style=flat-square&label=CI&color=555" alt="CI"></a>
  <a href="https://github.com/user110611/nyxar/releases/latest"><img src="https://img.shields.io/github/v/release/user110611/nyxar?style=flat-square&color=333" alt="Release"></a>
  <a href="https://github.com/user110611/nyxar/releases"><img src="https://img.shields.io/github/downloads/user110611/nyxar/total?style=flat-square&color=333" alt="Downloads"></a>
  <a href="https://github.com/user110611/nyxar/stargazers"><img src="https://img.shields.io/github/stars/user110611/nyxar?style=flat-square&color=333" alt="Stars"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-all%20rights%20reserved-333?style=flat-square" alt="License"></a>
  <img src="https://img.shields.io/badge/rust-2024-333?style=flat-square&logo=rust" alt="Rust">
</p>

<p align="center"><b>Агентный CLI для работы с кодом через любую нейросеть.</b><br>
Claude · OpenAI · Gemini · OpenRouter · Ollama · LM Studio · любой OpenAI-совместимый API · MCP</p>

<p align="center"><a href="https://user110611.github.io/nyxar/"><b>Сайт Nyxar CLI</b></a> · <a href="#english">English</a> · <a href="#установка">Установка</a> · <a href="ROADMAP.md">Roadmap</a></p>

<p align="center">
  <img src="assets/screenshot-chat.svg" alt="nyxar: правка файла с diff" width="820">
</p>

nyxar читает и правит файлы, запускает команды, ищет по проекту и перед каждым рискованным шагом спрашивает разрешение. Один бинарник на Rust, без Node и Python. Черно-белый интерфейс в терминале с цветными метками. И летучая мышь.

<p align="center">
  <img src="assets/yux.svg" alt="Юкс, летучая мышь nyxar: прилетает, ждет, думает, работает, просит разрешения, радуется, спит" width="720">
</p>

## Возможности

- **Юкс.** Летучая мышь сидит рядом с полем ввода и показывает, чем занят nyxar: думает, работает, ждет разрешения, радуется или устала от лимитов. По файлам он бегает глазами, правки печатает крыльями, после долгой работы танцует, а от скуки ловит светлячка. Если долго не печатать, засыпает вниз головой. На Новый год надевает колпак. Погладить можно мышью или через `/yux`, отключить в `f2`.
- **Любая модель.** Claude (официальный SDK, adaptive thinking, effort), OpenAI, Gemini, OpenRouter, локальные Ollama и LM Studio, свой адрес. Модель и провайдер меняются на лету через `/model`.
- **Голосовой ввод.** Зажмите `f4` и говорите: слова сразу появляются в поле ввода. Работает TinyASR от Telegram, 75 языков, речь распознается на вашем компьютере и никуда не уходит. Язык речи выбирается отдельно от языка интерфейса.
- **Несколько моделей на одну задачу.** `/team добавь экспорт в CSV с тестами`: главная модель делит работу, остальные делают свои части одновременно, а она проверяет результат и собирает все вместе. Кто помогает, выбирается в `/team` без задачи, модели могут быть от разных провайдеров. Видно, чем занят каждый и сколько это стоит. Один файл двое сразу не правят, `/rewind` откатывает работу всей команды.
- **Вход по аккаунту.** `/login` открывает браузер, вы входите в OpenRouter, и nyxar сам получает доступ. Ключ копировать не нужно. В одном аккаунте Claude, GPT, Gemini и бесплатные модели.
- **Ключи в системном хранилище.** Для остальных провайдеров `/login` открывает страницу с ключами по `ctrl+o` и кладет ключ в Windows Credential Manager, macOS Keychain или Secret Service, а не в файл.
- **Права под контролем.** Режимы ask, auto-edit, plan и bypass. Команда перед запуском видна целиком, длинную листают `pgup` и `pgdn`. Варианты ответа: разрешить один раз, разрешить на сессию, отклонить и объяснить, что делать вместо этого. О каждом файле вне папки проекта nyxar спрашивает отдельно, даже если его нужно только прочитать.
- **История и откат.** Сессии хранятся локально в SQLite. Есть `/resume` с поиском, форк, `nyxar -c`. `/rewind` откатывает и файлы, и разговор к любому запросу.
- **Деньги и контекст на виду.** Токены и стоимость считаются в реальном времени. Есть лимит бюджета, индикатор контекста и автосжатие.
- **Лимиты пережидает сам.** Когда провайдер просит подождать, nyxar показывает обратный отсчет и повторяет запрос. `esc` прерывает ожидание.
- **Код читается легко.** В ответах подсвечен синтаксис, в diff выделены слова, которые изменились.
- **Скриншоты и картинки.** `ctrl+v` прикладывает картинку из буфера, `alt+s` делает снимок экрана, файл можно перетащить в окно. Большие картинки сами уменьшаются до размера, который примет модель.
- **Вставка без сюрпризов.** Многострочный текст вставляется целиком и ничего не отправляет сам. Длинный сворачивается в метку, модель получает его полностью.
- **Цвет показывает состояние.** Зеленый: готово. Красный: ошибка. Желтый: лимит, отказ или контекст почти заполнен. Рядом всегда есть знак `✓` `✗` `⚠`, так что с `NO_COLOR` все тоже понятно.
- **Настройки под рукой.** `f2` открывает меню: язык (русский, английский, итальянский), тема, шесть палитр меток, голосовой ввод, горячие клавиши, модель, права, бюджет. Каждое изменение сразу сохраняется.
- **Обновление на месте.** Когда выходит новая версия, nyxar показывает это над полем ввода. `/update` скачивает ее, ставит и возвращает вас в тот же разговор.
- **Удобный ввод.** `@файл` с автодополнением, `!команда` в shell, многострочный ввод с отменой правок, история через `ctrl+r`, очередь сообщений. Сочетания клавиш работают и в русской раскладке.
- **Расширяемость.** MCP-серверы, свои slash-команды из Markdown, хуки, профили, резервный провайдер.
- **Для скриптов и CI.** `nyxar -p "..." --json`.

<p align="center">
  <img src="assets/screenshot-team.svg" alt="Команда: несколько моделей работают над одной задачей" width="820">
</p>

Большую задачу nyxar может разделить между субагентами: до шести копий той же модели работают одновременно, а в чате видно, чем занята каждая и что она изменила. Одни только ищут и читают, другие меняют файлы с теми же правами, что и главный агент. nyxar запускает их сам, когда это полезно, или по просьбе: `/agents задача`.

Для самых сложных задач есть `/ultracode`: модель думает, сколько нужно, сама раздает работу субагентам, до двенадцати одновременно, и дает другим субагентам проверить результат. Субагенты работают с любой моделью. Токенов уходит заметно больше; вернуться к обычной работе можно через `/effort high`.

`/btw` делит окно на две части: справа чат, где можно спрашивать о работе и коде, слева nyxar продолжает задачу. Ответ приходит сразу, ждать конца работы не нужно, и в контекст задачи этот разговор не попадает. `tab` или клик переключает между чатами, `esc` закрывает правый; следующий `/btw` откроет его с того же места.

<p align="center">
  <img src="assets/screenshot-btw.svg" alt="Чат сбоку: вопрос по коду, пока nyxar работает над задачей" width="820">
</p>

<p align="center">
  <img src="assets/screenshot-models.svg" alt="Выбор модели" width="49%">
  <img src="assets/screenshot-permission.svg" alt="Запрос разрешения" width="49%">
</p>

<p align="center">
  <img src="assets/screenshot-attach.svg" alt="Скриншот и длинная вставка в поле ввода" width="820">
</p>

<p align="center">
  <img src="assets/screenshot-settings.svg" alt="Меню настроек" width="620">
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
nyxar -p "добавь тесты" --team          # задачу делают все модели из team
nyxar login                             # войти в OpenRouter через браузер
nyxar doctor                            # проверить ключи, сеть и MCP
nyxar update                            # обновиться до последней версии
```

Проще всего начать так: `/login`, «OpenRouter», войти в браузере. nyxar сразу включит бесплатные модели, другую можно выбрать в `/model`. Платные модели списывают деньги с баланса OpenRouter. Если nyxar работает на сервере по SSH, откройте ссылку на своем компьютере и вставьте код с той страницы.

Для Claude напрямую нужен ключ API из Claude Console, вход через `ant auth login` или переменная `ANTHROPIC_API_KEY`. Войти по подписке Claude Pro или Max нельзя: Anthropic не разрешает это сторонним программам.

<p align="center">
  <img src="assets/screenshot-signin.svg" alt="Вход в OpenRouter через браузер" width="820">
</p>

## Голосовой ввод

<p align="center">
  <img src="assets/screenshot-voice.svg" alt="Голосовой ввод: Юкс слушает, слова появляются в поле ввода" width="820">
</p>

Зажмите `f4`, скажите, что нужно сделать, и отпустите. Если нажать коротко, запись идет до следующего нажатия. То же делает кнопка «Голос» под полем ввода. `enter` во время записи сразу отправляет запрос, `esc` убирает сказанное.

При первом нажатии nyxar предложит скачать модель языка, 30–40 МБ с huggingface.co. Дальше интернет для распознавания не нужен. Язык выбирается в `/voice` или в `f2`, клавиша тоже. На Linux для записи нужна одна из программ `parec`, `arecord` или `rec`.

Некоторые терминалы не сообщают, что клавишу отпустили. Там запись идет, пока клавиша повторяется, или до второго нажатия.

## Клавиши

Любое сочетание с `ctrl`, `alt` или `f1`–`f12` из списка ниже, кроме `ctrl+v`, `ctrl+c` и `ctrl+j`, можно сменить в `/keys`.

| Клавиша | Действие |
|---|---|
| `enter` | отправить; пока nyxar работает, сообщение встает в очередь |
| `shift+enter`, `alt+enter`, `ctrl+j`, `\` и `enter` | новая строка |
| `ctrl+v` | вставить; длинный текст свернется, повторная вставка развернет его |
| `ctrl+v` или `alt+v` | приложить картинку из буфера обмена |
| `f4` | зажать и говорить |
| `alt+s` | сделать скриншот и приложить |
| `alt+c` | скопировать последний ответ |
| `ctrl+z`, `ctrl+y` | отменить и вернуть правку в поле ввода |
| `shift+tab` | режим: ask → auto-edit → auto-accept → plan |
| `esc` | закрыть окошко команды, прервать; на пустом вводе — откат (`/rewind`) |
| `ctrl+r` | поиск по истории ввода |
| `ctrl+o` | развернуть diff, вывод, вставки и размышления |
| `ctrl+t` | список задач |
| `/btw`, `tab` | открыть чат сбоку; перейти из одного чата в другой |
| `@путь` | приложить файл или картинку |
| `!команда` | выполнить в shell; вывод уйдет в следующий запрос |
| колесо, `pgup`, `pgdn` | листать разговор |
| протянуть мышью | выделить текст и скопировать его |
| двойной, тройной клик | скопировать слово, абзац |
| `f1`, `f2` | справка и настройки |

Выделенный текст попадает в буфер обмена, как только отпустить кнопку: без отступов, рамок и номеров строк, а перенесенные по ширине окна строки склеиваются обратно. Если тянуть к верхнему краю чата или ниже нижнего, он листается. `ctrl+c` копирует выделенное еще раз, `esc` снимает выделение. Выделить что угодно средствами самого терминала можно с зажатым `shift`; отдать ему мышь совсем — в `f2`, «Мышь».

## Команды

`/login` `/model` `/team` `/agents` `/effort` `/ultracode` `/mode` `/plan` `/resume` `/new` `/fork` `/rewind` `/compact` `/btw` `/compare` `/cost` `/usage` `/todos` `/diff` `/commit` `/init` `/title` `/export` `/mcp` `/permissions` `/profile` `/theme` `/lang` `/doctor` `/settings` `/paste` `/screenshot` `/voice` `/keys` `/copy` `/update` `/yux` `/clear` `/quit`

Для выбора хватает первых букв: `/effort hi`, `/mode pl`, `/model qw`. Без уточнения `/effort`, `/mode`, `/lang` и `/profile` показывают список. Выбранная модель остается во всех чатах и после перезапуска.

Ответ команды и вывод `!команды` появляются в окошке над полем ввода и остаются на виду, пока nyxar пишет. `esc` или следующая команда закрывает его, длинный вывод листается колесом или `pgup`, `pgdn`.

Свои команды пишутся как Markdown-файлы в `.nyxar/commands/имя.md` (в проекте) или в папке конфига `commands/`. `$ARGUMENTS` заменяется текстом после команды.

## Конфигурация

Основное меняется в меню `f2`. Остальное — в файле: его открывает «Файл настроек» в том же меню, а путь показывает `nyxar config`. Сохраненные изменения применяются сразу, перезапуск нужен только MCP-серверам. Пример:

```toml
provider = "anthropic"
model = "claude-opus-5-5"
effort = "high"                # low | medium | high | xhigh | max | ultracode
permission_mode = "ask"        # ask | auto | plan | bypass
language = "ru"                # ru, en или it
palette = "traffic"            # traffic | neon | acid | amber | classic | soft
budget_usd = 5.0
temperature = 0.7              # от 0 до 2; Claude ее не принимает
allow_commands = ["cargo test", "git status"]
allow_folders = ["../shared"]   # папки вне проекта, о которых не нужно спрашивать
fallback_provider = "openrouter"
fallback_model = "anthropic/claude-sonnet-5-5"
small_model = "claude-haiku-5-5"   # для названий сессий
team = ["openai/gpt-5.1", "openrouter/google/gemini-2.5-pro"]   # кто помогает по /team
mouse = true                   # прокрутка колесом и выделение текста
paste_lines = 5                # вставки длиннее сворачиваются; 0 — никогда
check_updates = true           # узнавать о новых версиях
pet = true                     # летучая мышь Юкс рядом с полем ввода
voice = true                   # голосовой ввод
voice_language = "uk"          # язык речи; без записи — как у интерфейса

[keys]                         # свои горячие клавиши, все названия показывает /keys
voice = "ctrl+space"

[context_windows]              # размер контекста, если nyxar его не знает
qwen3 = 32768                  # начало имени модели = токены

[max_tokens]                   # самый длинный ответ; без записи — сколько разрешит провайдер
qwen3 = 8192

[prices]                       # доллары за миллион токенов: [вход, выход]
"deepseek/deepseek-chat" = [0.27, 1.10]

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

В команде каждая модель тратит свои токены, поэтому задача с `/team` стоит дороже обычной. `budget_usd` считает расходы всех вместе. Права у команды общие: режим тот же, а в вопросе видно, какая модель спрашивает.

О новых версиях nyxar узнает у GitHub при запуске и потом раз в час. В запросе нет ничего, кроме версии самого nyxar, и без команды `/update` ничего не ставится. Проверка отключается в `f2`.

Команда из `allow_commands` проходит без вопроса, только если она одна: с `&`, `|`, `;`, скобками, перенаправлением или переносом строки nyxar все равно спросит. Песочницы нет: разрешенная команда работает с вашими правами и видит те же файлы, что и вы. В режиме bypass (auto-accept) вопросов нет совсем.

Переменная `NYXAR_HOME` задает папку, где лежат и конфиг, и сессии.

Инструкции для проекта nyxar берет из `NYXAR.md` или `AGENTS.md` (на пути от корня репозитория до текущей папки) и из глобального `NYXAR.md` в папке конфига.

## English

[Nyxar CLI](https://user110611.github.io/nyxar/en/) is an agentic coding CLI for any LLM, written in Rust. It reads and edits files, runs commands and searches your project. It asks before every risky step.

- Works with Claude, OpenAI, Gemini, OpenRouter, Ollama, LM Studio or any OpenAI-compatible endpoint. Switch models live with `/model`.
- Several models on one task: with `/team add a CSV export with tests` the active model splits the work, the others do their parts at the same time, and it checks the result. `/team` alone picks who helps, from any provider.
- `/ultracode` for the hardest tasks: the most thinking, up to twelve sub-agents at once, and fresh ones that check the result.
- Voice input: hold `f4` and speak. Speech is recognized on your computer with TinyASR by Telegram, in 75 languages; pick yours with `/voice`. Move any shortcut to another key with `/keys`.
- Sign in with an account: `/login` or `nyxar login` opens OpenRouter in the browser, and there is no key to copy. Keys of the other providers live in the system keychain.
- Permission modes ask, auto-edit, plan and bypass. Answers: allow once, allow for the session, or deny and explain. Files outside the project folder always need your approval, even to be read. There is no sandbox: an approved command runs with your own rights.
- Local SQLite sessions with search, fork and `nyxar -c`. `/rewind` restores both files and conversation.
- Live token and cost tracking, budget limit, context meter, auto-compact.
- Waits out rate limits with a countdown and tries again.
- Syntax colors in code, changed words marked in diffs, six palettes for the state colors.
- Screenshots and images: `ctrl+v` attaches the clipboard image, `alt+s` takes a screenshot, or drop a file onto the window.
- Multi-line pastes arrive whole and send nothing by themselves; long ones fold into a label.
- Settings menu on `f2`, help on `f1`.
- Yux the bat sits next to the prompt and acts out what nyxar is doing; a click or `/yux` pets the bat.
- Color marks the state: green for done, red for failed, yellow for limits.
- `/update` installs a new version and brings you back to the same session.
- `@file` mentions, `!shell`, undo, input history, message queue.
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

Все права защищены, условия в файле [LICENSE](LICENSE). Коротко: nyxar бесплатный, код можно читать, собирать и менять для себя, делать форк на GitHub и присылать pull request. Переносить код в другие проекты, продавать его или выдавать за свой без письменного разрешения нельзя. Версии до 0.4.1 включительно вышли под MIT. Чужой код внутри nyxar и его лицензии перечислены в [THIRD-PARTY.md](THIRD-PARTY.md).
