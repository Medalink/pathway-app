# Way of Exile

Desktop companion, configurable overlay, and CLI for Path of Exile 2 (`wayofexile.com`).

Way of Exile reads only the files Path of Exile 2 writes for players: `logs/Client.txt`, `BuildPlanner/*.build`, local `Path of Building (PoE2)/Builds/*.xml` files, `poe2_production_Config.ini`, and native `Ctrl+C` item text on the clipboard. It never reads game memory, never injects into the game process, never automates inputs, and never reads game bundle files at runtime.

Not affiliated with or endorsed by Grinding Gear Games.

## Components

- `crates/wayofexile-core`: event model, strict `Client.txt` parser (filtering player chat and server IPs), incremental non-locking log tailer, `.build` and PoB2 `.xml` build resolver, `Ctrl+C` item grader, append-only local session journal, and opt-in website upload configuration.
- `crates/wayofexile`: headless `wayofexile` CLI (`version`, `scan`, `status`, `parse-item`, `export-vetting`).
- `app/`: Tauri 2 Windows app (`wayofexile-app.exe`) with Signal Design UI, level-ruler Journey timeline, transparent click-through overlay window with Edit Mode, live vetting log, and `fleet-updater` self-updates on Release and Beta tracks.

## Build and checks

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo deny --all-features check bans licenses sources
cargo machete
node tools/deps-age.mjs
node e2e/run.mjs
```

## Releases

See [docs/RELEASING.md](docs/RELEASING.md). Versions come from tags (`v0.0.1-beta`, `v0.0.1`); `0.0.0-dev` in manifests is a dev placeholder.
