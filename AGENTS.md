# Way of Exile

The desktop companion and CLI for Path of Exile 2 (`wayofexile.com`). This repository is public: keep secrets, tokens, internal host names, IP addresses, personal paths, real character names, and game font files out of every file and commit message.

## Layout

- `crates/wayofexile-core`: log parser, non-locking `Client.txt` tailer, Build Planner (`.build`) and Path of Building 2 (`.xml`) loaders, `Ctrl+C` item grader, local event journal, website sync config contract, and embedded metadata (`data/poe2_data.json`).
- `crates/wayofexile`: headless `wayofexile` CLI (`version`, `scan`, `status`, `parse-item`, `export-vetting`).
- `app/`: Tauri 2 Windows desktop app (`wayofexile-app.exe`), `fleet-updater`, Win32 file watcher, transparent click-through overlay window, and clipboard item grader.
- `app/ui/`: static Signal Design frontend (`signal-design` MIT dist + `app.css`, `app.js`, `overlay.html`, `overlay.js`).
- `e2e/`: end-to-end checks driving the real `wayofexile` CLI and, on Windows, the real `wayofexile-app.exe` on a hidden desktop (`e2e/hidden-desktop.ps1`), plus `e2e/art-drift.mjs` for live GGG schema drift checks.
- `docs/spec/ipc.md`: IPC command and event contract shared by Rust and the UI.
- `tools/overlay-lab/`: browser lab for designing the overlay (`node tools/overlay-lab/serve.mjs`, then open `http://127.0.0.1:5178/`). It serves `app/ui/` unchanged, stands in for Tauri with snapshots the built CLI makes from the e2e fixture (`e2e/fixture.mjs`), replays level-up, campaign bonus, town and toast moments, and reloads on every `app/ui` edit.

## Rules

- Land every change with `ship`. Open no pull request and never hand-push to `main`.
- No unit, component, or feature tests. Verify with `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings`, `cargo deny --all-features check bans licenses sources`, `cargo machete`, `node tools/deps-age.mjs`, and `node e2e/run.mjs`.
- Way of Exile never reads game memory, never injects into the game process, and never automates input. At runtime it reads only `Client.txt`, Build Planner `.build` files, local Path of Building 2 `.xml` files, `poe2_production_Config.ini`, and native `Ctrl+C` clipboard item text.
- Dark-masked zone banners live in `app/ui/art/zones/` (owner-approved). Passive tree art (passive and ascendancy icons, frames, connectors, mastery effects, class illustrations) is extracted from the game files at full resolution and committed in `app/ui/art/tree/` with the matching official tree data; the extraction tooling lives outside this repository. Skill, support, and item icons are fetched on demand from official GGG sources (`pathofexile.com/api/trade2`, `web.poecdn.com`) and cached under `<data>/art/`.
- Run e2e checks only against synthetic folders in a temp directory (`WAYOFEXILE_HOME`), never against a real game install or user profile. Any desktop window under test runs on an isolated Windows desktop via `e2e/hidden-desktop.ps1`.
- Keep all workspace lints strict in `Cargo.toml`. Fix lints instead of silencing them.
- Versions come from tags only (`v0.0.1-beta`, `v0.0.1`). `0.0.0-dev` in committed manifests is a placeholder that never offers updates.
- Way of Exile is not affiliated with or endorsed by Grinding Gear Games.
