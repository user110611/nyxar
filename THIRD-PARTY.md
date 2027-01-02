# Third-party software

nyxar contains the source code of [TinyASR](https://github.com/dkaraush/tinyasr) by Dmytro Karaush, which recognizes speech for voice input. It is licensed under the Apache License 2.0; the text is in [vendor/tinyasr/LICENSE](https://github.com/nyxar-project/nyxar/blob/main/vendor/tinyasr/LICENSE) and at https://www.apache.org/licenses/LICENSE-2.0.

The speech models are not a part of nyxar. When voice input is switched on for a language, nyxar downloads them from https://huggingface.co/TelegramMessenger/TinyASR:

- the TinyASR models, Apache License 2.0;
- [Silero VAD](https://github.com/snakers4/silero-vad), MIT License.

The Rust libraries that nyxar is built with are listed in `Cargo.toml` and `Cargo.lock`, each under its own license.
