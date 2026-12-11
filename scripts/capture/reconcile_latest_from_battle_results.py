"""Reconcile stale unit level/base stats in latest.json from battle results.

Only scalar unit progression fields are merged. Current runes, artifacts, relics,
ownership, inventory, and all unrelated account data are preserved.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import shutil
import sys
from pathlib import Path

if __package__ in (None, ""):
    sys.path.insert(0, str(Path(__file__).resolve().parents[2]))

from legacy.paths import resolve_legacy_dirs

DEFAULT_LATEST = resolve_legacy_dirs()[0] / "latest.json"
SCALAR_FIELDS = (
    "unit_level",
    "class",
    "con",
    "atk",
    "def",
    "spd",
    "critical_rate",
    "critical_damage",
    "resist",
    "accuracy",
    "skills",
    "awakening_info",
)


def reconcile_unit_scalars(latest: dict, captured_units: list[dict]) -> list[dict]:
    units = latest.get("unit_list")
    if not isinstance(units, list):
        return []
    by_id = {unit.get("unit_id"): unit for unit in units if isinstance(unit, dict)}
    changes: list[dict] = []
    for captured in captured_units:
        if not isinstance(captured, dict):
            continue
        unit_id = captured.get("unit_id")
        if not isinstance(unit_id, int):
            continue
        current = by_id.get(unit_id)
        if current is None:
            continue
        try:
            captured_level = int(captured.get("unit_level") or 0)
            current_level = int(current.get("unit_level") or 0)
        except (TypeError, ValueError):
            continue
        if captured_level < current_level:
            continue
        changed_fields = [
            field
            for field in SCALAR_FIELDS
            if field in captured and captured[field] != current.get(field)
        ]
        for field in changed_fields:
            current[field] = captured[field]
        if changed_fields:
            changes.append({"unit_id": unit_id, "fields": changed_fields})
    return changes


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--capture", type=Path, required=True, help="Battle capture JSONL file")
    parser.add_argument("--latest", type=Path, default=DEFAULT_LATEST)
    parser.add_argument("--dry-run", action="store_true")
    args = parser.parse_args()

    before_hash = hashlib.sha256(args.latest.read_bytes()).hexdigest()
    latest = json.loads(args.latest.read_text(encoding="utf-8"))
    captured_units: list[dict] = []
    result_count = 0
    for line in args.capture.read_text(encoding="utf-8").splitlines():
        if not line.strip():
            continue
        item = json.loads(line)
        if item.get("command") != "BattleDungeonResult_V2":
            continue
        result_count += 1
        captured_units.extend(item.get("response", {}).get("unit_list") or [])

    changes = reconcile_unit_scalars(latest, captured_units)
    print(json.dumps({"result_count": result_count, "changes": changes}, ensure_ascii=False, indent=2))
    if args.dry_run or not changes:
        return

    backup = args.latest.with_name(args.latest.name + ".bak")
    shutil.copy2(args.latest, backup)
    temp = args.latest.with_name(args.latest.name + ".tmp")
    temp.write_text(json.dumps(latest, ensure_ascii=False, indent=2), encoding="utf-8")
    temp.replace(args.latest)
    after_hash = hashlib.sha256(args.latest.read_bytes()).hexdigest()
    print(f"updated {args.latest}")
    print(f"backup {backup}")
    print(f"sha256 {before_hash} -> {after_hash}")


if __name__ == "__main__":
    main()
