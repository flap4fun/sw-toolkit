"""Offline analysis of captured battle artifacts and file-watch events."""

from __future__ import annotations

import argparse
import base64
import hashlib
import json
import math
import statistics
import sys
from collections import Counter, defaultdict
from datetime import datetime
from pathlib import Path

if __package__ in (None, ""):
    sys.path.insert(0, str(Path(__file__).resolve().parents[2]))

from legacy.paths import resolve_legacy_dirs

DEFAULT_OUTPUT = resolve_legacy_dirs()[0] / "battle-artifact-analysis.json"


def entropy(data: bytes) -> float:
    if not data:
        return 0.0
    counts = Counter(data)
    return -sum((n / len(data)) * math.log2(n / len(data)) for n in counts.values())


def parse_ts(value: str) -> datetime:
    return datetime.fromisoformat(value)


def load_jsonl(path: Path) -> list[dict]:
    return [json.loads(line) for line in path.read_text(encoding="utf-8").splitlines() if line.strip()]


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--capture", type=Path, required=True, help="Battle capture JSONL file")
    parser.add_argument("--events", type=Path, required=True, help="File-watch events JSONL file")
    parser.add_argument("--output", type=Path, default=DEFAULT_OUTPUT)
    parser.add_argument("--since", type=str, default=None, help="Only include battle results at or after this ISO timestamp")
    args = parser.parse_args()

    records = load_jsonl(args.capture)
    since = parse_ts(args.since) if args.since else None
    results = []
    css_values = []
    for index, record in enumerate(records):
        if record.get("command") != "BattleDungeonResult_V2":
            continue
        if since and parse_ts(record["captured_at"]) < since:
            continue
        request = record["request"]
        css = request.get("css", "")
        css_values.append(css)
        results.append({
            "record_index": index,
            "captured_at": record["captured_at"],
            "battle_key": request.get("battle_key"),
            "win_lose": request.get("win_lose"),
            "clear_time_ms": request.get("clear_time"),
            "play_speed": request.get("play_speed"),
            "leader_unit_id": next((u["unit_id"] for u in request.get("unit_id_list", []) if u.get("is_leader")), None),
            "unit_results": request.get("unit_id_list", []),
            "css_length": len(css),
            "css_decoded_length": len(base64.b64decode(css)) if css else 0,
            "css_sha256": hashlib.sha256(css.encode()).hexdigest(),
        })

    events = load_jsonl(args.events)
    bac_events = [e for e in events if Path(e["path"]).name.startswith("bac_log_")]
    bac_snapshots = []
    for event in bac_events:
        snapshot = event.get("snapshot")
        if not snapshot:
            continue
        raw = Path(snapshot).read_bytes()
        text = raw.rstrip(b"\x00")
        try:
            binary = base64.b64decode(text, validate=True)
        except Exception:
            binary = b""
        bac_snapshots.append({
            "ts": event["ts"],
            "file_size": event["new_size"],
            "delta_bytes": event["new_size"] - (event["old_size"] or 0),
            "file_sha256": hashlib.sha256(raw).hexdigest(),
            "text_length": len(text),
            "binary_length": len(binary),
            "binary_sha256": hashlib.sha256(binary).hexdigest(),
            "binary_entropy": round(entropy(binary), 4),
            "header_96_hex": binary[:96].hex(),
            "snapshot": snapshot,
        })

    correlations = []
    for result in results:
        result_time = parse_ts(result["captured_at"])
        candidates = []
        for event in bac_events:
            delta = (parse_ts(event["ts"]) - result_time).total_seconds()
            if 0 <= delta <= 5:
                candidates.append((delta, event))
        if candidates:
            delta, event = min(candidates, key=lambda x: x[0])
            correlations.append({
                "battle_key": result["battle_key"],
                "result_at": result["captured_at"],
                "bac_at": event["ts"],
                "delta_seconds": round(delta, 3),
                "size_delta": event["new_size"] - (event["old_size"] or 0),
                "snapshot": event.get("snapshot"),
            })

    clear_times = [r["clear_time_ms"] for r in results if isinstance(r.get("clear_time_ms"), (int, float))]
    css_counter = Counter(css_values)
    duplicate_css = [
        {"css_sha256": hashlib.sha256(css.encode()).hexdigest(), "count": count, "css_length": len(css)}
        for css, count in css_counter.items() if count > 1
    ]

    stable_header = len({s["header_96_hex"] for s in bac_snapshots}) <= 1
    stable_prefix_length = 0
    if bac_snapshots:
        stable_prefix_length = len(bac_snapshots[0]["header_96_hex"]) // 2
        for snapshot in bac_snapshots[1:]:
            current = bytes.fromhex(snapshot["header_96_hex"])
            reference = bytes.fromhex(bac_snapshots[0]["header_96_hex"])
            limit = min(stable_prefix_length, len(current), len(reference))
            index = 0
            while index < limit and current[index] == reference[index]:
                index += 1
            stable_prefix_length = index
    common_prefix_lengths = []
    for previous, current in zip(bac_snapshots, bac_snapshots[1:]):
        left = bytes.fromhex(previous["header_96_hex"])
        right = bytes.fromhex(current["header_96_hex"])
        index = 0
        while index < min(len(left), len(right)) and left[index] == right[index]:
            index += 1
        common_prefix_lengths.append(index)
    report = {
        "capture_file": str(args.capture),
        "events_file": str(args.events),
        "since": args.since,
        "battle_results": {
            "count": len(results),
            "wins": sum(r["win_lose"] == 1 for r in results),
            "losses": sum(r["win_lose"] != 1 for r in results),
            "clear_time_ms_min": min(clear_times) if clear_times else None,
            "clear_time_ms_max": max(clear_times) if clear_times else None,
            "clear_time_ms_avg": round(statistics.mean(clear_times), 1) if clear_times else None,
            "results": results,
        },
        "css_analysis": {
            "count": len(css_values),
            "unique_count": len(css_counter),
            "lengths": dict(Counter(len(v) for v in css_values)),
            "decoded_lengths": dict(Counter(len(base64.b64decode(v)) for v in css_values if v)),
            "duplicates": duplicate_css,
            "note": "css is opaque; duplicate values across different battles suggest it is not a complete per-battle action log.",
        },
        "bac_log_analysis": {
            "event_count": len(bac_events),
            "snapshot_count": len(bac_snapshots),
            "stable_first_96_bytes": stable_header,
            "stable_prefix_length": stable_prefix_length,
            "consecutive_common_prefix_lengths": common_prefix_lengths,
            "snapshots": bac_snapshots,
            "correlations": correlations,
            "note": "bac_log is a per-batch summary artifact; use decrypt_bac_log.py to inspect decoded contents.",
        },
        "safety": {
            "process_memory_accessed": False,
            "game_process_modified": False,
            "method": "read-only file metadata polling and offline analysis of captured files",
        },
    }

    args.output.write_text(json.dumps(report, ensure_ascii=False, indent=2), encoding="utf-8")
    print(json.dumps({
        "output": str(args.output),
        "battles": report["battle_results"]["count"],
        "wins": report["battle_results"]["wins"],
        "clear_time_ms_avg": report["battle_results"]["clear_time_ms_avg"],
        "css_unique": report["css_analysis"]["unique_count"],
        "bac_events": report["bac_log_analysis"]["event_count"],
        "bac_correlations": len(correlations),
        "stable_header_96": stable_header,
        "stable_prefix_length": stable_prefix_length,
    }, ensure_ascii=False, indent=2))


if __name__ == "__main__":
    main()
