"""Parser for Summoners War HubUserLogin / SWEX JSON exports."""

from __future__ import annotations

import json
import math
import re
from dataclasses import dataclass, field
from functools import lru_cache
from pathlib import Path
from typing import Any

from .constants import (
    COMMON_MONSTER_NAMES,
    ELEMENTS,
    ELEMENTS_EN,
    MAX_MAIN_STAT_15,
    MAX_SUB_ROLL_6,
    RUNE_SETS,
    STAT_TYPES,
)


@dataclass
class Rune:
    rune_id: int
    slot: int
    set_id: int
    stars: int
    upgrade: int
    ancient: bool
    occupied_id: int  # 0 if in storage
    pri_type: int
    pri_val: int
    prefix_type: int
    prefix_val: int
    # List of (stat_type, base_val, is_enchanted, grind_val)
    subs: list[tuple[int, int, bool, int]] = field(default_factory=list)
    efficiency: float = 0.0

    # Precomputed flat/pct stat vector for ultra-fast solver access (both current and +15)
    # Keys: hp_flat, hp_pct, atk_flat, atk_pct, def_flat, def_pct, spd, cr, cd, res, acc
    stats_cur: dict[str, int] = field(default_factory=dict)
    stats_15: dict[str, int] = field(default_factory=dict)

    def to_dict(self, owner_name: str = "", language: str = "zh") -> dict[str, Any]:
        set_info = RUNE_SETS.get(self.set_id, {"name": f"未知({self.set_id})", "en": f"Unknown ({self.set_id})"})
        en = language == "en"
        pri_key, pri_label, pri_en = STAT_TYPES.get(self.pri_type, ("unknown", "?", "?"))
        prefix_label = ""
        if self.prefix_type in STAT_TYPES and self.prefix_val > 0:
            prefix_label = f"{STAT_TYPES[self.prefix_type][2 if en else 1]} +{self.prefix_val}"
        sub_list = []
        for st, val, ench, grind in self.subs:
            _key, lbl, lbl_en = STAT_TYPES.get(st, ("unknown", "?", "?"))
            sub_list.append(
                {
                    "type": st,
                    "label": lbl_en if en else lbl,
                    "value": val + grind,
                    "base": val,
                    "grind": grind,
                    "enchanted": ench,
                }
            )
        return {
            "rune_id": self.rune_id,
            "slot": self.slot,
            "set_id": self.set_id,
            "set_name": set_info["en" if en else "name"],
            "stars": self.stars,
            "upgrade": self.upgrade,
            "ancient": self.ancient,
            "occupied_id": self.occupied_id,
            "owner_name": owner_name,
            "pri_type": self.pri_type,
            "pri_key": pri_key,
            "pri_label": pri_en if en else pri_label,
            "pri_val": self.pri_val,
            "pri_val_15": self.get_pri_val(simulate_15=True),
            "prefix": prefix_label,
            "subs": sub_list,
            "efficiency": round(self.efficiency, 2),
        }

    def get_pri_val(self, simulate_15: bool) -> int:
        if not simulate_15 or self.upgrade >= 15:
            return self.pri_val
        star_table = MAX_MAIN_STAT_15.get(self.stars) or MAX_MAIN_STAT_15[6]
        return max(self.pri_val, star_table.get(self.pri_type, self.pri_val))


@dataclass
class Monster:
    unit_id: int
    master_id: int
    name: str
    element: str
    stars: int
    level: int
    base_hp: int
    base_atk: int
    base_def: int
    base_spd: int
    base_cr: int
    base_cd: int
    base_res: int
    base_acc: int
    equipped_rune_ids: list[int] = field(default_factory=list)
    name_zh: str = ""
    name_en: str = ""

    def display_name(self, language: str = "en") -> str:
        if language == "zh":
            return self.name_zh or self.name
        return self.name_en or self.name

    def to_dict(self, current_stats: dict[str, Any] | None = None, language: str = "en") -> dict[str, Any]:
        element_key = next((key for key, value in ELEMENTS.items() if value == self.element), 0)
        element_key = element_key or next((key for key, value in ELEMENTS_EN.items() if value == self.element), 0)
        return {
            "unit_id": self.unit_id,
            "master_id": self.master_id,
            "name": self.display_name(language),
            "element": ELEMENTS_EN.get(element_key, self.element) if language == "en" else self.element,
            "stars": self.stars,
            "level": self.level,
            "base": {
                "hp": self.base_hp,
                "atk": self.base_atk,
                "def": self.base_def,
                "spd": self.base_spd,
                "cr": self.base_cr,
                "cd": self.base_cd,
                "res": self.base_res,
                "acc": self.base_acc,
            },
            "equipped_count": len(self.equipped_rune_ids),
            "equipped_rune_ids": self.equipped_rune_ids,
            "current": current_stats,
        }


@dataclass
class AccountData:
    wizard_name: str
    wizard_id: int
    monsters: dict[int, Monster]
    runes: dict[int, Rune]
    source_file: str = ""

    def summary(self) -> dict[str, Any]:
        equipped = sum(1 for r in self.runes.values() if r.occupied_id != 0)
        return {
            "wizard_name": self.wizard_name,
            "wizard_id": self.wizard_id,
            "monster_count": len(self.monsters),
            "rune_count": len(self.runes),
            "equipped_runes": equipped,
            "storage_runes": len(self.runes) - equipped,
            "source_file": self.source_file,
        }


def _calc_efficiency(stars: int, prefix_type: int, prefix_val: int, subs: list[tuple[int, int, bool, int]]) -> float:
    """Barion rune efficiency percentage (0~120%+)."""
    total_ratio = 0.0
    if prefix_type in MAX_SUB_ROLL_6 and prefix_val > 0:
        max_r = MAX_SUB_ROLL_6[prefix_type]
        weight = 0.5 if prefix_type in (1, 3, 5) else 1.0
        total_ratio += (prefix_val / max_r) * weight

    for st, val, _ench, grind in subs:
        if st in MAX_SUB_ROLL_6:
            max_r = MAX_SUB_ROLL_6[st]
            weight = 0.5 if st in (1, 3, 5) else 1.0
            total_ratio += ((val + grind) / max_r) * weight

    # Base 1.0 for main stat (scaled slightly if < 6 stars), max normal sum = 1 + 8 rolls = 9.0 -> wait:
    # Standard Barion formula: (1 + sum(sub / (5*max_roll))) / 2.8 * 100
    # Equivalent: (1 + total_ratio / 5.0) / 2.8 * 100
    main_factor = 1.0 if stars >= 6 else (0.85 if stars == 5 else 0.7)
    eff = ((main_factor + (total_ratio / 5.0)) / 2.8) * 100.0
    return round(eff, 2)


def _build_stat_vectors(rune: Rune) -> None:
    keys = [values[0] for values in STAT_TYPES.values()]
    cur = {k: 0 for k in keys}
    s15 = {k: 0 for k in keys}

    if rune.pri_type in STAT_TYPES:
        k = STAT_TYPES[rune.pri_type][0]
        cur[k] += rune.pri_val
        s15[k] += rune.get_pri_val(simulate_15=True)

    if rune.prefix_type in STAT_TYPES and rune.prefix_val > 0:
        k = STAT_TYPES[rune.prefix_type][0]
        cur[k] += rune.prefix_val
        s15[k] += rune.prefix_val

    for st, val, _ench, grind in rune.subs:
        if st in STAT_TYPES:
            k = STAT_TYPES[st][0]
            cur[k] += val + grind
            s15[k] += val + grind

    rune.stats_cur = cur
    rune.stats_15 = s15


def _parse_rune(raw: dict[str, Any], default_occupied: int = 0) -> Rune:
    raw_class = int(raw.get("class") or 6)
    ancient = raw_class > 10
    stars = raw_class - 10 if ancient else raw_class

    pri = raw.get("pri_eff") or [0, 0]
    prefix = raw.get("prefix_eff") or [0, 0]

    subs: list[tuple[int, int, bool, int]] = []
    for item in raw.get("sec_eff") or []:
        if not isinstance(item, (list, tuple)) or len(item) < 2:
            continue
        st = int(item[0])
        val = int(item[1])
        ench = bool(item[2]) if len(item) >= 3 else False
        grind = int(item[3]) if len(item) >= 4 else 0
        subs.append((st, val, ench, grind))

    occ = int(raw.get("occupied_id") or default_occupied or 0)
    rune = Rune(
        rune_id=int(raw.get("rune_id") or 0),
        slot=int(raw.get("slot_no") or 1),
        set_id=int(raw.get("set_id") or 1),
        stars=stars,
        upgrade=int(raw.get("upgrade_curr") or 0),
        ancient=ancient,
        occupied_id=occ,
        pri_type=int(pri[0]) if len(pri) >= 1 else 0,
        pri_val=int(pri[1]) if len(pri) >= 2 else 0,
        prefix_type=int(prefix[0]) if len(prefix) >= 1 else 0,
        prefix_val=int(prefix[1]) if len(prefix) >= 2 else 0,
        subs=subs,
    )
    rune.efficiency = _calc_efficiency(rune.stars, rune.prefix_type, rune.prefix_val, rune.subs)
    _build_stat_vectors(rune)
    return rune


@lru_cache(maxsize=1)
def _monsters_metadata() -> dict[int, dict[str, Any]]:
    """Read the shared game database without coupling parsing to the desktop UI."""
    repo_root = Path(__file__).resolve().parents[2]
    path = repo_root / "assets" / "game-data" / "monsters_db.json"
    if not path.exists():
        path = repo_root / "sw-desktop" / "assets" / "monsters_db.json"
    try:
        raw = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return {}
    return {int(key): value for key, value in raw.items() if isinstance(value, dict)}


def _resolve_monster_names(raw_unit: dict[str, Any]) -> tuple[str, str]:
    """Return Chinese and English display names, preferring awakened metadata."""
    master_id = int(raw_unit.get("unit_master_id") or 0)
    info = _monsters_metadata().get(master_id, {})
    awakened_id = int((raw_unit.get("awakening_info") or {}).get("awaken_master_id") or 0)
    awakened = _monsters_metadata().get(awakened_id, {})
    custom_name = str(raw_unit.get("custom_name") or "")
    element_id = int(raw_unit.get("attribute") or 0)
    if custom_name:
        return custom_name, custom_name
    en = str(awakened.get("en_name") or info.get("en_name") or "").strip()
    if re.search(r"[\u4e00-\u9fff]", en):
        en = ""
    if not en:
        # Some database revisions only provide an English name inside brackets.
        match = re.search(r"\[([^\[\]]+)\]", str(info.get("awakened_name") or info.get("name") or ""))
        en = match.group(1).strip() if match and not re.search(r"[\u4e00-\u9fff]", match.group(1)) else ""
    zh = str(awakened.get("name") or info.get("name") or "").strip()
    if not zh:
        zh = COMMON_MONSTER_NAMES.get(master_id, f"{ELEMENTS.get(element_id, '未知')}系魔灵 #{master_id}")
    if not en:
        en = f"{ELEMENTS_EN.get(element_id, 'Unknown')} Monster #{master_id}"
    return zh, en


def parse_account_dict(data: dict[str, Any], source_file: str = "", language: str = "en") -> AccountData:
    wizard = data.get("wizard_info") or {}
    wizard_name = str(wizard.get("wizard_name") or ("未知召唤师" if language == "zh" else "Unknown Summoner"))
    wizard_id = int(wizard.get("wizard_id") or 0)

    monsters: dict[int, Monster] = {}
    runes: dict[int, Rune] = {}

    # 1. Storage runes
    for raw_r in data.get("runes") or []:
        r = _parse_rune(raw_r, default_occupied=0)
        if r.rune_id:
            runes[r.rune_id] = r

    # 2. Monsters & their equipped runes
    for raw_u in data.get("unit_list") or []:
        uid = int(raw_u.get("unit_id") or 0)
        if not uid:
            continue
        raw_runes = raw_u.get("runes") or []
        if isinstance(raw_runes, dict):
            raw_runes = list(raw_runes.values())

        eq_ids: list[int] = []
        for raw_r in raw_runes:
            r = _parse_rune(raw_r, default_occupied=uid)
            if r.rune_id:
                r.occupied_id = uid
                runes[r.rune_id] = r
                eq_ids.append(r.rune_id)

        name_zh, name_en = _resolve_monster_names(raw_u)
        element_key = int(raw_u.get("attribute") or 0)
        elem = (ELEMENTS_EN if language == "en" else ELEMENTS).get(element_key, "Unknown" if language == "en" else "未知")
        mon = Monster(
            unit_id=uid,
            master_id=int(raw_u.get("unit_master_id") or 0),
            name=name_en if language == "en" else name_zh,
            name_zh=name_zh,
            name_en=name_en,
            element=elem,
            stars=int(raw_u.get("class") or 1),
            level=int(raw_u.get("unit_level") or 1),
            base_hp=int(raw_u.get("con") or 0) * 15,
            base_atk=int(raw_u.get("atk") or 0),
            base_def=int(raw_u.get("def") or 0),
            base_spd=int(raw_u.get("spd") or 0),
            base_cr=int(raw_u.get("critical_rate") or 15),
            base_cd=int(raw_u.get("critical_damage") or 50),
            base_res=int(raw_u.get("resist") or 15),
            base_acc=int(raw_u.get("accuracy") or 0),
            equipped_rune_ids=eq_ids,
        )
        monsters[uid] = mon

    return AccountData(
        wizard_name=wizard_name,
        wizard_id=wizard_id,
        monsters=monsters,
        runes=runes,
        source_file=source_file,
    )


def load_account_file(path: Path, language: str = "en") -> AccountData:
    raw = json.loads(path.read_text(encoding="utf-8"))
    return parse_account_dict(raw, source_file=str(path), language=language)


def compute_build_stats(
    monster: Monster,
    runes: list[Rune],
    simulate_15: bool = False,
    spd_tower_pct: int = 0,
) -> dict[str, Any]:
    """Compute exact Summoners War final stats, active sets, EHP, and expected damage."""
    from .constants import INTANGIBLE_SET_ID, RUNE_SETS

    counts: dict[int, int] = {}
    intangible_count = 0

    hp_flat = hp_pct = atk_flat = atk_pct = def_flat = def_pct = 0
    spd_flat = cr = cd = res = acc = 0
    eff_sum = 0.0

    for r in runes:
        if r.set_id == INTANGIBLE_SET_ID:
            intangible_count += 1
        else:
            counts[r.set_id] = counts.get(r.set_id, 0) + 1
        sv = r.stats_15 if simulate_15 else r.stats_cur
        hp_flat += sv["hp_flat"]
        hp_pct += sv["hp_pct"]
        atk_flat += sv["atk_flat"]
        atk_pct += sv["atk_pct"]
        def_flat += sv["def_flat"]
        def_pct += sv["def_pct"]
        spd_flat += sv["spd"]
        cr += sv["cr"]
        cd += sv["cd"]
        res += sv["res"]
        acc += sv["acc"]
        eff_sum += r.efficiency

    # Resolve Intangible wildcard (max 1 intangible bonus can complete one incomplete set missing 1 piece)
    if intangible_count >= 1:
        # Prefer completing a 4-piece set with 3 pieces, then a 2-piece set with 1 piece
        completed = False
        for sid, cnt in list(counts.items()):
            info = RUNE_SETS.get(sid)
            if info and info["pieces"] == 4 and cnt == 3:
                counts[sid] = 4
                completed = True
                break
        if not completed:
            for sid, cnt in list(counts.items()):
                info = RUNE_SETS.get(sid)
                if info and info["pieces"] == 2 and (cnt % 2 == 1):
                    counts[sid] = cnt + 1
                    break

    active_sets: list[int] = []
    set_hp_pct = set_atk_pct = set_def_pct = set_spd_pct = 0
    set_cr = set_cd = set_res = set_acc = 0

    for sid, cnt in counts.items():
        info = RUNE_SETS.get(sid)
        if not info:
            continue
        num_sets = cnt // info["pieces"]
        for _ in range(num_sets):
            active_sets.append(sid)
            bstat = info["bonus_stat"]
            bval = info["bonus_val"]
            if bstat == "hp_pct":
                set_hp_pct += bval
            elif bstat == "atk_pct":
                set_atk_pct += bval
            elif bstat == "def_pct":
                set_def_pct += bval
            elif bstat == "spd_pct":
                set_spd_pct += bval
            elif bstat == "cr":
                set_cr += bval
            elif bstat == "cd":
                set_cd += bval
            elif bstat == "res":
                set_res += bval
            elif bstat == "acc":
                set_acc += bval

    total_hp = monster.base_hp + math.ceil(monster.base_hp * (hp_pct + set_hp_pct) / 100.0) + hp_flat
    total_atk = monster.base_atk + math.ceil(monster.base_atk * (atk_pct + set_atk_pct) / 100.0) + atk_flat
    total_def = monster.base_def + math.ceil(monster.base_def * (def_pct + set_def_pct) / 100.0) + def_flat
    total_spd = monster.base_spd + math.ceil(monster.base_spd * (set_spd_pct + spd_tower_pct) / 100.0) + spd_flat
    raw_cr = monster.base_cr + cr + set_cr
    total_cr = min(100, raw_cr)
    total_cd = monster.base_cd + cd + set_cd
    total_res = min(100, monster.base_res + res + set_res)
    total_acc = min(100, monster.base_acc + acc + set_acc)

    ehp = round(total_hp * (1140.0 + 3.5 * total_def) / 1000.0)
    avg_dmg = round(total_atk * (1.0 + (total_cr / 100.0) * (total_cd / 100.0)))
    avg_eff = round(eff_sum / len(runes), 2) if runes else 0.0

    return {
        "hp": total_hp,
        "atk": total_atk,
        "def": total_def,
        "spd": total_spd,
        "cr": total_cr,
        "raw_cr": raw_cr,
        "cd": total_cd,
        "res": total_res,
        "acc": total_acc,
        "ehp": ehp,
        "dmg": avg_dmg,
        "avg_eff": avg_eff,
        "active_sets": active_sets,
        "active_set_names": [RUNE_SETS[s]["name"] for s in active_sets if s in RUNE_SETS],
    }
