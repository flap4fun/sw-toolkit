"""Decode Summoners War Steam bac_log artifacts offline.

Verified format:
- outer: Base64 text with one trailing NUL
- cipher: AES-128-CBC, zero IV
- key: E2wN5Eo0t4gle92Z (public SWProxy 0.100 v1 local-log key)
- plaintext: UTF-8 JSON + 4 NUL bytes + PKCS#7 padding

The decrypted JSON is a batch/reward summary, not a turn-by-turn combat log.
"""

from __future__ import annotations

import argparse
import base64
import hashlib
import json
from pathlib import Path
from typing import Any

from cryptography.hazmat.primitives.ciphers import Cipher, algorithms, modes

DEFAULT_KEY = b"E2wN5Eo0t4gle92Z"
ZERO_IV = bytes(16)
KEY_SOURCE = "https://raw.githubusercontent.com/kakaroto/SWProxy/master/SWParser/smon_decryptor.pyc"


def decrypt_bac_log(raw: bytes, key: bytes = DEFAULT_KEY, verify_roundtrip: bool = True) -> tuple[dict[str, Any], dict[str, Any]]:
    if len(key) not in (16, 24, 32):
        raise ValueError("AES key must be 16, 24, or 32 bytes")
    text = raw.rstrip(b"\x00")
    ciphertext = base64.b64decode(text, validate=True)
    if not ciphertext or len(ciphertext) % 16:
        raise ValueError("ciphertext length is not a positive multiple of 16")

    decryptor = Cipher(algorithms.AES(key), modes.CBC(ZERO_IV)).decryptor()
    padded = decryptor.update(ciphertext) + decryptor.finalize()
    padding = padded[-1]
    if not 1 <= padding <= 16 or padded[-padding:] != bytes([padding]) * padding:
        raise ValueError("invalid PKCS#7 padding")
    body = padded[:-padding]
    nul_count = len(body) - len(body.rstrip(b"\x00"))
    plaintext = body.rstrip(b"\x00")
    obj = json.loads(plaintext.decode("utf-8"))

    roundtrip = False
    if verify_roundtrip:
        rebuilt = plaintext + bytes(nul_count)
        pad_len = 16 - len(rebuilt) % 16
        rebuilt += bytes([pad_len]) * pad_len
        encryptor = Cipher(algorithms.AES(key), modes.CBC(ZERO_IV)).encryptor()
        reencrypted = encryptor.update(rebuilt) + encryptor.finalize()
        roundtrip = reencrypted == ciphertext
        if not roundtrip:
            raise ValueError("ciphertext round-trip mismatch")

    metadata = {
        "ciphertext_sha256": hashlib.sha256(ciphertext).hexdigest(),
        "ciphertext_size": len(ciphertext),
        "pkcs7_padding": padding,
        "nul_terminator_bytes": nul_count,
        "plaintext_sha256": hashlib.sha256(plaintext).hexdigest(),
        "plaintext_size": len(plaintext),
        "roundtrip_match": roundtrip,
    }
    return obj, metadata


def summarize(obj: dict[str, Any]) -> dict[str, Any]:
    battle = obj.get("battle_info") or {}
    rewards = obj.get("reward_list") or []
    return {
        "version": obj.get("version"),
        "type": obj.get("type"),
        "stop_type": obj.get("stop_type"),
        "max_try": obj.get("max_try"),
        "try_count": obj.get("try_count"),
        "battle_mode": battle.get("battle_mode"),
        "dungeon_uid": battle.get("dungeon_uid"),
        "stage_number": battle.get("stage_number"),
        "clear_try_count": battle.get("clear_try_count"),
        "clear_total_time": battle.get("clear_total_time"),
        "clear_best_time": battle.get("clear_best_time"),
        "mana_quantity": battle.get("mana_quantity"),
        "crystal_quantity": battle.get("crystal_quantity"),
        "energy_quantity": battle.get("energy_quantity"),
        "reward_entries": len(rewards),
        "nonempty_reward_entries": sum(1 for r in rewards if (r.get("reward_items") or {}).get("rewards")),
    }


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("input", type=Path, help="bac_log file or directory containing *_bac_log.dat")
    parser.add_argument("--output-dir", type=Path, default=None, help="Write decrypted JSON files here")
    parser.add_argument("--key", type=Path, default=None, help="Optional file containing a 16/24/32-byte AES key")
    parser.add_argument("--no-roundtrip", action="store_true", help="Skip re-encryption verification")
    args = parser.parse_args()

    key = DEFAULT_KEY
    if args.key:
        key = args.key.read_bytes().strip()
    if args.input.is_dir():
        files = sorted(args.input.glob("*_bac_log.dat"))
    else:
        files = [args.input]
    if not files:
        raise SystemExit("no bac_log files found")

    if args.output_dir:
        args.output_dir.mkdir(parents=True, exist_ok=True)

    records = []
    for path in files:
        obj, metadata = decrypt_bac_log(path.read_bytes(), key=key, verify_roundtrip=not args.no_roundtrip)
        record = {"file": str(path), **metadata, **summarize(obj)}
        if args.output_dir:
            destination = args.output_dir / f"{path.stem}.json"
            destination.write_text(json.dumps(obj, ensure_ascii=False, indent=2), encoding="utf-8")
            record["decrypted_file"] = str(destination)
        records.append(record)

    print(json.dumps({
        "algorithm": "AES-128-CBC",
        "key_source": KEY_SOURCE,
        "file_count": len(records),
        "all_roundtrip_match": all(r["roundtrip_match"] for r in records),
        "records": records,
    }, ensure_ascii=False, indent=2))


if __name__ == "__main__":
    main()
