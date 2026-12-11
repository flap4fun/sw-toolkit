# Architecture

## Source layout

- `sw-desktop/` is the primary Rust desktop application. Its UI is embedded from `sw-desktop/assets/index.html`.
- `assets/` contains tracked shared resources used by both the desktop app and Python tools.
- `legacy/` contains the optional Python exporter, optimizer, and Web UI.
- `scripts/` contains operational utilities grouped by Windows launchers, capture, data generation, and analysis.
- `tests/` mirrors the desktop, legacy, and integration boundaries.
- `docs/` contains tracked documentation only.

## Runtime data

Runtime data is never source code. The desktop app resolves its data root in this order:

1. `SW_TOOLKIT_DATA_DIR`
2. Custom data directory from configuration
3. Portable `runtime/` beside the executable, with legacy `data/` / `portable.flag` fallback
4. `%LOCALAPPDATA%\SW-Toolkit`

The legacy Python tools use `legacy.paths.resolve_legacy_dirs()` and understand the same environment overrides. They default to repository-local `runtime/data`, `runtime/certs`, and `runtime/cache`.

Existing root-level `data/`, `certs/`, and `cache/` directories are retained for compatibility with older portable layouts.

## Data migration

Desktop data-directory migration is intentionally conservative:

1. Validate source and target paths.
2. Reject nested or overlapping roots.
3. Reject non-empty target subdirectories instead of overwriting them.
4. Copy `data/` and `certs/` into a sibling staging directory.
5. Validate copied file sizes and JSON syntax.
6. Commit staged directories to the target.
7. Write configuration.
8. Remove old source directories only for move mode after configuration succeeds.

The rebuildable `cache/` directory is not migrated. If configuration writing fails, committed target directories are rolled back while the source remains intact.

## Shared game data

`assets/game-data/monsters_db.json` is the single tracked monster metadata source. It is embedded into the Rust binary at compile time and read by the legacy Python parser at runtime. `scripts/data/fetch_monsters_db.py` regenerates this file.
