# tinyasr

On-device speech recognition from https://github.com/dkaraush/tinyasr, commit
c2e03f2644 (December 29, 2026), Apache License 2.0, see [LICENSE](LICENSE).

The Rust sources are unchanged. `Cargo.toml` leaves out the static library.
The models are not a part of nyxar: it downloads them when voice input is
switched on.
