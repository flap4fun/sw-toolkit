"""End-to-end verification script for SW-Toolkit."""

from __future__ import annotations

import base64
import json
import sys
import zlib
from pathlib import Path
from types import SimpleNamespace

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT))

from Crypto.Cipher import AES
from Crypto.Util.Padding import pad

from exporter.cert_manager import ensure_certificates
from exporter.crypto import DEFAULT_AES_KEY, ZERO_IV, decrypt_response
from optimizer.parser import parse_account_dict
from optimizer.sample_data import generate_sample_account
from optimizer.solver import MultiOptimizeItem, OptimizeRequest, optimize_multi, optimize_single
from web.server import get_account, load_sample


def main() -> None:
    # 1. Crypto roundtrip
    sample = {
        "command": "HubUserLogin",
        "wizard_info": {"wizard_name": "Tester", "wizard_id": 12345},
        "unit_list": [],
        "runes": [],
    }
    compressed = zlib.compress(json.dumps(sample).encode("utf-8"))
    ct = base64.b64encode(AES.new(DEFAULT_AES_KEY, AES.MODE_CBC, ZERO_IV).encrypt(pad(compressed, 16)))
    dec = decrypt_response(ct)
    assert dec == sample, "Crypto roundtrip failed"
    print("[PASS] AES-128-CBC + zlib decrypt_response roundtrip")

    # 2. Cert generation
    paths = ensure_certificates(ROOT / "certs")
    assert all(p.exists() for p in paths.values()), "Cert generation failed"
    print(f"[PASS] Root CA & SAN leaf cert ready: {paths['ca_crt']}")

    # 3. Single & Multi optimizer
    raw = generate_sample_account()
    acc = parse_account_dict(raw)
    print(f"[PASS] Parsed sample account: {acc.summary()}")

    res1 = optimize_single(
        acc,
        OptimizeRequest(unit_id=10001, required_sets=[5, 4], objective="damage", simulate_15=True),
    )
    assert len(res1["results"]) > 0, "Single optimizer returned empty"
    top1 = res1["results"][0]
    print(
        f"[PASS] Single Opt (Rage+Blade): {res1['evaluated']} combos in {res1['elapsed_ms']}ms | "
        f"DMG={top1['stats']['dmg']} SPD={top1['stats']['spd']} SETS={top1['stats']['active_set_names']}"
    )

    res_m = optimize_multi(
        acc,
        [
            MultiOptimizeItem(spec=OptimizeRequest(unit_id=10001, required_sets=[5], objective="damage"), priority=1.5),
            MultiOptimizeItem(spec=OptimizeRequest(unit_id=10003, required_sets=[13], objective="damage"), priority=1.0),
            MultiOptimizeItem(spec=OptimizeRequest(unit_id=10005, required_sets=[3], objective="spd"), priority=1.2),
        ],
    )
    assert len(res_m["assignments"]) == 3, "Multi optimizer failed"
    all_rids = [rid for a in res_m["assignments"] for rid in a["build"]["rune_ids"]]
    assert len(all_rids) == len(set(all_rids)) == 18, "Rune overlap detected!"
    print(
        f"[PASS] Multi Opt (3 monsters, 18 unique runes, 0 conflicts) in {res_m['elapsed_ms']}ms | "
        f"total_score={res_m['total_score']}"
    )

    # 4. FastAPI route handlers
    s_resp = load_sample()
    assert s_resp["ok"]
    a_resp = get_account(SimpleNamespace(query_params={}, headers={}))
    assert len(a_resp["monsters"]) == 10
    print("[PASS] FastAPI handlers verified")


if __name__ == "__main__":
    main()
