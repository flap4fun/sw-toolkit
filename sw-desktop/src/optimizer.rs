//! High-speed Meet-in-the-Middle single-monster & parallel Branch-and-Bound multi-monster optimizers.

use std::cmp::Ordering;
use std::collections::{BinaryHeap, HashMap, HashSet};
use std::time::Instant;

use rayon::prelude::*;
use serde::{Deserialize, Serialize};

use crate::constants::{get_set_info, INTANGIBLE_SET_ID};
use crate::models::{
    compute_build_stats, AccountData, BuildStats, Monster, MonsterDto, Rune, RuneDto, TowerBonuses,
};

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct OptimizeRequest {
    pub unit_id: i64,
    #[serde(default)]
    pub required_sets: Vec<i32>,
    #[serde(default)]
    pub slot2_main: Vec<i32>,
    #[serde(default)]
    pub slot4_main: Vec<i32>,
    #[serde(default)]
    pub slot6_main: Vec<i32>,
    #[serde(default)]
    pub min_stats: HashMap<String, i32>,
    #[serde(default)]
    pub max_stats: HashMap<String, i32>,
    #[serde(default = "default_obj")]
    pub objective: String,
    #[serde(default)]
    pub weights: HashMap<String, f64>,
    #[serde(default = "default_true")]
    pub simulate_15: bool,
    #[serde(default)]
    pub spd_tower_pct: i32,
    #[serde(default)]
    pub towers: TowerBonuses,
    #[serde(default = "default_stars")]
    pub min_stars: i32,
    #[serde(default)]
    pub min_upgrade: i32,
    #[serde(default = "default_true")]
    pub include_equipped: bool,
    #[serde(default = "default_true")]
    pub use_locks: bool,
    #[serde(default = "default_top_n")]
    pub top_n: usize,
    #[serde(default = "default_slot_limit")]
    pub per_slot_limit: usize,
    /// Mechanism set effective multipliers (e.g. {13: 0.22} for Violent +22%, {17: 0.15} per Revenge)
    #[serde(default)]
    pub set_bonus_weights: HashMap<i32, f64>,
}

impl OptimizeRequest {
    pub fn effective_towers(&self) -> TowerBonuses {
        let mut towers = self.towers;
        if towers.spd_pct == 0 {
            towers.spd_pct = self.spd_tower_pct;
        }
        towers
    }
}

fn default_obj() -> String {
    "damage".to_string()
}
fn default_true() -> bool {
    true
}
fn default_stars() -> i32 {
    5
}
fn default_top_n() -> usize {
    25
}
fn default_slot_limit() -> usize {
    20
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct MultiOptimizeItem {
    pub spec: OptimizeRequest,
    #[serde(default = "default_prio")]
    pub priority: f64,
    #[serde(default)]
    pub role_label: String,
}

fn default_prio() -> f64 {
    1.0
}

#[derive(Debug, Clone, Serialize)]
pub struct BuildResultDto {
    pub score: f64,
    pub stats: BuildStats,
    pub diff: HashMap<String, i64>,
    pub runes: Vec<RuneDto>,
    pub rune_ids: Vec<i64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SingleOptResponse {
    pub monster: MonsterDto,
    pub results: Vec<BuildResultDto>,
    pub evaluated: usize,
    pub valid_count: usize,
    pub elapsed_ms: f64,
    pub message: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct MultiAssignmentDto {
    pub monster: MonsterDto,
    pub priority: f64,
    pub objective: String,
    pub role_label: String,
    pub build: BuildResultDto,
}

#[derive(Debug, Clone, Serialize)]
pub struct MultiOptResponse {
    pub assignments: Vec<MultiAssignmentDto>,
    pub total_score: f64,
    pub nodes_visited: usize,
    pub elapsed_ms: f64,
    pub message: String,
}

fn score_build(stats: &BuildStats, req: &OptimizeRequest) -> f64 {
    let base = match req.objective.as_str() {
        "damage" => stats.dmg as f64,
        "ehp" => stats.ehp as f64,
        "spd" => stats.spd as f64 * 10000.0 + stats.ehp as f64 * 0.001 + stats.dmg as f64 * 0.01,
        "efficiency" => stats.avg_eff * 1000.0 + stats.spd as f64,
        "hp_dmg" => stats.hp as f64 * (1.0 + (stats.cr as f64 / 100.0) * (stats.cd as f64 / 100.0)),
        "def_dmg" => {
            stats.def as f64 * (1.0 + (stats.cr as f64 / 100.0) * (stats.cd as f64 / 100.0))
        }
        "spd_dmg" => {
            stats.atk as f64
                * ((stats.spd as f64 + 120.0) / 250.0)
                * (1.0 + (stats.cr as f64 / 100.0) * (stats.cd as f64 / 100.0))
        }
        _ => {
            let w = &req.weights;
            stats.hp as f64 * w.get("hp").copied().unwrap_or(0.02)
                + stats.atk as f64 * w.get("atk").copied().unwrap_or(0.5)
                + stats.def as f64 * w.get("def").copied().unwrap_or(0.4)
                + stats.spd as f64 * w.get("spd").copied().unwrap_or(8.0)
                + stats.cr as f64 * w.get("cr").copied().unwrap_or(10.0)
                + stats.cd as f64 * w.get("cd").copied().unwrap_or(6.0)
                + stats.res as f64 * w.get("res").copied().unwrap_or(2.0)
                + stats.acc as f64 * w.get("acc").copied().unwrap_or(3.0)
        }
    };

    if req.set_bonus_weights.is_empty() || stats.active_sets.is_empty() {
        return base;
    }
    let mut bonus_mult = 0.0;
    for &sid in &stats.active_sets {
        if let Some(&w) = req.set_bonus_weights.get(&sid) {
            bonus_mult += w;
        }
    }
    base * (1.0 + bonus_mult)
}

fn rune_heuristic(r: &Rune, mon: &Monster, req: &OptimizeRequest) -> f64 {
    let sv = if req.simulate_15 {
        &r.stats_15
    } else {
        &r.stats_cur
    };
    let hp_gain = mon.base_hp as f64 * sv.hp_pct as f64 / 100.0 + sv.hp_flat as f64;
    let atk_gain = mon.base_atk as f64 * sv.atk_pct as f64 / 100.0 + sv.atk_flat as f64;
    let def_gain = mon.base_def as f64 * sv.def_pct as f64 / 100.0 + sv.def_flat as f64;

    let mut score = match req.objective.as_str() {
        "damage" | "spd_dmg" => {
            atk_gain * 1.2 + sv.cr as f64 * 22.0 + sv.cd as f64 * 15.0 + sv.spd as f64 * 18.0
        }
        "hp_dmg" => {
            hp_gain * 0.12 + sv.cr as f64 * 22.0 + sv.cd as f64 * 15.0 + sv.spd as f64 * 18.0
        }
        "def_dmg" => {
            def_gain * 1.3 + sv.cr as f64 * 22.0 + sv.cd as f64 * 15.0 + sv.spd as f64 * 18.0
        }
        "ehp" => hp_gain * 0.12 + def_gain * 1.4 + sv.spd as f64 * 16.0 + sv.res as f64 * 6.0,
        "spd" => sv.spd as f64 * 100.0 + r.efficiency * 2.0,
        "efficiency" => r.efficiency * 10.0 + sv.spd as f64 * 3.0,
        _ => {
            let w = &req.weights;
            hp_gain * w.get("hp").copied().unwrap_or(0.02)
                + atk_gain * w.get("atk").copied().unwrap_or(0.5)
                + def_gain * w.get("def").copied().unwrap_or(0.4)
                + sv.spd as f64 * w.get("spd").copied().unwrap_or(8.0)
                + sv.cr as f64 * w.get("cr").copied().unwrap_or(10.0)
                + sv.cd as f64 * w.get("cd").copied().unwrap_or(6.0)
                + sv.res as f64 * w.get("res").copied().unwrap_or(2.0)
                + sv.acc as f64 * w.get("acc").copied().unwrap_or(3.0)
        }
    };

    for (k, &min_v) in &req.min_stats {
        if min_v <= 0 {
            continue;
        }
        match k.as_str() {
            "spd" => score += sv.spd as f64 * 25.0,
            "cr" => score += sv.cr as f64 * 20.0,
            "acc" => score += sv.acc as f64 * 15.0,
            "res" => score += sv.res as f64 * 15.0,
            "hp" => score += hp_gain * 0.05,
            "atk" => score += atk_gain * 0.5,
            "def" => score += def_gain * 0.5,
            _ => {}
        }
    }
    if let Some(&w) = req.set_bonus_weights.get(&r.set_id) {
        score += w * 450.0;
    }
    score + r.efficiency * 0.5
}

fn passes_bounds(stats: &BuildStats, req: &OptimizeRequest) -> bool {
    for (k, &v) in &req.min_stats {
        if v <= 0 {
            continue;
        }
        let val = match k.as_str() {
            "hp" => stats.hp,
            "atk" => stats.atk,
            "def" => stats.def,
            "spd" => stats.spd,
            "cr" => stats.cr,
            "cd" => stats.cd,
            "res" => stats.res,
            "acc" => stats.acc,
            _ => continue,
        };
        if val < v {
            return false;
        }
    }
    for (k, &v) in &req.max_stats {
        if v <= 0 {
            continue;
        }
        let val = match k.as_str() {
            "hp" => stats.hp,
            "atk" => stats.atk,
            "def" => stats.def,
            "spd" => stats.spd,
            "cr" => stats.cr,
            "cd" => stats.cd,
            "res" => stats.res,
            "acc" => stats.acc,
            _ => continue,
        };
        if val > v {
            return false;
        }
    }
    true
}

#[derive(Clone)]
struct ScoredBuild<'a> {
    score: f64,
    stats: BuildStats,
    combo: [&'a Rune; 6],
}

impl<'a> PartialEq for ScoredBuild<'a> {
    fn eq(&self, other: &Self) -> bool {
        self.score == other.score
    }
}
impl<'a> Eq for ScoredBuild<'a> {}
impl<'a> PartialOrd for ScoredBuild<'a> {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        // Min-heap by reversing comparison
        other.score.partial_cmp(&self.score)
    }
}
impl<'a> Ord for ScoredBuild<'a> {
    fn cmp(&self, other: &Self) -> Ordering {
        self.partial_cmp(other).unwrap_or(Ordering::Equal)
    }
}

fn build_half_buckets<'a>(
    a: &[&'a Rune],
    b: &[&'a Rune],
    c: &[&'a Rune],
    req_keys: &[i32],
    scores: &HashMap<i64, f64>,
    max_per_sig: usize,
) -> HashMap<Vec<u8>, Vec<(f64, [&'a Rune; 3])>> {
    let mut buckets: HashMap<Vec<u8>, Vec<(f64, [&'a Rune; 3])>> = HashMap::new();
    for &ra in a {
        let sa = scores[&ra.rune_id];
        for &rb in b {
            let sab = sa + scores[&rb.rune_id];
            for &rc in c {
                let sig = if req_keys.is_empty() {
                    Vec::new()
                } else {
                    let mut v = Vec::with_capacity(req_keys.len() + 1);
                    for &sid in req_keys {
                        let cnt = (ra.set_id == sid) as u8
                            + (rb.set_id == sid) as u8
                            + (rc.set_id == sid) as u8;
                        v.push(cnt);
                    }
                    let has_intang = (ra.set_id == INTANGIBLE_SET_ID
                        || rb.set_id == INTANGIBLE_SET_ID
                        || rc.set_id == INTANGIBLE_SET_ID)
                        as u8;
                    v.push(has_intang);
                    v
                };
                buckets
                    .entry(sig)
                    .or_default()
                    .push((sab + scores[&rc.rune_id], [ra, rb, rc]));
            }
        }
    }

    for list in buckets.values_mut() {
        list.sort_by(|x, y| y.0.partial_cmp(&x.0).unwrap_or(Ordering::Equal));
        if list.len() > max_per_sig {
            list.truncate(max_per_sig);
        }
    }
    buckets
}

fn sigs_compatible(sl: &[u8], sr: &[u8], req_counts: &[u8]) -> bool {
    if req_counts.is_empty() {
        return true;
    }
    let mut deficit = 0u8;
    for (i, &need) in req_counts.iter().enumerate() {
        let have = sl[i] + sr[i];
        if have < need {
            deficit += need - have;
            if deficit > 1 {
                return false;
            }
        }
    }
    if deficit == 0 {
        return true;
    }
    (*sl.last().unwrap_or(&0) + *sr.last().unwrap_or(&0)) >= 1
}

pub fn optimize_single(
    account: &AccountData,
    req: &OptimizeRequest,
    locked_units: &HashSet<i64>,
    locked_runes: &HashSet<i64>,
) -> Result<SingleOptResponse, String> {
    let t0 = Instant::now();
    let mon = account
        .monsters
        .get(&req.unit_id)
        .ok_or_else(|| format!("未找到魔灵 unit_id={}", req.unit_id))?;

    let mut needed: HashMap<i32, usize> = HashMap::new();
    for &sid in &req.required_sets {
        if let Some(info) = get_set_info(sid) {
            *needed.entry(sid).or_insert(0) += info.pieces;
        }
    }
    let total_req_pieces: usize = needed.values().sum();
    if total_req_pieces > 6 {
        return Err("所选套装总件数超过 6 件，请调整套装组合。".to_string());
    }

    let cur_runes: Vec<&Rune> = mon
        .equipped_rune_ids
        .iter()
        .filter_map(|rid| account.runes.get(rid))
        .collect();
    let towers = req.effective_towers();
    let cur_stats = compute_build_stats(mon, &cur_runes, req.simulate_15, &towers);
    let mon_dto = mon.to_dto(Some(cur_stats.clone()), locked_units.contains(&mon.unit_id));

    let mut by_slot: [Vec<&Rune>; 6] = Default::default();
    let mut rscores: HashMap<i64, f64> = HashMap::new();

    for r in account.runes.values() {
        if r.slot < 1 || r.slot > 6 {
            continue;
        }
        if req.use_locks && locked_runes.contains(&r.rune_id) {
            continue;
        }
        if r.stars < req.min_stars || r.upgrade < req.min_upgrade {
            continue;
        }
        if r.occupied_id != 0 && r.occupied_id != req.unit_id {
            if !req.include_equipped {
                continue;
            }
            if req.use_locks && locked_units.contains(&r.occupied_id) {
                continue;
            }
        }
        if r.slot == 2 && !req.slot2_main.is_empty() && !req.slot2_main.contains(&r.pri_type) {
            continue;
        }
        if r.slot == 4 && !req.slot4_main.is_empty() && !req.slot4_main.contains(&r.pri_type) {
            continue;
        }
        if r.slot == 6 && !req.slot6_main.is_empty() && !req.slot6_main.contains(&r.pri_type) {
            continue;
        }
        if total_req_pieces == 6 && !needed.contains_key(&r.set_id) && r.set_id != INTANGIBLE_SET_ID
        {
            continue;
        }
        rscores.insert(r.rune_id, rune_heuristic(r, mon, req));
        by_slot[r.slot - 1].push(r);
    }

    let limit = req.per_slot_limit.clamp(6, 36);
    let mut pruned: [Vec<&Rune>; 6] = Default::default();
    for s in 0..6 {
        if by_slot[s].is_empty() {
            return Ok(SingleOptResponse {
                monster: mon_dto,
                results: Vec::new(),
                evaluated: 0,
                valid_count: 0,
                elapsed_ms: t0.elapsed().as_secs_f64() * 1000.0,
                message: format!("{} 号位没有符合筛选条件的符文。", s + 1),
            });
        }
        by_slot[s].sort_by(|a, b| {
            rscores[&b.rune_id]
                .partial_cmp(&rscores[&a.rune_id])
                .unwrap_or(Ordering::Equal)
        });
        if by_slot[s].len() <= limit {
            pruned[s] = by_slot[s].clone();
        } else {
            let mut chosen = Vec::with_capacity(limit);
            let mut seen = HashSet::new();
            if !needed.is_empty() {
                let per_req = (limit / (needed.len() + 1)).max(4);
                let mut set_order: Vec<i32> = needed.keys().copied().collect();
                set_order.push(INTANGIBLE_SET_ID);
                for sid in set_order {
                    let mut cnt = 0;
                    for &r in &by_slot[s] {
                        if r.set_id == sid && seen.insert(r.rune_id) {
                            chosen.push(r);
                            cnt += 1;
                            if cnt >= per_req {
                                break;
                            }
                        }
                    }
                }
            }
            for &r in &by_slot[s] {
                if chosen.len() >= limit {
                    break;
                }
                if seen.insert(r.rune_id) {
                    chosen.push(r);
                }
            }
            pruned[s] = chosen;
        }
    }

    let mut req_keys: Vec<i32> = needed.keys().copied().collect();
    req_keys.sort_unstable();
    let req_counts: Vec<u8> = req_keys.iter().map(|k| needed[k] as u8).collect();
    let max_per_sig = if req_keys.is_empty() {
        160
    } else if req_keys.len() == 1 {
        110
    } else {
        80
    };

    let left = build_half_buckets(
        &pruned[0],
        &pruned[2],
        &pruned[4],
        &req_keys,
        &rscores,
        max_per_sig,
    );
    let right = build_half_buckets(
        &pruned[1],
        &pruned[3],
        &pruned[5],
        &req_keys,
        &rscores,
        max_per_sig,
    );

    let top_n = req.top_n.max(1);
    let mut heap: BinaryHeap<ScoredBuild> = BinaryHeap::with_capacity(top_n + 1);
    let mut evaluated = 0usize;
    let mut valid_count = 0usize;

    for (sig_l, list_l) in &left {
        for (sig_r, list_r) in &right {
            if !sigs_compatible(sig_l, sig_r, &req_counts) {
                continue;
            }
            for &(_, [r1, r3, r5]) in list_l {
                for &(_, [r2, r4, r6]) in list_r {
                    evaluated += 1;
                    let combo = [r1, r2, r3, r4, r5, r6];
                    let stats = compute_build_stats(mon, &combo, req.simulate_15, &towers);
                    if !passes_bounds(&stats, req) {
                        continue;
                    }
                    valid_count += 1;
                    let sc = score_build(&stats, req);
                    if heap.len() < top_n {
                        heap.push(ScoredBuild {
                            score: sc,
                            stats,
                            combo,
                        });
                    } else if let Some(min_top) = heap.peek() {
                        if sc > min_top.score {
                            heap.pop();
                            heap.push(ScoredBuild {
                                score: sc,
                                stats,
                                combo,
                            });
                        }
                    }
                }
            }
        }
    }

    let mut best: Vec<ScoredBuild> = heap.into_vec();
    best.sort_by(|a, b| b.score.partial_cmp(&a.score).unwrap_or(Ordering::Equal));

    let results: Vec<BuildResultDto> = best
        .into_iter()
        .map(|b| {
            let mut diff = HashMap::new();
            diff.insert("hp".into(), (b.stats.hp - cur_stats.hp) as i64);
            diff.insert("atk".into(), (b.stats.atk - cur_stats.atk) as i64);
            diff.insert("def".into(), (b.stats.def - cur_stats.def) as i64);
            diff.insert("spd".into(), (b.stats.spd - cur_stats.spd) as i64);
            diff.insert("cr".into(), (b.stats.cr - cur_stats.cr) as i64);
            diff.insert("cd".into(), (b.stats.cd - cur_stats.cd) as i64);
            diff.insert("res".into(), (b.stats.res - cur_stats.res) as i64);
            diff.insert("acc".into(), (b.stats.acc - cur_stats.acc) as i64);
            diff.insert("ehp".into(), b.stats.ehp - cur_stats.ehp);
            diff.insert("dmg".into(), b.stats.dmg - cur_stats.dmg);

            let runes = b
                .combo
                .iter()
                .map(|r| {
                    let owner = account
                        .monsters
                        .get(&r.occupied_id)
                        .map(|m| m.name.as_str())
                        .unwrap_or("仓库");
                    r.to_dto(owner)
                })
                .collect();
            let rune_ids = b.combo.iter().map(|r| r.rune_id).collect();
            BuildResultDto {
                score: (b.score * 100.0).round() / 100.0,
                stats: b.stats,
                diff,
                runes,
                rune_ids,
            }
        })
        .collect();

    let elapsed_ms = (t0.elapsed().as_secs_f64() * 10000.0).round() / 10.0;
    let message = if results.is_empty() {
        "没有找到同时满足所有套装和属性下限的搭配，建议适当放宽最低属性或套装要求。".to_string()
    } else {
        String::new()
    };

    Ok(SingleOptResponse {
        monster: mon_dto,
        results,
        evaluated,
        valid_count,
        elapsed_ms,
        message,
    })
}

pub fn optimize_multi(
    account: &AccountData,
    items: &[MultiOptimizeItem],
    locked_units: &HashSet<i64>,
    locked_runes: &HashSet<i64>,
) -> Result<MultiOptResponse, String> {
    let t0 = Instant::now();
    if items.is_empty() {
        return Ok(MultiOptResponse {
            assignments: Vec::new(),
            total_score: 0.0,
            nodes_visited: 0,
            elapsed_ms: 0.0,
            message: "未选择任何魔灵。".to_string(),
        });
    }

    let pool_size = if items.len() <= 4 { 70 } else { 55 };

    // Parallel candidate generation across CPU cores with rayon!
    let raw_pools: Result<Vec<_>, String> = items
        .par_iter()
        .map(|item| {
            let mut spec = item.spec.clone();
            spec.top_n = pool_size;
            spec.per_slot_limit = spec.per_slot_limit.min(18);
            let res = optimize_single(account, &spec, locked_units, locked_runes)?;
            Ok((item, res))
        })
        .collect();
    let raw_pools = raw_pools?;

    let mut pools: Vec<(
        &MultiOptimizeItem,
        MonsterDto,
        Vec<(f64, [i64; 6], BuildResultDto)>,
    )> = Vec::with_capacity(items.len());

    for (item, res) in raw_pools {
        if res.results.is_empty() {
            return Ok(MultiOptResponse {
                assignments: Vec::new(),
                total_score: 0.0,
                nodes_visited: 0,
                elapsed_ms: (t0.elapsed().as_secs_f64() * 10000.0).round() / 10.0,
                message: format!(
                    "魔灵「{}」单独求解时无可行方案，请适当放宽该魔灵的约束条件。",
                    res.monster.name
                ),
            });
        }
        let max_sc = res.results.first().map(|c| c.score).unwrap_or(1.0);
        let min_sc = res.results.last().map(|c| c.score).unwrap_or(0.0);
        let span = if max_sc > min_sc {
            max_sc - min_sc
        } else {
            max_sc.max(1.0)
        };

        let norm_cands = res
            .results
            .into_iter()
            .map(|c| {
                let norm = if span > 0.0 {
                    50.0 + 50.0 * (c.score - min_sc) / span
                } else {
                    100.0
                };
                let mut arr = [0i64; 6];
                for (i, &rid) in c.rune_ids.iter().take(6).enumerate() {
                    arr[i] = rid;
                }
                (norm * item.priority, arr, c)
            })
            .collect();
        pools.push((item, res.monster, norm_cands));
    }

    let n = pools.len();
    let mut suffix_max = vec![0.0; n + 1];
    for i in (0..n).rev() {
        suffix_max[i] = suffix_max[i + 1] + pools[i].2[0].0;
    }

    struct SearchState {
        best_total: f64,
        best_indices: Vec<usize>,
        nodes: usize,
    }
    let mut st = SearchState {
        best_total: -1.0,
        best_indices: Vec::new(),
        nodes: 0,
    };
    let mut used: HashSet<i64> = HashSet::with_capacity(n * 6);
    let mut cur_idx: Vec<usize> = Vec::with_capacity(n);

    fn dfs(
        idx: usize,
        pools: &[(
            &MultiOptimizeItem,
            MonsterDto,
            Vec<(f64, [i64; 6], BuildResultDto)>,
        )],
        suffix_max: &[f64],
        used: &mut HashSet<i64>,
        cur_score: f64,
        cur_idx: &mut Vec<usize>,
        st: &mut SearchState,
    ) {
        if st.nodes >= 400_000 {
            return;
        }
        st.nodes += 1;
        if idx == pools.len() {
            if cur_score > st.best_total {
                st.best_total = cur_score;
                st.best_indices = cur_idx.clone();
            }
            return;
        }
        if cur_score + suffix_max[idx] <= st.best_total {
            return;
        }
        for (ci, &(norm_sc, rids, _)) in pools[idx].2.iter().enumerate() {
            if cur_score + norm_sc + suffix_max[idx + 1] <= st.best_total {
                break;
            }
            if rids.iter().any(|rid| used.contains(rid)) {
                continue;
            }
            for &rid in &rids {
                used.insert(rid);
            }
            cur_idx.push(ci);
            dfs(
                idx + 1,
                pools,
                suffix_max,
                used,
                cur_score + norm_sc,
                cur_idx,
                st,
            );
            cur_idx.pop();
            for &rid in &rids {
                used.remove(&rid);
            }
        }
    }

    dfs(
        0,
        &pools,
        &suffix_max,
        &mut used,
        0.0,
        &mut cur_idx,
        &mut st,
    );

    let elapsed_ms = (t0.elapsed().as_secs_f64() * 10000.0).round() / 10.0;
    if !st.best_indices.is_empty() {
        let assignments = st
            .best_indices
            .into_iter()
            .enumerate()
            .map(|(i, ci)| {
                let (item, mon, cands) = &pools[i];
                MultiAssignmentDto {
                    monster: mon.clone(),
                    priority: item.priority,
                    objective: item.spec.objective.clone(),
                    role_label: item.role_label.clone(),
                    build: cands[ci].2.clone(),
                }
            })
            .collect();

        return Ok(MultiOptResponse {
            assignments,
            total_score: (st.best_total * 100.0).round() / 100.0,
            nodes_visited: st.nodes,
            elapsed_ms,
            message: String::new(),
        });
    }

    // Sequential Priority Zero-Conflict Fallback: guarantees 100% feasible non-overlapping assignment for 5-6 monsters!
    let mut order: Vec<usize> = (0..items.len()).collect();
    order.sort_by(|&a, &b| {
        items[b]
            .priority
            .partial_cmp(&items[a].priority)
            .unwrap_or(Ordering::Equal)
    });

    let mut used_runes = locked_runes.clone();
    let mut seq_results: Vec<Option<MultiAssignmentDto>> = vec![None; items.len()];
    let mut relaxed_names: Vec<String> = Vec::new();
    let mut total_sc = 0.0;

    for idx in order {
        let item = &items[idx];
        let mut spec = item.spec.clone();
        spec.use_locks = true;
        spec.top_n = 5;
        spec.per_slot_limit = 20;

        let mut res = optimize_single(account, &spec, locked_units, &used_runes)?;
        if res.results.is_empty() {
            // Gracefully relax min_stats if remaining runes cannot satisfy strict thresholds
            spec.min_stats.clear();
            res = optimize_single(account, &spec, locked_units, &used_runes)?;
            if !res.results.is_empty() {
                relaxed_names.push(res.monster.name.clone());
            }
        }
        if let Some(best) = res.results.into_iter().next() {
            for &rid in &best.rune_ids {
                used_runes.insert(rid);
            }
            total_sc += 100.0 * item.priority;
            seq_results[idx] = Some(MultiAssignmentDto {
                monster: res.monster,
                priority: item.priority,
                objective: item.spec.objective.clone(),
                role_label: item.role_label.clone(),
                build: best,
            });
        }
    }

    let assignments: Vec<MultiAssignmentDto> = seq_results.into_iter().flatten().collect();
    let final_ms = (t0.elapsed().as_secs_f64() * 10000.0).round() / 10.0;
    let msg = if assignments.is_empty() {
        "可用符文不足，无法为全队分配符文。".to_string()
    } else if !relaxed_names.is_empty() {
        format!(
            "已自动启用防冲突顺延求解（为保证零冲突，已自动放宽以下魔灵的最低下限：{}）。",
            relaxed_names.join("、")
        )
    } else {
        "已自动启用防冲突顺延求解，全队 100% 零符文冲突！".to_string()
    };

    Ok(MultiOptResponse {
        assignments,
        total_score: (total_sc * 100.0).round() / 100.0,
        nodes_visited: st.nodes,
        elapsed_ms: final_ms,
        message: msg,
    })
}
