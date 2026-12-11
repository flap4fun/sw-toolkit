"""Read-only file-write monitor for the Summoners War Steam client.

This script never opens the game process, injects code, or writes to monitored
roots. It polls file metadata and optionally copies small changed files to a
separate evidence directory for offline analysis.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import time
from datetime import datetime, timezone, timedelta
from pathlib import Path
from typing import Iterable

LOCALAPPDATA = Path(os.environ.get("LOCALAPPDATA", str(Path.home() / "AppData" / "Local")))
PROGRAM_FILES_X86 = Path(os.environ.get("ProgramFiles(x86)", r"C:\Program Files (x86)"))
DEFAULT_ROOTS = [
    LOCALAPPDATA / "SummonersWarSteam",
    PROGRAM_FILES_X86 / "Steam" / "steamapps" / "common" / "Summoners War" / "cache",
]
DEFAULT_NONRECURSIVE_ROOTS = [
    PROGRAM_FILES_X86 / "Steam" / "steamapps" / "common" / "Summoners War",
]
SNAPSHOT_SUFFIXES = {".dat", ".log", ".conf", ".ini", ".txt", ".json", ".jsonl"}
SNAPSHOT_NAME_PREFIXES = ("bac_log", "BATTLESORT", "battle", "Battle")


def iter_files(root: Path, recursive: bool) -> Iterable[Path]:
    try:
        if recursive:
            yield from (p for p in root.rglob("*") if p.is_file())
        else:
            yield from (p for p in root.iterdir() if p.is_file())
    except (FileNotFoundError, PermissionError, OSError):
        return


def stat_signature(path: Path) -> tuple[int, int] | None:
    try:
        st = path.stat()
        return st.st_size, st.st_mtime_ns
    except (FileNotFoundError, PermissionError, OSError):
        return None


def sha256_file(path: Path) -> str | None:
    try:
        h = hashlib.sha256()
        with path.open("rb") as f:
            for chunk in iter(lambda: f.read(1024 * 1024), b""):
                h.update(chunk)
        return h.hexdigest()
    except (FileNotFoundError, PermissionError, OSError):
        return None


def should_snapshot(path: Path, size: int) -> bool:
    if size > 5 * 1024 * 1024:
        return False
    return path.suffix.lower() in SNAPSHOT_SUFFIXES or path.name.startswith(SNAPSHOT_NAME_PREFIXES)


def now_iso() -> str:
    return datetime.now(tz=timezone(timedelta(hours=8))).isoformat()


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--root", action="append", type=Path, default=[], help="Recursive watch root; repeatable")
    parser.add_argument("--nonrecursive-root", action="append", type=Path, default=[], help="Top-level-only watch root; repeatable")
    parser.add_argument("--output-dir", type=Path, default=None)
    parser.add_argument("--duration", type=float, default=1800, help="Maximum seconds to run")
    parser.add_argument("--interval", type=float, default=0.05, help="Polling interval in seconds")
    parser.add_argument("--stop-file", type=Path, default=None, help="Stop when this file exists")
    args = parser.parse_args()

    roots = args.root or DEFAULT_ROOTS
    nonrecursive_roots = args.nonrecursive_root or DEFAULT_NONRECURSIVE_ROOTS
    stamp_dt = datetime.now(tz=timezone(timedelta(hours=8)))
    stamp = stamp_dt.strftime("%Y-%m-%d_%H-%M-%S") + f".{stamp_dt.microsecond // 1000:03d}"
    output_dir = args.output_dir or Path(os.environ.get("TMPDIR", str(Path.home() / "AppData" / "Local" / "Temp"))) / f"sw-file-watch-{stamp}"
    snapshots_dir = output_dir / "snapshots"
    snapshots_dir.mkdir(parents=True, exist_ok=True)
    events_path = output_dir / "events.jsonl"
    manifest_path = output_dir / "manifest.json"

    specs = [(p, True) for p in roots] + [(p, False) for p in nonrecursive_roots]
    baseline: dict[str, tuple[int, int] | None] = {}
    for root, recursive in specs:
        for path in iter_files(root, recursive):
            baseline[str(path)] = stat_signature(path)

    manifest = {
        "started_at": now_iso(),
        "roots": [{"path": str(p), "recursive": r} for p, r in specs],
        "baseline_file_count": len(baseline),
        "interval_seconds": args.interval,
        "duration_seconds": args.duration,
        "stop_file": str(args.stop_file) if args.stop_file else None,
        "output_dir": str(output_dir),
    }
    manifest_path.write_text(json.dumps(manifest, ensure_ascii=False, indent=2), encoding="utf-8")
    print(json.dumps({"event": "monitor_started", **manifest}, ensure_ascii=False), flush=True)

    start = time.monotonic()
    sequence = 0
    event_count = 0
    with events_path.open("w", encoding="utf-8") as event_file:
        while True:
            if args.stop_file and args.stop_file.exists():
                break
            if time.monotonic() - start >= args.duration:
                break

            current: dict[str, tuple[int, int] | None] = {}
            for root, recursive in specs:
                for path in iter_files(root, recursive):
                    current[str(path)] = stat_signature(path)

            for path_text in sorted(set(baseline) | set(current)):
                old = baseline.get(path_text)
                new = current.get(path_text)
                if old == new:
                    continue
                path = Path(path_text)
                action = "created" if old is None else "deleted" if new is None else "modified"
                size = new[0] if new else 0
                digest = sha256_file(path) if new and should_snapshot(path, size) else None
                snapshot = None
                if digest and new:
                    sequence += 1
                    snapshot = snapshots_dir / f"{sequence:04d}_{path.name}"
                    try:
                        snapshot.write_bytes(path.read_bytes())
                    except (FileNotFoundError, PermissionError, OSError):
                        snapshot = None
                record = {
                    "ts": now_iso(),
                    "action": action,
                    "path": path_text,
                    "old_size": old[0] if old else None,
                    "new_size": size,
                    "old_mtime_ns": old[1] if old else None,
                    "new_mtime_ns": new[1] if new else None,
                    "sha256": digest,
                    "snapshot": str(snapshot) if snapshot else None,
                }
                event_file.write(json.dumps(record, ensure_ascii=False) + "\n")
                event_file.flush()
                event_count += 1
                print(json.dumps({"event": "file_change", **record}, ensure_ascii=False), flush=True)

            baseline = current
            time.sleep(max(0.01, args.interval))

    summary = {
        "event": "monitor_stopped",
        "stopped_at": now_iso(),
        "elapsed_seconds": round(time.monotonic() - start, 3),
        "event_count": event_count,
        "events_file": str(events_path),
        "manifest_file": str(manifest_path),
        "snapshots_dir": str(snapshots_dir),
    }
    manifest["finished_at"] = summary["stopped_at"]
    manifest["event_count"] = event_count
    manifest_path.write_text(json.dumps(manifest, ensure_ascii=False, indent=2), encoding="utf-8")
    print(json.dumps(summary, ensure_ascii=False), flush=True)


if __name__ == "__main__":
    main()
