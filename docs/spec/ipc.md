# Way of Exile IPC and Data Contract

Single source of truth for types shared across `crates/wayofexile-core`, `app/src/`, and `app/ui/`. All JSON payloads over Tauri IPC use `camelCase` field names unless noted as raw file schemas.

## On-disk layout (`<data>` directory)

Isolated under `WAYOFEXILE_HOME` when set, next to the exe when portable (`settings.json` beside exe), otherwise `%APPDATA%\com.wayofexile.desktop\settings.json` and `Documents\Way of Exile\out\`.

Each actor owns its own file (no mixed writes):

- `settings.json`: `Settings` (game dir, docs dir, pob2 dir, data dir, watch on/off, clipboard grading on/off, update track, window placement, `upload` config).
- `tail-state.json`: `TailState` (`logPath`, `byteOffset`, `fileLen`, `lastLineTs`, `lastLineText`).
- `journal.jsonl`: Append-only newline-delimited `LogEvent` records (privacy-clean: never stores global/trade/whisper/guild/party chat or server IPs).
- `vetting.jsonl`: Append-only `VettingEntry` records (matched gameplay signal categories + unmatched `: ` system lines for beta testing on new patches; chat channels and instance server lines are excluded).
- `progress.json`: `ProgressState` (`selectedBuildId`, `pinnedCharacter`, `tickedStepIds`, `atlasCounts`, `manualLevelOverride`, `recentKeys`).
- `overlay.json`: `OverlayConfig` (`visible`, `editMode`, `opacity`, `snapGrid`, `widgets` map of `id -> { enabled, x, y, width }`).
- `art/`: Cached official PoE2 icons (`ggg/` skilltree sprites and signed URL index, `items/` cached `web.poecdn.com` PNGs) plus optional local overrides. Dark-masked zone banners live in `app/ui/art/zones/`.

## Game data (`GameData` embedded in `wayofexile-core`)

`get_game_data() -> GameDataView` returns:
- `patch: string`
- `xp: number[]` (100 entries, index 0 = level 1 cumulative XP)
- `towns: Record<string, string>`
- `hideout: string`
- `atlasFrom: number` (65)
- `atlas: { id, name, notables }[]`
- `parts: { name, note, from, to, artKey? }[]`
- `stops: { id, kind, name, level, group, artKey?, waypoint, reward?, boss?, trial, quest: string[] }[]`

## Snapshot (`AppSnapshot`, returned by `app_state` and emitted on `wayofexile:state`)

```json
{
  "settings": {
    "gameDir": "string | null",
    "docsDir": "string | null",
    "pobDir": "string | null",
    "dataDir": "string",
    "watch": true,
    "clipboardGrade": true,
    "fetchOfficialArt": true,
    "track": "beta | release | null",
    "upload": {
      "enabled": false,
      "server": "",
      "groups": { "sessions": true, "areas": true, "levels": true, "deaths": true, "rewards": true, "builds": false }
    }
  },
  "health": {
    "clientLogFound": true,
    "clientLogPath": "string | null",
    "dialogueToChatOn": true,
    "configIniFound": true,
    "buildCount": 2,
    "pobCount": 5,
    "artPackCount": 0,
    "watching": true,
    "lastReadTsMs": 0
  },
  "run": {
    "hasRealEvents": true,
    "patch": "0.5.5h",
    "characterName": "string | null",
    "characterClass": "string | null",
    "level": "number | null",
    "levelSource": "log | manual | unknown",
    "areaId": "G1_12",
    "areaName": "Freythorn",
    "areaLevel": "number | null",
    "areaPart": "string | null",
    "areaArtKey": "string | null",
    "visitedAreas": ["G1_1", "G1_2"],
    "inTown": false,
    "xpPerHour": "number | null",
    "ttlSecs": "number | null",
    "projectedXpInLevel": "number | null",
    "xpNeededInLevel": "number | null",
    "safeRangeMin": "number | null",
    "safeRangeMax": "number | null",
    "xpPenaltyPct": "number | null",
    "sessionSecs": 11040,
    "areaSecs": 185,
    "loadSecs": 34.2,
    "deaths": "number | null",
    "levelTimes": [{ "level": 1, "secs": 420, "deaths": 0, "done": true }],
    "buildLoadedName": "string | null",
    "filterLoadedId": "string | null",
    "filterLoadedOk": true,
    "rewardsEarned": ["+10% Cold Resistance"],
    "allocatedPassiveIds": ["energy_shield15"],
    "recentLog": [{ "ts": "19:04:18", "kind": "area", "text": "Generating level 11 area \"G1_12\"" }]
  },
  "builds": [
    { "id": "path-hash", "path": "string", "name": "string", "author": "string", "format": "build | pob2", "ascendancy": "string", "skillCount": 11, "itemCount": 13, "passiveCount": 104 }
  ],
  "activeBuild": {
    "id": "string",
    "name": "string",
    "author": "string",
    "format": "build | pob2",
    "ascendancy": "string",
    "ascendancyArtKey": "string | null",
    "steps": [
      {
        "id": "skill-0",
        "kind": "skill | item | passive",
        "label": "Skill | Weapon1 | Notable | Keystone | Ascendancy",
        "level": 1,
        "title": "string",
        "sub": "string",
        "artKey": "string | null",
        "supports": [{ "name": "string", "artKey": "string | null" }],
        "mods": ["string"],
        "passiveId": "string | null",
        "passiveGraphId": 44871,
        "autoTicked": false
      }
    ]
  },
  "progress": {
    "selectedBuildId": "string | null",
    "pinnedCharacter": "string | null",
    "tickedStepIds": ["string"],
    "atlasCounts": { "Generic": 0 },
    "manualLevelOverride": null,
    "recentKeys": ["string"]
  },
  "overlay": {
    "visible": false,
    "editMode": false,
    "opacity": 92,
    "snapGrid": true,
    "widgets": {
      "where": { "enabled": true, "x": 2, "y": 4 },
      "xp": { "enabled": true, "x": 2, "y": 14 },
      "donow": { "enabled": true, "x": 2, "y": 24 },
      "next": { "enabled": true, "x": 78, "y": 4 },
      "item": { "enabled": true, "x": 76, "y": 16 }
    }
  },
  "lastGradedItem": {
    "name": "string",
    "base": "string",
    "itemClass": "string",
    "rarity": "Normal | Magic | Rare | Unique",
    "itemLevel": 12,
    "slot": "Weapon1",
    "scorePct": 84,
    "verdict": "Upgrade | Sidegrade | Keep | Low match",
    "matchedMods": [{ "target": "string", "actual": "string", "matched": true }]
  },
  "vetting": {
    "signals": [
      { "key": "session_start", "label": "Log file opening", "count": 1, "sample": "string | null" },
      { "key": "patch_version", "label": "Patch version", "count": 1, "sample": "0.5.5h" },
      { "key": "area_entered", "label": "Area generation", "count": 4, "sample": "string | null" },
      { "key": "scene_changed", "label": "Scene name", "count": 4, "sample": "string | null" },
      { "key": "loading_screen", "label": "Loading duration", "count": 4, "sample": "string | null" },
      { "key": "level_up", "label": "Character level-up", "count": 0, "sample": null },
      { "key": "death", "label": "Character slain", "count": 0, "sample": null },
      { "key": "passive_allocated", "label": "Passive allocation", "count": 0, "sample": null },
      { "key": "points_received", "label": "Skill or Atlas points", "count": 0, "sample": null },
      { "key": "reward_received", "label": "Permanent reward", "count": 0, "sample": null },
      { "key": "npc_dialogue", "label": "NPC dialogue", "count": 0, "sample": null },
      { "key": "chat_command", "label": "/played, /deaths, /kills, /whois", "count": 0, "sample": null },
      { "key": "build_loaded", "label": "BuildPlanner load", "count": 1, "sample": "string | null" },
      { "key": "filter_loaded", "label": "Item Filter reload", "count": 1, "sample": "string | null" },
      { "key": "window_focus", "label": "Window focus", "count": 2, "sample": "string | null" }
    ],
    "unmatchedSystemLines": [{ "ts": "19:04:18", "text": "string" }]
  },
  "updater": {
    "version": "0.0.0-dev",
    "isDev": true,
    "track": "beta",
    "checking": false,
    "installing": false,
    "offerVersion": null,
    "offerNotes": "",
    "latestFeedVersion": null,
    "error": null
  }
}
```

## Tauri Commands

- `get_game_data() -> GameDataView`
- `app_state() -> AppSnapshot`
- `discover_paths() -> DiscoveredPaths`
- `set_settings(patch: SettingsPatch) -> AppSnapshot`
- `ingest_now() -> AppSnapshot`
- `select_build(build_id: String) -> AppSnapshot`
- `tick_step(step_id: String, on: bool) -> AppSnapshot`
- `tick_all_due() -> AppSnapshot`
- `set_atlas(tree_id: String, delta: i32) -> AppSnapshot`
- `set_manual_level(level: Option<u8>) -> AppSnapshot`
- `set_pinned_character(name: Option<String>) -> AppSnapshot`
- `reset_progress() -> AppSnapshot`
- `grade_item_text(raw: String) -> Option<ItemGrade>`
- `grade_clipboard() -> Option<ItemGrade>`
- `set_overlay_config(config: OverlayConfig) -> OverlayConfig`
- `set_overlay_visible(visible: bool) -> OverlayConfig`
- `set_overlay_edit_mode(edit_mode: bool) -> OverlayConfig`
- `export_vetting_report() -> String` (writes sanitized report JSON into `<data>/vetting-report.json` and returns path)
- `read_local_art(key: String) -> Option<String>` (returns base64 data URL for validated filename in `<data>/art/` or `<data>/art/items/`)
- `resolve_art(key: String, passive_graph_id: Option<u32>, title: Option<String>, ascendancy: Option<String>) -> Option<ArtAsset>` (returns `{ kind: "dataUrl", url }` or `{ kind: "sprite", sheet, x, y, w, h }`)
- `read_art_sheet(sheet: String) -> Option<String>` (returns base64 data URL for cached GGG WebP sprite sheet under `<data>/art/ggg/`)
- `update_info() -> UpdaterStatus`
- `update_check() -> UpdaterStatus`
- `update_set_track(track: String) -> UpdaterStatus`
- `update_install() -> Result<(), String>`
- `runtime_stats() -> RuntimeStats` (`cpuPercent` core-normalized 0..100, `residentBytes`, `virtualBytes`, `threads`, `uptimeSecs`, `readBytes`, `writeBytes` summed across the host and WebView2 descendant process tree)

## Tauri Events

- `wayofexile:state`: emits `AppSnapshot` whenever live tailing, settings, progress, or builds change.
- `wayofexile:overlay`: emits `OverlayConfig` whenever overlay settings or edit mode change.
- `wayofexile:item-graded`: emits `ItemGrade` whenever clipboard grading parses a valid PoE2 item.
- `wayofexile:updater`: emits `UpdaterStatus` whenever update check/install status changes.
- `wayofexile:art-ready`: emits `{ kind: "tree" | "item", key?: String }` whenever cached official GGG sprite sheets or `web.poecdn.com` icons finish downloading.
