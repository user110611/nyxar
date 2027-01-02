<p align="center">
  <img src="assets/social-preview.png" alt="nyxar" width="640">
</p>

<p align="center">
  <a href="README.md"><img src="https://img.shields.io/badge/English-fff?style=for-the-badge" alt="English"></a>
  <a href="README.ru.md"><img src="https://img.shields.io/badge/%D0%A0%D1%83%D1%81%D1%81%D0%BA%D0%B8%D0%B9-333?style=for-the-badge" alt="Русский"></a>
  <a href="README.it.md"><img src="https://img.shields.io/badge/Italiano-333?style=for-the-badge" alt="Italiano"></a>
</p>

<p align="center">
  <a href="https://github.com/nyxar-project/nyxar/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/nyxar-project/nyxar/ci.yml?branch=main&style=flat-square&label=CI&color=555" alt="CI"></a>
  <a href="https://github.com/nyxar-project/nyxar/releases/latest"><img src="https://img.shields.io/github/v/release/nyxar-project/nyxar?style=flat-square&color=333" alt="Release"></a>
  <a href="https://github.com/nyxar-project/nyxar/releases"><img src="https://img.shields.io/github/downloads/nyxar-project/nyxar/total?style=flat-square&color=333" alt="Downloads"></a>
  <a href="https://github.com/nyxar-project/nyxar/stargazers"><img src="https://img.shields.io/github/stars/nyxar-project/nyxar?style=flat-square&color=333" alt="Stars"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-all%20rights%20reserved-333?style=flat-square" alt="License"></a>
  <img src="https://img.shields.io/badge/rust-2024-333?style=flat-square&logo=rust" alt="Rust">
</p>

<p align="center"><b>An agentic coding CLI for any LLM.</b><br>
Claude · OpenAI · Gemini · OpenRouter · Ollama · LM Studio · any OpenAI-compatible API · MCP</p>

<p align="center"><a href="https://nyxar-project.github.io/nyxar/en/"><b>Nyxar CLI website</b></a> · <a href="#installation">Installation</a> · <a href="ROADMAP.md">Roadmap</a> (in Russian)</p>

<p align="center">
  <img src="assets/screenshot-chat.svg" alt="nyxar: editing a file with a diff" width="820">
</p>

nyxar reads and edits files, runs commands, searches your project, and asks before every risky step. One Rust binary, no Node or Python. A black and white interface in the terminal with colored marks. And a bat.

<p align="center">
  <img src="assets/yux.svg" alt="Yux, the nyxar bat: flies in, waits, thinks, works, asks for permission, celebrates, sleeps" width="720">
</p>

## Features

- **Yux.** The bat sits next to the prompt and shows what nyxar is doing: thinking, working, waiting for permission, celebrating or worn out by rate limits. Yux scans files with its eyes, types edits with its wings, dances after a long job and chases a firefly when bored. Stop typing for a while and it falls asleep upside down. At New Year it puts on a hat. Pet it with the mouse or `/yux`, turn it off in `f2`.
- **Any model.** Claude (official SDK, adaptive thinking, effort), OpenAI, Gemini, OpenRouter, local Ollama and LM Studio, or your own endpoint. Switch model and provider on the fly with `/model`.
- **Voice input.** Hold `f4` and speak: the words appear in the prompt right away. It runs TinyASR by Telegram, 75 languages, and the speech is recognized on your computer and never leaves it. The speech language is set separately from the interface language.
- **Web search.** The model looks up fresh versions, documentation and errors by itself and answers with links. It works with any model, local ones too. [How it works and what it costs](#web-search).
- **Several models on one task.** `/team add a CSV export with tests`: the main model splits the work, the others do their parts at the same time, and it checks the result and puts everything together. `/team` without a task picks who helps; the models can come from different providers. You see what each one is doing and what it costs. Two models never edit the same file at once, and `/rewind` undoes the work of the whole team.
- **Sign in with an account.** `/login` opens the browser, you sign in, and nyxar gets access by itself. There is no key to copy. An OpenRouter account covers Claude, GPT, Gemini and free models. With a ChatGPT account, GPT runs on your Plus or Pro plan.
- **Keys in the system keychain.** For Claude, GPT and Gemini directly, `/login` opens the page with the keys in the browser. Create a key there and copy it: nyxar checks it and connects. On Windows it notices the copied key by itself, on macOS and Linux you paste it. The key is stored in Windows Credential Manager, macOS Keychain or Secret Service, not in a file.
- **Permissions under control.** Modes: ask, auto-edit, plan and bypass. You see the whole command before it runs; `pgup` and `pgdn` scroll a long one. Your answers: allow once, allow for the session, or deny and explain what to do instead. nyxar asks separately about every file outside the project folder, even if it only needs to read it.
- **History and undo.** Sessions are stored locally in SQLite. There is `/resume` with search, fork and `nyxar -c`. `/rewind` takes both the files and the conversation back to any request.
- **Money and context in sight.** Tokens and cost are counted live. There is a budget limit, a context meter and auto-compact.
- **Waits out rate limits.** When a provider asks to wait, nyxar shows a countdown and repeats the request. `esc` stops the wait.
- **Code that is easy to read.** Answers have syntax colors, and diffs mark the words that changed.
- **Screenshots and images.** `ctrl+v` attaches an image from the clipboard, `alt+s` takes a screenshot, and you can drop a file onto the window. Large images shrink to a size the model accepts.
- **Pasting without surprises.** Multi-line text arrives whole and sends nothing by itself. A long paste folds into a label, and the model still gets all of it.
- **Color shows the state.** Green: done. Red: failed. Yellow: a limit, a refusal, or the context is almost full. There is always a `✓` `✗` `⚠` sign next to it, so everything is clear with `NO_COLOR` too.
- **Settings at hand.** `f2` opens a menu: language (English, Russian, Italian), theme, six palettes for the marks, voice input, shortcuts, model, permissions, budget. Every change is saved at once.
- **Updates in place.** When a new version is out, nyxar says so above the prompt. `/update` downloads it, installs it and brings you back to the same conversation.
- **Comfortable input.** `@file` with completion, `!command` for the shell, multi-line input with undo, history on `ctrl+r`, a message queue. Shortcuts also work in the Russian keyboard layout.
- **Extensible.** MCP servers, your own slash commands in Markdown, hooks, profiles, a fallback provider.
- **For scripts and CI.** `nyxar -p "..." --json`.

<p align="center">
  <img src="assets/screenshot-team.svg" alt="A team: several models work on one task" width="820">
</p>

nyxar can split a big task between sub-agents: up to six copies of the same model work at the same time, and the chat shows what each one is doing and what it has changed. Some only search and read, others edit files with the same permissions as the main agent. nyxar starts them by itself when it helps, or when you ask: `/agents task`.

For the hardest tasks there is `/ultracode`: the model thinks for as long as it needs, hands out work to up to twelve sub-agents at once, and has other sub-agents check the result. Sub-agents work with any model. This uses noticeably more tokens; `/effort high` takes you back to normal.

`/btw` splits the window in two: on the right, a chat where you can ask about the work and the code; on the left, nyxar carries on with the task. The answer comes right away, without waiting for the task to finish, and this conversation stays out of the task's context. `tab` or a click switches between the chats, `esc` closes the right one, and the next `/btw` opens it where you left off.

<p align="center">
  <img src="assets/screenshot-btw.svg" alt="A side chat: a question about the code while nyxar works on the task" width="820">
</p>

<p align="center">
  <img src="assets/screenshot-models.svg" alt="Choosing a model" width="49%">
  <img src="assets/screenshot-permission.svg" alt="A permission request" width="49%">
</p>

<p align="center">
  <img src="assets/screenshot-attach.svg" alt="A screenshot and a long paste in the prompt" width="820">
</p>

<p align="center">
  <img src="assets/screenshot-settings.svg" alt="The settings menu" width="620">
</p>

The screenshots are real frames from nyxar's renderer with staged example content.

## Installation

**Windows** (PowerShell). Adds nyxar to PATH and creates a Start menu shortcut:

```powershell
irm https://raw.githubusercontent.com/nyxar-project/nyxar/main/install.ps1 | iex
```

**macOS / Linux:**

```sh
curl -fsSL https://raw.githubusercontent.com/nyxar-project/nyxar/main/install.sh | sh
```

**From source** (needs a recent stable Rust, https://rustup.rs):

```sh
cargo install --git https://github.com/nyxar-project/nyxar nyxar --locked
```

Ready-made archives for Windows, Linux (x86_64, arm64) and macOS (Intel, Apple Silicon) are on the [Releases](https://github.com/nyxar-project/nyxar/releases) page.

## Quick start

```sh
nyxar                                   # interactive mode; the first start opens /login
nyxar -c                                # continue the last session in this folder
nyxar -p "explain src/main.rs"          # one request, no interface
nyxar -p "find TODO" --json             # JSON events for scripts and CI
nyxar -p "add tests" --team             # all models from team do the task
nyxar login                             # sign in to OpenRouter in the browser
nyxar login chatgpt                     # the same with your ChatGPT plan
nyxar doctor                            # check keys, network and MCP
nyxar update                            # update to the latest version
```

The easiest way to start: `/login`, "OpenRouter", sign in in the browser. nyxar turns on the free models right away; pick another one in `/model`. Paid models are charged to your OpenRouter balance. If nyxar runs on a server over SSH, open the link on your own computer and paste the code from that page.

Have ChatGPT Plus or Pro? Choose "ChatGPT" in `/login`: requests use your plan, and no API key is needed. This is OpenAI's official [Sign in with ChatGPT](https://developers.openai.com/siwc), still in preview. What is left of the plan and the limit for nyxar are in the [ChatGPT settings](https://chatgpt.com/settings/usage). `/logout` ends the sign-in.

To use Claude directly you need an API key from the Claude Console: `/login`, "Anthropic", and the page for it opens in the browser. There is nothing else to install. The `ANTHROPIC_API_KEY` variable and an existing `ant auth login` sign-in work too. You cannot sign in with a Claude Pro or Max subscription: Anthropic does not allow third-party programs to do that. Google does not lend Gemini plans to nyxar either, so Gemini needs a key or OpenRouter.

<p align="center">
  <img src="assets/screenshot-signin.svg" alt="Signing in to OpenRouter in the browser" width="820">
</p>

## Voice input

<p align="center">
  <img src="assets/screenshot-voice.svg" alt="Voice input: Yux listens, the words appear in the prompt" width="820">
</p>

Hold `f4`, say what needs to be done, and let go. After a short press, recording goes on until the next press. The "Voice" button under the prompt does the same. While recording, `enter` sends the request right away and `esc` discards what you said.

On the first press nyxar offers to download the model for your language, 30–40 MB from huggingface.co. After that, recognition needs no internet. The language is set in `/voice` or `f2`, and so is the key. On Linux, recording needs one of these programs: `parec`, `arecord` or `rec`.

Some terminals do not report that a key was released. There, recording goes on while the key repeats, or until the second press.

## Web search

Ask "which version of tokio is the newest?", and the model searches the web. Before a search nyxar asks for permission and shows the query and who gets it. The provider of your model does the searching, with the same key or account:

| Provider | Price of a search, besides the tokens |
|---|---|
| Claude, OpenAI | 1 cent |
| ChatGPT plan | no separate price, counts toward the plan |
| OpenRouter | about 0.7 cents |
| Gemini | 5,000 a month are free, then 1.4 cents; needs a key with billing |
| DeepSeek, Z.ai | 0.075 cents, 1 cent |

nyxar adds the price to the cost of the chat, except for Gemini searches beyond the free ones.

All other models, including Ollama and LM Studio, search with [Exa](https://exa.ai): the query leaves your computer and goes there. It is free and needs no key, but the number of searches is limited. When they run out, nyxar searches with another provider you have connected: ChatGPT, Claude, OpenAI or OpenRouter. If there is none, put a free [Exa key](https://dashboard.exa.ai/mcp-key) into the `EXA_API_KEY` variable.

## Keys

Any shortcut below with `ctrl`, `alt` or `f1`–`f12`, except `ctrl+v`, `ctrl+c` and `ctrl+j`, can be changed in `/keys`.

| Key | Action |
|---|---|
| `enter` | send; while nyxar works, the message joins the queue |
| `shift+enter`, `alt+enter`, `ctrl+j`, `\` then `enter` | new line |
| `ctrl+v` | paste; long text folds, pasting it again unfolds it |
| `ctrl+v` or `alt+v` | attach an image from the clipboard |
| `f4` | hold and speak |
| `alt+s` | take a screenshot and attach it |
| `alt+c` | copy the last answer |
| `ctrl+z`, `ctrl+y` | undo and redo an edit in the prompt |
| `shift+tab` | mode: ask → auto-edit → auto-accept → plan |
| `esc` | close the command box, interrupt; on an empty prompt, go back (`/rewind`) |
| `ctrl+r` | search the input history |
| `ctrl+o` | expand diffs, output, pastes and thinking |
| `ctrl+t` | task list |
| `/btw`, `tab` | open the side chat; switch between the chats |
| `@path` | attach a file or an image |
| `!command` | run in the shell; the output goes into the next request |
| wheel, `pgup`, `pgdn` | scroll the conversation |
| drag with the mouse | select text and copy it |
| double, triple click | copy a word, a paragraph |
| `f1`, `f2` | help and settings |
| `f3` | count the price of the chat again |

Selected text lands in the clipboard as soon as you release the button: no indents, borders or line numbers, and lines wrapped to fit the window are joined back together. Drag to the top edge of the chat or below the bottom one and it scrolls. `ctrl+c` copies the selection again, `esc` clears it. Hold `shift` to select anything with the terminal itself; to hand the mouse over to the terminal for good, use "Mouse" in `f2`.

## Commands

`/login` `/model` `/team` `/agents` `/effort` `/ultracode` `/mode` `/plan` `/resume` `/new` `/fork` `/rewind` `/compact` `/context` `/btw` `/compare` `/cost` `/recount` `/usage` `/todos` `/diff` `/commit` `/init` `/title` `/export` `/mcp` `/permissions` `/profile` `/theme` `/lang` `/doctor` `/settings` `/paste` `/screenshot` `/voice` `/keys` `/copy` `/update` `/yux` `/clear` `/quit`

The first letters are enough to choose: `/effort hi`, `/mode pl`, `/model qw`. On their own, `/effort`, `/mode`, `/lang` and `/profile` show a list. The chosen model stays in every chat and after a restart.

`f3` or `/recount` counts the price of the chat again with the prices set in `f2`. Chats from before 0.9.2 have no record of how much input came from the cache: nyxar takes the share from your newer chats with the same model, and `/recount 90` sets it by hand, in percent. `/recount back` returns the cost as it was recorded.

Every model can have its own context size. `/context` shows how much the current model holds, where that number comes from and how much is taken. `/context 200k` sets it, `/context qwen3 32k` sets it for another model, `/context auto` goes back. In the list of models, `ctrl+k` does the same for the selected one. A setting counts for every model whose name starts like that; the longest match wins.

At 85% of the context nyxar compacts the conversation, also in the middle of a task, and goes on with it. Without a setting it takes the size from the provider. Ollama and LM Studio tell nyxar how much they have really given the model, and the smaller number counts. Ollama often gives little: raise it with its own setting, `OLLAMA_CONTEXT_LENGTH=64000 ollama serve`.

The answer to a command and the output of `!command` appear in a box above the prompt and stay in sight while nyxar writes. `esc` or the next command closes it; scroll long output with the wheel or `pgup`, `pgdn`.

Your own commands are Markdown files in `.nyxar/commands/name.md` (in the project) or in the `commands/` folder of the config directory. `$ARGUMENTS` is replaced with the text after the command.

## Configuration

Most things are in the `f2` menu. The rest is in a file: "Config file" in the same menu opens it, and `nyxar config` shows its path. Saved changes apply at once; only MCP servers need a restart. An example:

```toml
provider = "anthropic"
model = "claude-opus-5-5"
effort = "high"                # low | medium | high | xhigh | max | ultracode
permission_mode = "ask"        # ask | auto | plan | bypass
language = "en"                # en, ru or it
palette = "traffic"            # traffic | neon | acid | amber | classic | soft
budget_usd = 5.0
temperature = 0.7              # from 0 to 2; Claude does not accept it
allow_commands = ["cargo test", "git status"]
allow_folders = ["../shared"]   # folders outside the project that need no question
fallback_provider = "openrouter"
fallback_model = "anthropic/claude-sonnet-5-5"
small_model = "claude-haiku-5-5"   # for session titles
team = ["openai/gpt-5.1", "openrouter/google/gemini-2.5-pro"]   # who helps with /team
mouse = true                   # wheel scrolling and text selection
paste_lines = 5                # longer pastes fold; 0 means never
check_updates = true           # look for new versions
pet = true                     # Yux the bat next to the prompt
voice = true                   # voice input
voice_language = "uk"          # speech language; without it, same as the interface

[keys]                         # your own shortcuts; /keys shows all the names
voice = "ctrl+space"

[context_windows]              # context size of a model; also /context
qwen3 = 32768                  # start of the model name = tokens

[max_tokens]                   # the longest answer; without it, what the provider allows
qwen3 = 8192

[prices]                       # dollars per million tokens: [input, output]
"deepseek/deepseek-chat" = [0.27, 1.10]

[cache_prices]                 # the same for input from the provider's cache
"deepseek/deepseek-chat" = 0.07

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

In a team every model spends its own tokens, so a `/team` task costs more than a normal one. `budget_usd` counts the spending of all of them together. The team shares its permissions: the mode is the same, and each question shows which model is asking.

nyxar asks GitHub about new versions at startup and then once an hour. The request holds nothing but nyxar's own version, and nothing is installed without `/update`. Turn the check off in `f2`.

A command from `allow_commands` runs without a question only if it stands alone: with `&`, `|`, `;`, brackets, redirection or a line break nyxar still asks. There is no sandbox: an approved command runs with your rights and sees the same files as you do. In bypass mode (auto-accept) there are no questions at all.

The `NYXAR_HOME` variable sets the folder that holds both the config and the sessions.

nyxar takes project instructions from `NYXAR.md` or `AGENTS.md` (on the way from the repository root to the current folder) and from the global `NYXAR.md` in the config directory.

## Star history

<a href="https://star-history.com/#nyxar-project/nyxar&Date">
  <img src="https://api.star-history.com/svg?repos=nyxar-project/nyxar&type=Date&theme=dark" alt="Star history" width="600">
</a>

## Contributing

Bugs and ideas go to [Issues](https://github.com/nyxar-project/nyxar/issues). [CONTRIBUTING.md](CONTRIBUTING.md) explains how to build nyxar and send changes (in Russian). Report vulnerabilities as described in [SECURITY.md](SECURITY.md).

## License

All rights reserved; the terms are in [LICENSE](LICENSE). In short: nyxar is free, and you may read, build and change the code for yourself, fork it on GitHub and send pull requests. You may not move the code into other projects, sell it or pass it off as your own without written permission. Versions up to and including 0.4.1 were released under MIT. Third-party code inside nyxar and its licenses are listed in [THIRD-PARTY.md](THIRD-PARTY.md).
