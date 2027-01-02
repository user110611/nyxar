# Contributing

Спасибо, что хотите помочь. / Thanks for helping.

## Сборка

```sh
git clone https://github.com/nyxar-project/nyxar
cd nyxar
cargo build
cargo test
cargo run -p nyxar
```

Нужен свежий stable Rust (https://rustup.rs).

## Устройство

| Crate | Что внутри |
|---|---|
| `nyxar` | интерфейс (ratatui), команды, CLI-флаги |
| `nyxar-core` | агентный цикл, инструменты, права, diff, контрольные точки |
| `nyxar-providers` | Anthropic SDK и OpenAI-совместимые API |
| `nyxar-store` | сессии и история в SQLite |
| `nyxar-config` | конфиг, пресеты провайдеров, ключи в системном хранилище |
| `nyxar-mcp` | клиент MCP через stdio |

## Pull request

1. Одна тема на один PR.
2. `cargo test` и `cargo clippy` проходят.
3. Если меняется интерфейс, обновите скриншоты: `NYXAR_SCREENSHOTS=1 cargo test -p nyxar screenshots`.
4. Опишите, что изменилось и как это проверить.
5. Отправляя pull request, вы соглашаетесь с условиями из [LICENSE](LICENSE): автор nyxar может использовать ваше изменение как часть проекта.
