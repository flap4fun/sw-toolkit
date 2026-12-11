# SW-Toolkit

A local-first companion for the **Steam version of Summoners War**. SW-Toolkit captures game traffic through a passive HTTPS proxy, keeps an on-disk account snapshot in sync, and helps you inspect monsters, runes, and artifacts. It also includes a Rust single-monster rune optimizer and manual dungeon loadout management.

The desktop app is the primary interface. An earlier Python/FastAPI rune optimizer remains available as an optional legacy tool.

> **Not affiliated with Com2uS or Supercent.** This is an unofficial, local-use utility. Use it in accordance with the game's terms and at your own risk. It does not modify game files or automate gameplay.

## Features

### Capture and account data

- **Passive HTTPS capture** for supported Com2uS gateway hosts. The proxy does not read process memory, inject DLLs, or modify game files.
- **Live incremental sync** for monster changes, summons and storage movement, rune and artifact upgrades/sales/equipment/drops, summoning circle data, and mana changes.
- **Manual snapshot refresh** to write the current in-memory account to disk and reload the interface.
- **Local JSON account management** with import, load, search, rename, and delete. Files are validated before appearing in the account list, and the active `latest.json` snapshot is protected from rename or deletion.
- **Portable or custom data directories**, with optional copy/move migration between locations.

### Codex, runes, and artifacts

- **Monster codex** with search and filters for element, native/current stars, awakening, second awakening eligibility, ownership, and role.
- Monster details include base stats, current stats, skills, and equipped runes, artifacts, and relics.
- **Rune inventory** covering storage and equipped runes, with filters for slot, set, stars, main/substats, normal/ancient, efficiency, and equipment status. Sorting and pagination make large inventories easier to browse.
- Read-only views of the exported account; the app does not equip, sell, or upgrade items in-game.

### Optimization and planning

- **Single-monster rune optimizer** powered by a Rust solver.
- Objectives for attack damage, speed-based damage, HP-based damage, defense-based damage, EHP, maximum speed, and average efficiency.
- Constraints for required sets, slot 2/4/6 main stats, minimum stats, and per-slot search depth.
- Options to simulate `+15` main stats, include equipped runes, and avoid locked runes.
- Accounts for current artifact/relic main stats and decoded relic unique effects.
- **Manual dungeon loadouts** with a dungeon, team, leader, runes, artifacts, relics, and notes. Selecting a monster preloads its current equipment for manual adjustment.
- Loadout validation checks team membership, rune slots, duplicate equipment, and account ownership. Plans can be created, copied, deleted, searched, and filtered by dungeon.

### Battle capture

- **Capture next battle** or **continuous capture** while the proxy is running.
- Decrypted `Battle` requests and responses are saved under `data/battle_captures/` for offline review.
- Battle capture is a recorder, not a combat simulator or damage predictor.

## Windows quick start

### Requirements

- Windows 10 or 11 (64-bit)
- Microsoft Edge WebView2 Runtime
- Administrator access for certificate installation, hosts changes, and capture listeners
- For source builds: [Rust stable](https://www.rust-lang.org/tools/install) (via Rustup)

### Run the desktop app

1. Build the desktop app (or use a trusted local build):

   ```powershell
   cargo build --release --manifest-path sw-desktop/Cargo.toml
   ```

   The executable is written to `sw-desktop/target/release/sw-desktop.exe`.

2. Run `sw-desktop\target\release\sw-desktop.exe`. Accept the Windows elevation prompt when requested; capture requires administrator privileges.
3. In the capture section, install the local root certificate and start the Steam capture proxy. Review the built-in diagnostics if port 443, hosts entries, or DNS forwarding look wrong.
4. Launch the Steam version of Summoners War and log in. The app imports the account snapshot and applies live updates.
5. Open the battle capture section and choose **Capture next battle** or **Continuous capture** when you need battle logs.
6. Stop capture before exiting. Stopping the proxy or closing the app restores the managed hosts entries. If the app exited unexpectedly, use **Clean hosts** to remove leftover `qpyou.cn` redirects.

The repository also includes elevated Windows helper launchers under [`scripts/windows/`](scripts/windows/) for the legacy Python capture tools. The desktop app provides the recommended, integrated workflow.

### If capture does not connect

- Close other tools using port 443, such as IIS, SWEX, or another proxy.
- If your proxy/VPN uses **TUN or Fake-IP**, game domains may resolve to `198.18.x.x` addresses and bypass local hosts entries. Disable TUN mode or route `*.qpyou.cn` directly and exclude it from Fake-IP.
- Run the desktop diagnostics to check the certificate, hosts entries, and DNS configuration.
- The capture flow currently targets the Steam/Com2uS gateway. Other game versions, regions, or future protocol changes may require updates.

## Data directories

The desktop app resolves its working directory in this order:

| Mode | Location |
| --- | --- |
| Environment override | `SW_TOOLKIT_DATA_DIR` |
| Custom | The absolute path configured in the desktop app's data directory settings |
| Portable | `runtime\` beside the executable when present; legacy `data\` or `portable.flag` layouts remain supported |
| Installed (default) | `%LOCALAPPDATA%\SW-Toolkit\` |

Within the working directory:

| Path | Contents |
| --- | --- |
| `data/latest.json` | Latest account snapshot |
| `data/*.json` | Imported or named account snapshots |
| `data/dungeon_plans.json` | Manual dungeon loadouts |
| `data/dungeon_plans.json.bak` | Backup created before overwriting or deleting plans |
| `data/battle_captures/` | Captured battle request/response logs |
| `certs/` | Generated local CA and leaf certificates, including private keys |
| `cache/icons/` | Cached monster icons |
| `sw-toolkit.config.json` | Portable-mode configuration (only in portable mode) |

Installed-mode configuration is stored at `%APPDATA%\SW-Toolkit\config.json`. A custom directory can be copied or moved while capture is stopped; restart the app after changing it. Data-directory migration is staged and validated before commit, does not overwrite non-empty targets, and skips the rebuildable icon cache.

Shared tracked reference data lives under [`assets/`](assets/), separate from runtime account data. The legacy Python tools default to the repository-local `runtime/` directory and accept the same `SW_TOOLKIT_DATA_DIR` override.

Account snapshots and battle captures may contain sensitive game-account data. Keep backups private and do not publish them. The repository ignores local data, certificates, caches, executables, and environment files.

## Legacy Web optimizer

The earlier Web optimizer is still available under [`legacy/web/`](legacy/web/) and [`legacy/optimizer/`](legacy/optimizer/). It supports single-monster optimization, multi-monster joint optimization without rune conflicts, and a built-in demo account. It does **not** include capture, live sync, the codex, rune management, or dungeon loadouts.

To run it on Windows:

```powershell
python -m venv .venv
.venv\Scripts\python.exe -m pip install -r requirements.txt
.venv\Scripts\python.exe -m uvicorn legacy.web.server:app --host 127.0.0.1 --port 18765
```

Open <http://127.0.0.1:18765>. Alternatively, run [`scripts/windows/3_start_optimizer.bat`](scripts/windows/3_start_optimizer.bat), which opens the browser and starts the server using `.venv` when available. Python 3.10 or newer is required.

## Development

### Desktop

```powershell
cargo build --manifest-path sw-desktop/Cargo.toml
cargo test --manifest-path sw-desktop/Cargo.toml
cargo run --manifest-path sw-desktop/Cargo.toml
```

The desktop UI is embedded in the executable from [`sw-desktop/assets/index.html`](sw-desktop/assets/index.html). Shared game data is embedded from [`assets/game-data/monsters_db.json`](assets/game-data/monsters_db.json). The embedded local API binds to an ephemeral loopback port, validates Host/Origin headers, and requires a per-launch token for account and control endpoints. See [`docs/architecture.md`](docs/architecture.md) for directory boundaries and data migration behavior.

### Python tools and tests

```powershell
python -m venv .venv
.venv\Scripts\python.exe -m pip install -r requirements.txt
.venv\Scripts\python.exe -m unittest discover -s tests -p "test_*.py" -v
node tests/desktop/test_desktop_i18n.js
.venv\Scripts\python.exe tests/integration/verify_all.py
```

The unit suite covers decryption, optimizer behavior, reconciliation, Web security, and desktop UI regressions. `tests/integration/verify_all.py` is an end-to-end verification script that also generates local test certificates in the configured runtime directory.

### Offline helper scripts

[`scripts/`](scripts/) contains optional utilities grouped by purpose: `windows/` for elevated launchers, `capture/` for monitoring and log decryption, `data/` for shared game-data generation, and `analysis/` for offline battle-artifact analysis. These tools do not automate gameplay.

## Project structure

```text
sw-toolkit/
├── sw-desktop/
│   ├── assets/          # Embedded desktop UI
│   └── src/             # Rust desktop app, capture, sync, paths, models, optimizer
├── assets/              # Shared tracked game data and reference resources
│   ├── game-data/
│   └── reference/
├── legacy/              # Optional Python tools
│   ├── exporter/
│   ├── optimizer/
│   └── web/
├── scripts/
│   ├── windows/         # Elevated bat / PowerShell launchers
│   ├── capture/         # Monitoring, decryption, snapshot reconciliation
│   ├── data/            # Shared game-data generation
│   └── analysis/        # Offline battle-artifact analysis
├── tests/
│   ├── desktop/
│   ├── legacy_py/
│   ├── integration/
│   └── fixtures/
├── docs/                # Tracked documentation only
├── runtime/             # Ignored local data, certs, cache, and reports
├── data/                # Ignored legacy local account data
├── certs/               # Ignored legacy generated certificates
├── cache/               # Ignored legacy cached assets
├── README.md
├── LICENSE
└── requirements.txt     # Python dependencies for legacy tools and tests
```

## Security and privacy

- **Trusting the local CA changes your system trust settings.** Only install the certificate generated by this tool on a machine you control. The CA private key is stored unencrypted in `certs/`; protect that directory and never share it.
- **Capture is administrative and intercepts supported game traffic.** Review the scripts before running them with elevation. Stop the proxy when you are finished.
- **Hosts changes are managed automatically.** The app cleans stale `qpyou.cn` entries at startup and restores managed entries on stop/exit. After an abnormal exit, run the cleanup action and verify your hosts file.
- **Local does not mean risk-free.** Exported JSON and battle captures may contain account identifiers and gameplay data. The app protects its loopback API with Host/Origin checks and a launch token, but you should still avoid exposing local services or running untrusted builds with administrator privileges.
- The app fetches missing monster icons from SWARFARM; no cloud account service or telemetry is provided by this project.
- Do not commit account exports, captures, certificates, private keys, or personal configuration. Check [`.gitignore`](.gitignore) before sharing files.

## Roadmap and limitations

- Desktop capture and live sync are Windows-focused and depend on the current Steam/Com2uS protocol.
- The rune and artifact interfaces are read-only snapshots; the app does not perform in-game inventory actions.
- Tower levels are not present in floating-city exports. Enter the actual tower levels manually in the optimizer; those values are stored locally.
- **There is no battle simulator, automated team recommendation, or automatic rune assignment.** Optimization evaluates constraints you choose for one monster; dungeon loadouts are created and edited manually.
- The legacy Web optimizer remains separate from the desktop app and has a narrower feature set.
- No prebuilt release, signed installer, or hosted service is promised by this repository.

## License

Released under the [MIT License](LICENSE). Copyright (c) 2026 flap4fun.
