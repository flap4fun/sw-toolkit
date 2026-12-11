"""Blazing-fast Meet-in-the-Middle single-monster & Branch-and-Bound multi-monster rune optimizers."""

from __future__ import annotations

import heapq
import time
from collections import Counter, defaultdict
from dataclasses import dataclass, field
from itertools import product
from typing import Any

from .constants import INTANGIBLE_SET_ID, RUNE_SETS
from .parser import AccountData, Monster, Rune, compute_build_stats


@dataclass
class OptimizeRequest:
    unit_id: int
    required_sets: list[int] = field(default_factory=list)  # e.g. [13, 15] for Violent + Will
    slot2_main: list[int] = field(default_factory=list)     # e.g. [8] for SPD
    slot4_main: list[int] = field(default_factory=list)     # e.g. [10, 9] for CD/CR
    slot6_main: list[int] = field(default_factory=list)     # e.g. [4, 2] for ATK%/HP%
    min_stats: dict[str, int] = field(default_factory=dict) # e.g. {"spd": 220, "cr": 85}
    max_stats: dict[str, int] = field(default_factory=dict)
    objective: str = "damage"  # damage | ehp | spd | weighted | efficiency | hp_dmg | def_dmg | spd_dmg
    weights: dict[str, float] = field(default_factory=lambda: {
        "hp": 0.02, "atk": 0.5, "def": 0.4, "spd": 8.0, "cr": 10.0, "cd": 6.0, "res": 2.0, "acc": 3.0
    })
    simulate_15: bool = True
    spd_tower_pct: int = 0
    min_stars: int = 5
    min_upgrade: int = 0
    include_equipped: bool = True
    locked_unit_ids: list[int] = field(default_factory=list)
    excluded_rune_ids: list[int] = field(default_factory=list)
    top_n: int = 30
    per_slot_limit: int = 20  # Per-slot candidate depth


@dataclass
class MultiOptimizeItem:
    spec: OptimizeRequest
    priority: float = 1.0


def _score_build(stats: dict[str, Any], req: OptimizeRequest) -> float:
    obj = req.objective
    if obj == "damage":
        return float(stats["dmg"])
    if obj == "ehp":
        return float(stats["ehp"])
    if obj == "spd":
        return float(stats["spd"]) * 10000.0 + float(stats["ehp"]) * 0.001 + float(stats["dmg"]) * 0.01
    if obj == "efficiency":
        return float(stats["avg_eff"]) * 1000.0 + float(stats["spd"])
    if obj == "hp_dmg":
        return float(stats["hp"]) * (1.0 + (stats["cr"] / 100.0) * (stats["cd"] / 100.0))
    if obj == "def_dmg":
        return float(stats["def"]) * (1.0 + (stats["cr"] / 100.0) * (stats["cd"] / 100.0))
    if obj == "spd_dmg":
        return float(stats["atk"]) * ((stats["spd"] + 120.0) / 250.0) * (1.0 + (stats["cr"] / 100.0) * (stats["cd"] / 100.0))
    w = req.weights or {}
    return (
        stats["hp"] * float(w.get("hp", 0.0))
        + stats["atk"] * float(w.get("atk", 0.0))
        + stats["def"] * float(w.get("def", 0.0))
        + stats["spd"] * float(w.get("spd", 0.0))
        + stats["cr"] * float(w.get("cr", 0.0))
        + stats["cd"] * float(w.get("cd", 0.0))
        + stats["res"] * float(w.get("res", 0.0))
        + stats["acc"] * float(w.get("acc", 0.0))
    )


def _rune_heuristic_score(r: Rune, mon: Monster, req: OptimizeRequest) -> float:
    sv = r.stats_15 if req.simulate_15 else r.stats_cur
    hp_gain = mon.base_hp * sv["hp_pct"] / 100.0 + sv["hp_flat"]
    atk_gain = mon.base_atk * sv["atk_pct"] / 100.0 + sv["atk_flat"]
    def_gain = mon.base_def * sv["def_pct"] / 100.0 + sv["def_flat"]

    score = 0.0
    if req.objective in ("damage", "spd_dmg"):
        score += atk_gain * 1.2 + sv["cr"] * 22.0 + sv["cd"] * 15.0 + sv["spd"] * 18.0
    elif req.objective == "hp_dmg":
        score += hp_gain * 0.12 + sv["cr"] * 22.0 + sv["cd"] * 15.0 + sv["spd"] * 18.0
    elif req.objective == "def_dmg":
        score += def_gain * 1.3 + sv["cr"] * 22.0 + sv["cd"] * 15.0 + sv["spd"] * 18.0
    elif req.objective == "ehp":
        score += hp_gain * 0.12 + def_gain * 1.4 + sv["spd"] * 16.0 + sv["res"] * 6.0
    elif req.objective == "spd":
        score += sv["spd"] * 100.0 + r.efficiency * 2.0
    elif req.objective == "efficiency":
        score += r.efficiency * 10.0 + sv["spd"] * 3.0
    else:
        w = req.weights or {}
        score += (
            hp_gain * float(w.get("hp", 0.02))
            + atk_gain * float(w.get("atk", 0.5))
            + def_gain * float(w.get("def", 0.4))
            + sv["spd"] * float(w.get("spd", 8.0))
            + sv["cr"] * float(w.get("cr", 10.0))
            + sv["cd"] * float(w.get("cd", 6.0))
            + sv["res"] * float(w.get("res", 2.0))
            + sv["acc"] * float(w.get("acc", 3.0))
        )

    for k, min_val in req.min_stats.items():
        if min_val <= 0:
            continue
        if k == "spd":
            score += sv["spd"] * 25.0
        elif k == "cr":
            score += sv["cr"] * 20.0
        elif k == "acc":
            score += sv["acc"] * 15.0
        elif k == "res":
            score += sv["res"] * 15.0
        elif k == "hp":
            score += hp_gain * 0.05
        elif k == "atk":
            score += atk_gain * 0.5
        elif k == "def":
            score += def_gain * 0.5

    return score + r.efficiency * 0.5


def _required_set_pieces(required_sets: list[int]) -> dict[int, int]:
    needed: dict[int, int] = {}
    for sid in required_sets:
        info = RUNE_SETS.get(sid)
        if not info:
            continue
        needed[sid] = needed.get(sid, 0) + info["pieces"]
    return needed


def _passes_stat_bounds(stats: dict[str, Any], min_stats: dict[str, int], max_stats: dict[str, int]) -> bool:
    for k, v in min_stats.items():
        if v and stats.get(k, 0) < v:
            return False
    for k, v in max_stats.items():
        if v and stats.get(k, 0) > v:
            return False
    return True


def _build_half_buckets(
    slot_a: list[Rune],
    slot_b: list[Rune],
    slot_c: list[Rune],
    req_set_keys: tuple[int, ...],
    rune_scores: dict[int, float],
    max_per_sig: int,
) -> dict[tuple[int, ...], list[tuple[float, tuple[Rune, Rune, Rune]]]]:
    """Group 3-slot combinations by their contribution to required sets (+ intangible flag) and keep Top-K per bucket."""
    buckets: dict[tuple[int, ...], list[tuple[float, tuple[Rune, Rune, Rune]]]] = defaultdict(list)

    for ra, rb, rc in product(slot_a, slot_b, slot_c):
        if req_set_keys:
            sa, sb, sc = ra.set_id, rb.set_id, rc.set_id
            sig_list = []
            for sid in req_set_keys:
                sig_list.append((sa == sid) + (sb == sid) + (sc == sid))
            has_intang = 1 if (sa == INTANGIBLE_SET_ID or sb == INTANGIBLE_SET_ID or sc == INTANGIBLE_SET_ID) else 0
            sig_list.append(has_intang)
            sig = tuple(sig_list)
        else:
            sig = ()

        hscore = rune_scores[ra.rune_id] + rune_scores[rb.rune_id] + rune_scores[rc.rune_id]
        buckets[sig].append((hscore, (ra, rb, rc)))

    # Keep only top max_per_sig triples per signature bucket
    pruned: dict[tuple[int, ...], list[tuple[float, tuple[Rune, Rune, Rune]]]] = {}
    for sig, lst in buckets.items():
        if len(lst) > max_per_sig:
            pruned[sig] = heapq.nlargest(max_per_sig, lst, key=lambda x: x[0])
        else:
            lst.sort(key=lambda x: x[0], reverse=True)
            pruned[sig] = lst
    return pruned


def _sigs_compatible(
    sig_l: tuple[int, ...],
    sig_r: tuple[int, ...],
    req_counts: tuple[int, ...],
) -> bool:
    if not req_counts:
        return True
    deficit = 0
    for i, need in enumerate(req_counts):
        have = sig_l[i] + sig_r[i]
        if have < need:
            deficit += need - have
            if deficit > 1:
                return False
    if deficit == 0:
        return True
    # deficit == 1 can be filled by at least one Intangible rune
    return (sig_l[-1] + sig_r[-1]) >= 1


def _validate_positive_int(name: str, value: Any) -> None:
    if isinstance(value, bool) or not isinstance(value, int) or value < 1:
        raise ValueError(f"{name} 必须是大于 0 的整数")


def optimize_single(account: AccountData, req: OptimizeRequest) -> dict[str, Any]:
    _validate_positive_int("top_n", req.top_n)
    _validate_positive_int("per_slot_limit", req.per_slot_limit)
    t0 = time.perf_counter()
    mon = account.monsters.get(req.unit_id)
    if not mon:
        raise ValueError(f"未找到魔灵 unit_id={req.unit_id}")

    locked_set = set(req.locked_unit_ids) - {req.unit_id}
    excluded_runes = set(req.excluded_rune_ids)
    needed_pieces = _required_set_pieces(req.required_sets)
    total_req_pieces = sum(needed_pieces.values())
    if total_req_pieces > 6:
        raise ValueError("所选套装总件数超过 6 件，请调整套装组合。")

    main_filters = {
        2: set(req.slot2_main),
        4: set(req.slot4_main),
        6: set(req.slot6_main),
    }

    by_slot: dict[int, list[Rune]] = {s: [] for s in range(1, 7)}
    rune_scores: dict[int, float] = {}
    for r in account.runes.values():
        if r.rune_id in excluded_runes:
            continue
        if r.stars < req.min_stars or r.upgrade < req.min_upgrade:
            continue
        if r.occupied_id != 0 and r.occupied_id != req.unit_id:
            if not req.include_equipped:
                continue
            if r.occupied_id in locked_set:
                continue
        if r.slot in main_filters and main_filters[r.slot]:
            if r.pri_type not in main_filters[r.slot]:
                continue
        if total_req_pieces == 6 and r.set_id not in needed_pieces and r.set_id != INTANGIBLE_SET_ID:
            continue
        by_slot[r.slot].append(r)
        rune_scores[r.rune_id] = _rune_heuristic_score(r, mon, req)

    limit = max(6, min(req.per_slot_limit, 36))
    pruned_slots: dict[int, list[Rune]] = {}
    for s in range(1, 7):
        pool = by_slot[s]
        if not pool:
            return {
                "monster": mon.to_dict(),
                "results": [],
                "evaluated": 0,
                "valid_count": 0,
                "elapsed_ms": round((time.perf_counter() - t0) * 1000, 1),
                "message": f"{s} 号位没有符合筛选条件的符文。",
            }
        scored = sorted(pool, key=lambda r: rune_scores[r.rune_id], reverse=True)
        if len(scored) <= limit:
            pruned_slots[s] = scored
        else:
            chosen: list[Rune] = []
            seen: set[int] = set()
            if needed_pieces:
                per_req = max(4, limit // (len(needed_pieces) + 1))
                for sid in list(needed_pieces.keys()) + [INTANGIBLE_SET_ID]:
                    cnt = 0
                    for r in scored:
                        if r.set_id == sid and r.rune_id not in seen:
                            chosen.append(r)
                            seen.add(r.rune_id)
                            cnt += 1
                            if cnt >= per_req:
                                break
            for r in scored:
                if len(chosen) >= limit:
                    break
                if r.rune_id not in seen:
                    chosen.append(r)
                    seen.add(r.rune_id)
            pruned_slots[s] = chosen

    # Meet-in-the-Middle: group (1,3,5) and (2,4,6) by required-set signatures
    req_set_keys = tuple(sorted(needed_pieces.keys()))
    req_counts = tuple(needed_pieces[k] for k in req_set_keys)

    # Cap per signature bucket so total pair evaluations stay under ~35,000 (~50-150ms in Python)
    max_per_sig = 140 if not req_set_keys else (90 if len(req_set_keys) == 1 else 60)

    left_buckets = _build_half_buckets(
        pruned_slots[1], pruned_slots[3], pruned_slots[5], req_set_keys, rune_scores, max_per_sig
    )
    right_buckets = _build_half_buckets(
        pruned_slots[2], pruned_slots[4], pruned_slots[6], req_set_keys, rune_scores, max_per_sig
    )

    heap: list[tuple[float, int, dict[str, Any], tuple[Rune, ...]]] = []
    evaluated = 0
    valid_count = 0
    tie = 0

    for sig_l, list_l in left_buckets.items():
        for sig_r, list_r in right_buckets.items():
            if not _sigs_compatible(sig_l, sig_r, req_counts):
                continue
            for _hl, (r1, r3, r5) in list_l:
                for _hr, (r2, r4, r6) in list_r:
                    evaluated += 1
                    combo = (r1, r2, r3, r4, r5, r6)
                    stats = compute_build_stats(
                        mon,
                        list(combo),
                        simulate_15=req.simulate_15,
                        spd_tower_pct=req.spd_tower_pct,
                    )
                    if not _passes_stat_bounds(stats, req.min_stats, req.max_stats):
                        continue
                    valid_count += 1
                    sc = _score_build(stats, req)
                    tie += 1
                    if len(heap) < req.top_n:
                        heapq.heappush(heap, (sc, tie, stats, combo))
                    elif sc > heap[0][0]:
                        heapq.heapreplace(heap, (sc, tie, stats, combo))

    best = sorted(heap, key=lambda x: x[0], reverse=True)

    cur_runes = [account.runes[rid] for rid in mon.equipped_rune_ids if rid in account.runes]
    cur_stats = compute_build_stats(mon, cur_runes, simulate_15=req.simulate_15, spd_tower_pct=req.spd_tower_pct)

    results = []
    for sc, _t, stats, combo in best:
        diff = {k: stats[k] - cur_stats[k] for k in ("hp", "atk", "def", "spd", "cr", "cd", "res", "acc", "ehp", "dmg")}
        rune_dicts = []
        for r in combo:
            owner = account.monsters[r.occupied_id].name if r.occupied_id in account.monsters else "仓库"
            rune_dicts.append(r.to_dict(owner_name=owner))
        results.append(
            {
                "score": round(sc, 2),
                "stats": stats,
                "diff": diff,
                "runes": rune_dicts,
                "rune_ids": [r.rune_id for r in combo],
            }
        )

    elapsed_ms = round((time.perf_counter() - t0) * 1000, 1)
    return {
        "monster": mon.to_dict(current_stats=cur_stats),
        "results": results,
        "evaluated": evaluated,
        "valid_count": valid_count,
        "elapsed_ms": elapsed_ms,
        "message": "" if results else "没有找到同时满足所有套装和属性下限的搭配，建议适当放宽最低属性或套装要求。",
    }


def optimize_multi(account: AccountData, items: list[MultiOptimizeItem]) -> dict[str, Any]:
    """Global non-overlapping multi-monster rune assignment using Branch-and-Bound over Top-M candidate pools."""
    t0 = time.perf_counter()
    if not items:
        return {"assignments": [], "total_score": 0.0, "elapsed_ms": 0.0, "message": "未选择任何魔灵。"}

    for item in items:
        _validate_positive_int("top_n", item.spec.top_n)
        _validate_positive_int("per_slot_limit", item.spec.per_slot_limit)

    pool_size = 60 if len(items) <= 4 else 40
    pools: list[tuple[MultiOptimizeItem, dict[str, Any], list[tuple[float, set[int], dict[str, Any]]]]] = []

    for item in items:
        spec = item.spec
        spec.top_n = pool_size
        spec.per_slot_limit = min(spec.per_slot_limit, 16)
        res = optimize_single(account, spec)
        cands = res["results"]
        if not cands:
            return {
                "assignments": [],
                "total_score": 0.0,
                "elapsed_ms": round((time.perf_counter() - t0) * 1000, 1),
                "message": f"魔灵「{res['monster']['name']}」单独求解时无可行方案，请先放宽其约束条件。",
            }
        max_sc = max(c["score"] for c in cands) or 1.0
        min_sc = min(c["score"] for c in cands)
        span = (max_sc - min_sc) if max_sc > min_sc else max_sc
        norm_cands = []
        for c in cands:
            norm = (50.0 + 50.0 * (c["score"] - min_sc) / span) if span > 0 else 100.0
            norm_cands.append((norm * item.priority, set(c["rune_ids"]), c))
        pools.append((item, res["monster"], norm_cands))

    n = len(pools)
    suffix_max = [0.0] * (n + 1)
    for i in range(n - 1, -1, -1):
        suffix_max[i] = suffix_max[i + 1] + pools[i][2][0][0]

    best_total = -1.0
    best_choice: list[dict[str, Any]] = []
    nodes_visited = 0
    max_nodes = 200000

    def dfs(idx: int, used_runes: set[int], cur_score: float, chosen: list[dict[str, Any]]) -> None:
        nonlocal best_total, best_choice, nodes_visited
        if nodes_visited >= max_nodes:
            return
        nodes_visited += 1

        if idx == n:
            if cur_score > best_total:
                best_total = cur_score
                best_choice = list(chosen)
            return

        if cur_score + suffix_max[idx] <= best_total:
            return

        for norm_sc, rset, cand in pools[idx][2]:
            if cur_score + norm_sc + suffix_max[idx + 1] <= best_total:
                break
            if used_runes.isdisjoint(rset):
                used_runes.update(rset)
                chosen.append(cand)
                dfs(idx + 1, used_runes, cur_score + norm_sc, chosen)
                chosen.pop()
                used_runes.difference_update(rset)

    dfs(0, set(), 0.0, [])

    elapsed_ms = round((time.perf_counter() - t0) * 1000, 1)
    if not best_choice:
        return {
            "assignments": [],
            "total_score": 0.0,
            "elapsed_ms": elapsed_ms,
            "message": "多只魔灵在当前约束下符文冲突无法同时满足，请适当放宽某只魔灵的套装或最低属性。",
        }

    assignments = []
    for i, cand in enumerate(best_choice):
        assignments.append(
            {
                "monster": pools[i][1],
                "priority": pools[i][0].priority,
                "objective": pools[i][0].spec.objective,
                "build": cand,
            }
        )

    return {
        "assignments": assignments,
        "total_score": round(best_total, 2),
        "nodes_visited": nodes_visited,
        "elapsed_ms": elapsed_ms,
        "message": "",
    }
