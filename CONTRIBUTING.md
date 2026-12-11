# Contributing to CMBCore Downloader

Thanks for helping. Issues and pull requests are welcome in English or Vietnamese.

## Reporting bugs

Open an issue with:

- the app version (Help → About) and Windows version;
- the browser and extension version, if the problem involves the extension;
- steps to reproduce, what you expected and what happened;
- relevant lines from the log (Help → View log), with private URLs and cookies removed.

## Development setup

Requirements: stable Rust, Visual Studio 2022 Build Tools (C++ workload), WebView2.

```powershell
cargo test --workspace
cargo build -p cmb-app -p cmb-host
.\target\debug\cmb-app.exe
```

Load `browser-ext` as an unpacked extension to test browser integration (see the README).

## Pull requests

- Keep each pull request focused on one change and describe what it does and how you tested it.
- Run `cargo fmt`, `cargo clippy --workspace` and `cargo test --workspace` before opening it.
- Add or update tests in `crates/cmb-core/tests` when you change download behaviour.
- New user-facing strings: write the Vietnamese source string in the UI or Rust code and add a translation to every file in `crates/cmb-app/ui/locales/` (keep `{0}`, `{1}` and HTML tags). Extension strings go in `browser-ext/_locales/*/messages.json`.
- Do not add support for bypassing DRM or other access controls.

By contributing, you agree that your contributions are licensed under the [MIT License](LICENSE).
