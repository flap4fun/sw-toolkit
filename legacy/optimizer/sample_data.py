"""Generate a realistic sample Summoners War JSON export for instant testing."""

from __future__ import annotations

import json
import random
from pathlib import Path
from typing import Any


def generate_sample_account(seed: int = 2026) -> dict[str, Any]:
    rng = random.Random(seed)

    sample_monsters = [
        # (unit_id, master_id, custom_name, attr, con, atk, def, spd, cr, cd, res, acc)
        (10001, 11613, "风小丑(路申)", 3, 616, 900, 461, 103, 15, 50, 15, 0),
        (10002, 13712, "火龙(扎罗斯)", 2, 659, 911, 571, 94, 15, 50, 15, 25),
        (10003, 19211, "水伊夫里特(西奥玛斯)", 1, 725, 823, 593, 100, 30, 50, 15, 0),
        (10004, 13212, "火凤凰(佩尔纳)", 2, 823, 878, 439, 109, 15, 50, 15, 0),
        (10005, 16613, "风极地(蒂安娜)", 3, 790, 725, 626, 96, 15, 50, 15, 0),
        (10006, 21011, "水仙人(伍萨)", 1, 790, 681, 692, 118, 15, 50, 15, 0),
        (10007, 15713, "风奥雷克尔(瑟拉)", 3, 736, 801, 615, 100, 15, 50, 15, 25),
        (10008, 13813, "风龙骑(里奥)", 3, 758, 714, 659, 100, 15, 50, 15, 0),
        (10009, 11412, "火吸血鬼(维德希尔)", 2, 659, 812, 505, 99, 15, 50, 15, 0),
        (10010, 23613, "风画伯(青峰)", 3, 714, 790, 626, 106, 15, 50, 15, 0),
    ]

    set_pool = [13, 13, 13, 3, 3, 3, 15, 15, 15, 5, 5, 10, 10, 4, 4, 8, 11, 17, 14, 1, 6, 25]
    sub_types = [2, 4, 6, 8, 9, 10, 11, 12, 1, 3, 5]
    sub_ranges = {
        1: (220, 950),
        2: (8, 32),
        3: (15, 55),
        4: (8, 32),
        5: (15, 55),
        6: (8, 32),
        8: (6, 26),
        9: (5, 22),
        10: (6, 25),
        11: (6, 24),
        12: (6, 24),
    }

    slot_main_choices = {
        1: [(3, 160)],
        2: [(8, 42), (4, 63), (2, 63), (6, 63)],
        3: [(5, 160)],
        4: [(10, 80), (9, 58), (2, 63), (4, 63), (6, 63)],
        5: [(1, 2448)],
        6: [(4, 63), (2, 63), (6, 63), (12, 64), (11, 64)],
    }

    def make_rune(rid: int, slot: int, occ: int = 0) -> dict[str, Any]:
        sid = rng.choice(set_pool)
        pri_t, pri_v = rng.choice(slot_main_choices[slot])
        available_subs = [t for t in sub_types if t != pri_t]
        if slot == 1:
            available_subs = [t for t in available_subs if t not in (5, 6)]
        if slot == 3:
            available_subs = [t for t in available_subs if t not in (3, 4)]

        chosen_subs = rng.sample(available_subs, 4)
        sec_eff = []
        for st in chosen_subs:
            lo, hi = sub_ranges[st]
            val = rng.randint(lo, hi)
            grind = rng.randint(3, 7) if st in (2, 4, 6) else (rng.randint(2, 4) if st == 8 else 0)
            sec_eff.append([st, val, 0, grind])

        prefix = [0, 0]
        if rng.random() < 0.35:
            rem = [t for t in available_subs if t not in chosen_subs]
            if rem:
                pt = rng.choice(rem)
                prefix = [pt, rng.randint(4, 8) if pt not in (1, 3, 5) else rng.randint(15, 25)]

        return {
            "rune_id": rid,
            "occupied_id": occ,
            "slot_no": slot,
            "set_id": sid,
            "class": 6,
            "upgrade_curr": rng.choice([12, 15, 15, 15]),
            "pri_eff": [pri_t, pri_v],
            "prefix_eff": prefix,
            "sec_eff": sec_eff,
        }

    unit_list = []
    rid_counter = 900001
    for uid, mid, cname, attr, con, atk, df, spd, cr, cd, res, acc in sample_monsters:
        eq_runes = []
        for slot in range(1, 7):
            eq_runes.append(make_rune(rid_counter, slot, occ=uid))
            rid_counter += 1
        unit_list.append(
            {
                "unit_id": uid,
                "unit_master_id": mid,
                "custom_name": cname,
                "attribute": attr,
                "class": 6,
                "unit_level": 40,
                "con": con,
                "atk": atk,
                "def": df,
                "spd": spd,
                "critical_rate": cr,
                "critical_damage": cd,
                "resist": res,
                "accuracy": acc,
                "runes": eq_runes,
            }
        )

    storage_runes = []
    for _ in range(150):
        slot = rng.randint(1, 6)
        storage_runes.append(make_rune(rid_counter, slot, occ=0))
        rid_counter += 1

    return {
        "command": "HubUserLogin",
        "wizard_info": {
            "wizard_name": "示例召唤师(演示数据)",
            "wizard_id": 88888888,
        },
        "unit_list": unit_list,
        "runes": storage_runes,
    }


def save_sample_account(path: Path) -> Path:
    path.parent.mkdir(parents=True, exist_ok=True)
    data = generate_sample_account()
    path.write_text(json.dumps(data, ensure_ascii=False, indent=2), encoding="utf-8")
    return path
