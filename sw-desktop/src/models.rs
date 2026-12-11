//! Account data models, SWARFARM monster database loader, and exact stat calculation.

use std::collections::HashMap;
use std::path::Path;
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::constants::{
    element_zh, get_set_info, max_main_stat_15, max_sub_roll_6, stat_label, stat_label_en,
    INTANGIBLE_SET_ID,
};

static MONSTERS_DB_RAW: &str = include_str!("../../assets/game-data/monsters_db.json");
static MONSTERS_DB: OnceLock<HashMap<i64, MonsterDbEntry>> = OnceLock::new();

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MonsterDbEntry {
    pub id: i64,
    pub name: String,
    pub en_name: String,
    pub base_name: String,
    pub awakened_name: String,
    pub second_awakened_name: String,
    pub awaken_level: i32,
    pub element: String,
    pub base_stars: i32,
    pub archetype: String,
    pub image: String,
    pub roles: Vec<String>,
}

pub fn english_monster_name(name: &str) -> String {
    if name.is_empty() {
        return String::new();
    }
    let stripped = name.trim_start_matches(['火', '水', '风', '光', '暗']);
    if let Some(start) = stripped.rfind('(') {
        if let Some(end) = stripped[start..].find(')') {
            let candidate = stripped[start + 1..start + end].trim();
            if !candidate.is_empty()
                && candidate
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c.is_ascii_whitespace())
            {
                return candidate.to_string();
            }
        }
    }
    if stripped.chars().all(|c| c.is_ascii()) {
        return stripped.to_string();
    }
    // Chinese-only database labels have no separate English base field; use
    // the monster's canonical English name rather than leaking Chinese.
    String::new()
}

pub fn monsters_db() -> &'static HashMap<i64, MonsterDbEntry> {
    MONSTERS_DB.get_or_init(|| {
        let raw: HashMap<String, MonsterDbEntry> =
            serde_json::from_str(MONSTERS_DB_RAW).unwrap_or_default();
        raw.into_iter()
            .filter_map(|(k, v)| k.parse::<i64>().ok().map(|id| (id, v)))
            .collect()
    })
}

#[derive(Debug, Clone, Copy, Default)]
pub struct StatVec {
    pub hp_flat: i32,
    pub hp_pct: i32,
    pub atk_flat: i32,
    pub atk_pct: i32,
    pub def_flat: i32,
    pub def_pct: i32,
    pub spd: i32,
    pub cr: i32,
    pub cd: i32,
    pub res: i32,
    pub acc: i32,
}

impl StatVec {
    pub fn add_stat(&mut self, stat_type: i32, val: i32) {
        match stat_type {
            1 => self.hp_flat += val,
            2 => self.hp_pct += val,
            3 => self.atk_flat += val,
            4 => self.atk_pct += val,
            5 => self.def_flat += val,
            6 => self.def_pct += val,
            8 => self.spd += val,
            9 => self.cr += val,
            10 => self.cd += val,
            11 => self.res += val,
            12 => self.acc += val,
            _ => {}
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct RuneSubDto {
    pub r#type: i32,
    pub label: String,
    pub zh_label: String,
    pub value: i32,
    pub base: i32,
    pub grind: i32,
    pub enchanted: bool,
}

#[derive(Debug, Clone)]
pub struct Rune {
    pub rune_id: i64,
    pub slot: usize,
    pub set_id: i32,
    pub stars: i32,
    pub upgrade: i32,
    pub ancient: bool,
    pub occupied_id: i64,
    pub pri_type: i32,
    pub pri_val: i32,
    pub prefix_type: i32,
    pub prefix_val: i32,
    pub subs: Vec<(i32, i32, bool, i32)>,
    pub efficiency: f64,
    pub stats_cur: StatVec,
    pub stats_15: StatVec,
}

#[derive(Debug, Clone, Serialize)]
pub struct RuneDto {
    pub rune_id: i64,
    pub slot: usize,
    pub set_id: i32,
    pub set_name: String,
    pub zh_set_name: String,
    pub stars: i32,
    pub upgrade: i32,
    pub ancient: bool,
    pub occupied_id: i64,
    pub owner_name: String,
    pub pri_type: i32,
    pub pri_label: String,
    pub zh_pri_label: String,
    pub pri_val: i32,
    pub pri_val_15: i32,
    pub prefix: String,
    pub zh_prefix: String,
    pub subs: Vec<RuneSubDto>,
    pub efficiency: f64,
}

impl Rune {
    pub fn pri_val_at(&self, simulate_15: bool) -> i32 {
        if !simulate_15 || self.upgrade >= 15 {
            return self.pri_val;
        }
        self.pri_val
            .max(max_main_stat_15(self.stars, self.pri_type))
    }

    pub fn to_dto(&self, owner_name: &str) -> RuneDto {
        let set_name = get_set_info(self.set_id)
            .map(|s| (s.en.to_string(), s.name.to_string()))
            .unwrap_or_else(|| {
                (
                    format!("Unknown ({})", self.set_id),
                    format!("未知({})", self.set_id),
                )
            });
        let (_, pri_lbl) = stat_label(self.pri_type);
        let prefix = if self.prefix_type > 0 && self.prefix_val > 0 {
            let (_, lbl) = stat_label(self.prefix_type);
            (
                format!("{} +{}", stat_label_en(self.prefix_type), self.prefix_val),
                format!("{lbl} +{}", self.prefix_val),
            )
        } else {
            (String::new(), String::new())
        };
        let subs = self
            .subs
            .iter()
            .map(|&(st, val, ench, grind)| {
                let (_, lbl) = stat_label(st);
                RuneSubDto {
                    r#type: st,
                    label: stat_label_en(st).to_string(),
                    zh_label: lbl.to_string(),
                    value: val + grind,
                    base: val,
                    grind,
                    enchanted: ench,
                }
            })
            .collect();
        RuneDto {
            rune_id: self.rune_id,
            slot: self.slot,
            set_id: self.set_id,
            set_name: set_name.0,
            zh_set_name: set_name.1,
            stars: self.stars,
            upgrade: self.upgrade,
            ancient: self.ancient,
            occupied_id: self.occupied_id,
            owner_name: owner_name.to_string(),
            pri_type: self.pri_type,
            pri_label: stat_label_en(self.pri_type).to_string(),
            zh_pri_label: pri_lbl.to_string(),
            pri_val: self.pri_val,
            pri_val_15: self.pri_val_at(true),
            prefix: prefix.0,
            zh_prefix: prefix.1,
            subs,
            efficiency: (self.efficiency * 100.0).round() / 100.0,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TowerBonuses {
    pub hp_pct: i32,
    pub atk_pct: i32,
    pub def_pct: i32,
    pub spd_pct: i32,
    pub cd: i32,
    pub fire_atk_pct: i32,
    pub water_atk_pct: i32,
    pub wind_atk_pct: i32,
    pub light_atk_pct: i32,
    pub dark_atk_pct: i32,
}

impl TowerBonuses {
    fn elemental_atk_pct(&self, element: &str) -> i32 {
        match element {
            "火" => self.fire_atk_pct,
            "水" => self.water_atk_pct,
            "风" => self.wind_atk_pct,
            "光" => self.light_atk_pct,
            "暗" => self.dark_atk_pct,
            _ => 0,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct GearEffectDto {
    pub label: String,
    pub zh_label: String,
    pub value: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct GearDto {
    pub kind: &'static str,
    pub zh_kind: &'static str,
    pub id: i64,
    pub occupied_id: i64,
    pub level: i32,
    pub effects: Vec<GearEffectDto>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RelicTarget {
    Atk,
    Def,
    Hp,
    DamageDealt,
    DamageTaken,
    RecoveryShield,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RelicSource {
    Atk,
    Def,
    Hp,
    Spd,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RelicBonus {
    pub target: RelicTarget,
    pub source: RelicSource,
    pub threshold: i32,
    pub pct: i32,
}

#[derive(Debug, Clone)]
pub struct Monster {
    pub unit_id: i64,
    pub master_id: i64,
    pub name: String,
    pub base_name: String,
    pub awakened_name: String,
    pub second_awakened_name: String,
    pub awaken_level: i32,
    pub image: String,
    pub archetype: String,
    pub roles: Vec<String>,
    pub element: String,
    pub stars: i32,
    pub level: i32,
    pub skill_levels: [i32; 3],
    pub base_hp: i32,
    pub base_atk: i32,
    pub base_def: i32,
    pub base_spd: i32,
    pub base_cr: i32,
    pub base_cd: i32,
    pub base_res: i32,
    pub base_acc: i32,
    pub equipped_rune_ids: Vec<i64>,
    pub gear_stats: StatVec,
    pub artifacts: Vec<GearDto>,
    pub relics: Vec<GearDto>,
    pub relic_bonuses: Vec<RelicBonus>,
    pub speed_up_effect_pct: i32,
}

#[derive(Debug, Clone, Serialize)]
pub struct BaseStatsDto {
    pub hp: i32,
    pub atk: i32,
    pub def: i32,
    pub spd: i32,
    pub cr: i32,
    pub cd: i32,
    pub res: i32,
    pub acc: i32,
}

#[derive(Debug, Clone, Serialize)]
pub struct BuildStats {
    pub hp: i32,
    pub atk: i32,
    pub def: i32,
    pub spd: i32,
    pub cr: i32,
    pub raw_cr: i32,
    pub cd: i32,
    pub res: i32,
    pub acc: i32,
    pub ehp: i64,
    pub dmg: i64,
    pub dmg_dealt_pct: i32,
    pub dmg_taken_reduction_pct: i32,
    pub recovery_shield_pct: i32,
    pub speed_up_effect_pct: i32,
    pub avg_eff: f64,
    pub active_sets: Vec<i32>,
    pub active_set_names: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct MonsterDto {
    pub unit_id: i64,
    pub master_id: i64,
    pub name: String,
    pub zh_name: String,
    pub en_name: String,
    pub base_name: String,
    pub zh_base_name: String,
    pub awakened_name: String,
    pub zh_awakened_name: String,
    pub second_awakened_name: String,
    pub zh_second_awakened_name: String,
    pub awaken_level: i32,
    pub image: String,
    pub archetype: String,
    pub roles: Vec<String>,
    pub element: String,
    pub stars: i32,
    pub base_stars: i32,
    pub level: i32,
    pub base: BaseStatsDto,
    pub equipped_count: usize,
    pub equipped_rune_ids: Vec<i64>,
    pub artifacts: Vec<GearDto>,
    pub relics: Vec<GearDto>,
    pub current: Option<BuildStats>,
    pub locked: bool,
}

impl Monster {
    pub fn to_dto(&self, current: Option<BuildStats>, locked: bool) -> MonsterDto {
        MonsterDto {
            unit_id: self.unit_id,
            master_id: self.master_id,
            name: monsters_db()
                .get(&self.master_id)
                .map(|e| e.en_name.clone())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| self.name.clone()),
            zh_name: self.name.clone(),
            en_name: monsters_db()
                .get(&self.master_id)
                .map(|e| e.en_name.clone())
                .unwrap_or_default(),
            base_name: monsters_db()
                .get(&self.master_id)
                .map(|e| {
                    let name = english_monster_name(&e.base_name);
                    if name.is_empty() {
                        e.en_name.clone()
                    } else {
                        name
                    }
                })
                .unwrap_or_default(),
            zh_base_name: self.base_name.clone(),
            awakened_name: monsters_db()
                .get(&self.master_id)
                .map(|e| {
                    let name = english_monster_name(&e.awakened_name);
                    if name.is_empty() {
                        e.en_name.clone()
                    } else {
                        name
                    }
                })
                .unwrap_or_default(),
            zh_awakened_name: self.awakened_name.clone(),
            second_awakened_name: monsters_db()
                .get(&self.master_id)
                .map(|e| english_monster_name(&e.second_awakened_name))
                .unwrap_or_default(),
            zh_second_awakened_name: self.second_awakened_name.clone(),
            awaken_level: self.awaken_level,
            image: self.image.clone(),
            archetype: self.archetype.clone(),
            roles: self.roles.clone(),
            element: self.element.clone(),
            stars: self.stars,
            base_stars: monsters_db()
                .get(&self.master_id)
                .map(|e| e.base_stars)
                .unwrap_or(self.stars),
            level: self.level,
            base: BaseStatsDto {
                hp: self.base_hp,
                atk: self.base_atk,
                def: self.base_def,
                spd: self.base_spd,
                cr: self.base_cr,
                cd: self.base_cd,
                res: self.base_res,
                acc: self.base_acc,
            },
            equipped_count: self.equipped_rune_ids.len(),
            equipped_rune_ids: self.equipped_rune_ids.clone(),
            artifacts: self.artifacts.clone(),
            relics: self.relics.clone(),
            current,
            locked,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct ShrineMonsterDto {
    pub master_id: i64,
    pub name: String,
    pub zh_name: String,
    pub en_name: String,
    pub base_name: String,
    pub zh_base_name: String,
    pub awakened_name: String,
    pub zh_awakened_name: String,
    pub second_awakened_name: String,
    pub zh_second_awakened_name: String,
    pub element: String,
    pub archetype: String,
    pub base_stars: i32,
    pub image: String,
    pub quantity: i64,
    pub roles: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct AccountData {
    pub wizard_name: String,
    pub wizard_id: i64,
    pub monsters: HashMap<i64, Monster>,
    pub runes: HashMap<i64, Rune>,
    pub artifacts: HashMap<i64, GearDto>,
    pub relics: HashMap<i64, GearDto>,
    pub shrine: Vec<ShrineMonsterDto>,
    pub source_file: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct AccountSummary {
    pub wizard_name: String,
    pub wizard_id: i64,
    pub monster_count: usize,
    pub shrine_kinds: usize,
    pub shrine_total: i64,
    pub rune_count: usize,
    pub equipped_runes: usize,
    pub storage_runes: usize,
    pub source_file: String,
}

impl AccountData {
    pub fn summary(&self) -> AccountSummary {
        let equipped = self.runes.values().filter(|r| r.occupied_id != 0).count();
        let shrine_total: i64 = self.shrine.iter().map(|s| s.quantity).sum();
        AccountSummary {
            wizard_name: self.wizard_name.clone(),
            wizard_id: self.wizard_id,
            monster_count: self.monsters.len(),
            shrine_kinds: self.shrine.len(),
            shrine_total,
            rune_count: self.runes.len(),
            equipped_runes: equipped,
            storage_runes: self.runes.len().saturating_sub(equipped),
            source_file: self.source_file.clone(),
        }
    }
}

fn calc_efficiency(
    stars: i32,
    prefix_type: i32,
    prefix_val: i32,
    subs: &[(i32, i32, bool, i32)],
) -> f64 {
    let mut total_ratio = 0.0;
    if prefix_val > 0 {
        if let Some((max_r, w)) = max_sub_roll_6(prefix_type) {
            total_ratio += (prefix_val as f64 / max_r) * w;
        }
    }
    for &(st, val, _ench, grind) in subs {
        if let Some((max_r, w)) = max_sub_roll_6(st) {
            total_ratio += ((val + grind) as f64 / max_r) * w;
        }
    }
    let main_factor = if stars >= 6 {
        1.0
    } else if stars == 5 {
        0.85
    } else {
        0.7
    };
    (((main_factor + total_ratio / 5.0) / 2.8) * 10000.0).round() / 100.0
}

fn parse_rune(raw: &Value, default_occupied: i64) -> Option<Rune> {
    let rune_id = raw.get("rune_id")?.as_i64()?;
    if rune_id == 0 {
        return None;
    }
    let raw_class = raw.get("class").and_then(|v| v.as_i64()).unwrap_or(6) as i32;
    let ancient = raw_class > 10;
    let stars = if ancient { raw_class - 10 } else { raw_class };
    let slot = raw.get("slot_no").and_then(|v| v.as_u64()).unwrap_or(1) as usize;
    let set_id = raw.get("set_id").and_then(|v| v.as_i64()).unwrap_or(1) as i32;
    let upgrade = raw
        .get("upgrade_curr")
        .and_then(|v| v.as_i64())
        .unwrap_or(0) as i32;
    let occupied_id = raw
        .get("occupied_id")
        .and_then(|v| v.as_i64())
        .filter(|&v| v != 0)
        .unwrap_or(default_occupied);

    let pri = raw.get("pri_eff").and_then(|v| v.as_array());
    let pri_type = pri
        .and_then(|a| a.first())
        .and_then(|v| v.as_i64())
        .unwrap_or(0) as i32;
    let pri_val = pri
        .and_then(|a| a.get(1))
        .and_then(|v| v.as_i64())
        .unwrap_or(0) as i32;

    let prefix = raw.get("prefix_eff").and_then(|v| v.as_array());
    let prefix_type = prefix
        .and_then(|a| a.first())
        .and_then(|v| v.as_i64())
        .unwrap_or(0) as i32;
    let prefix_val = prefix
        .and_then(|a| a.get(1))
        .and_then(|v| v.as_i64())
        .unwrap_or(0) as i32;

    let mut subs = Vec::new();
    if let Some(arr) = raw.get("sec_eff").and_then(|v| v.as_array()) {
        for item in arr {
            if let Some(sub) = item.as_array() {
                if sub.len() >= 2 {
                    let st = sub[0].as_i64().unwrap_or(0) as i32;
                    let val = sub[1].as_i64().unwrap_or(0) as i32;
                    let ench = sub.get(2).and_then(|v| v.as_i64()).unwrap_or(0) != 0;
                    let grind = sub.get(3).and_then(|v| v.as_i64()).unwrap_or(0) as i32;
                    subs.push((st, val, ench, grind));
                }
            }
        }
    }

    let efficiency = calc_efficiency(stars, prefix_type, prefix_val, &subs);
    let mut stats_cur = StatVec::default();
    let mut stats_15 = StatVec::default();
    stats_cur.add_stat(pri_type, pri_val);
    let p15 = if upgrade >= 15 {
        pri_val
    } else {
        pri_val.max(max_main_stat_15(stars, pri_type))
    };
    stats_15.add_stat(pri_type, p15);
    if prefix_type > 0 && prefix_val > 0 {
        stats_cur.add_stat(prefix_type, prefix_val);
        stats_15.add_stat(prefix_type, prefix_val);
    }
    for &(st, val, _ench, grind) in &subs {
        stats_cur.add_stat(st, val + grind);
        stats_15.add_stat(st, val + grind);
    }

    Some(Rune {
        rune_id,
        slot,
        set_id,
        stars,
        upgrade,
        ancient,
        occupied_id,
        pri_type,
        pri_val,
        prefix_type,
        prefix_val,
        subs,
        efficiency,
        stats_cur,
        stats_15,
    })
}

pub fn parse_account_value(data: &Value, source_file: &str) -> Result<AccountData, String> {
    let units = data
        .get("unit_list")
        .and_then(|v| v.as_array())
        .ok_or_else(|| "无效的魔灵召唤账号 JSON（unit_list 必须是数组）".to_string())?;
    let db = monsters_db();
    let wizard = data.get("wizard_info");
    let wizard_name = wizard
        .and_then(|w| w.get("wizard_name"))
        .and_then(|v| v.as_str())
        .unwrap_or("未知召唤师")
        .to_string();
    let wizard_id = wizard
        .and_then(|w| w.get("wizard_id"))
        .and_then(|v| v.as_i64())
        .unwrap_or(0);

    let mut runes = HashMap::new();
    if let Some(arr) = data.get("runes").and_then(|v| v.as_array()) {
        for raw_r in arr {
            if let Some(r) = parse_rune(raw_r, 0) {
                runes.insert(r.rune_id, r);
            }
        }
    }

    let mut artifact_inventory = HashMap::new();
    if let Some(arr) = data.get("artifacts").and_then(|v| v.as_array()) {
        for raw_a in arr {
            if let Some((dto, _, _)) = parse_artifact(raw_a) {
                artifact_inventory.insert(dto.id, dto);
            }
        }
    }
    let mut relic_inventory = HashMap::new();
    if let Some(arr) = data.get("relics").and_then(|v| v.as_array()) {
        for raw_r in arr {
            if let Some((dto, _, _)) = parse_relic(raw_r) {
                relic_inventory.insert(dto.id, dto);
            }
        }
    }

    let mut monsters = HashMap::new();
    for raw_u in units {
        let Some(uid) = raw_u.get("unit_id").and_then(|v| v.as_i64()) else {
            continue;
        };
        let master_id = raw_u
            .get("unit_master_id")
            .and_then(|v| v.as_i64())
            .unwrap_or(0);
        let attr = raw_u.get("attribute").and_then(|v| v.as_i64()).unwrap_or(0) as i32;
        let elem = element_zh(attr).to_string();

        let mut eq_ids = Vec::new();
        if let Some(r_val) = raw_u.get("runes") {
            let iter: Vec<&Value> = if let Some(arr) = r_val.as_array() {
                arr.iter().collect()
            } else if let Some(obj) = r_val.as_object() {
                obj.values().collect()
            } else {
                Vec::new()
            };
            for raw_r in iter {
                if let Some(mut r) = parse_rune(raw_r, uid) {
                    r.occupied_id = uid;
                    eq_ids.push(r.rune_id);
                    runes.insert(r.rune_id, r);
                }
            }
        }

        let mut gear_stats = StatVec::default();
        let mut artifacts = Vec::new();
        let mut relics = Vec::new();
        let mut relic_bonuses = Vec::new();
        let mut speed_up_effect_pct = 0;
        if let Some(arr) = raw_u.get("artifacts").and_then(|v| v.as_array()) {
            for raw_a in arr {
                if let Some((mut dto, stats, spd_up)) = parse_artifact(raw_a) {
                    if dto.occupied_id == 0 {
                        dto.occupied_id = uid;
                    }
                    artifact_inventory.insert(dto.id, dto.clone());
                    gear_stats.hp_flat += stats.hp_flat;
                    gear_stats.hp_pct += stats.hp_pct;
                    gear_stats.atk_flat += stats.atk_flat;
                    gear_stats.atk_pct += stats.atk_pct;
                    gear_stats.def_flat += stats.def_flat;
                    gear_stats.def_pct += stats.def_pct;
                    gear_stats.spd += stats.spd;
                    gear_stats.cr += stats.cr;
                    gear_stats.cd += stats.cd;
                    gear_stats.res += stats.res;
                    gear_stats.acc += stats.acc;
                    speed_up_effect_pct += spd_up;
                    artifacts.push(dto);
                }
            }
        }
        if let Some(arr) = raw_u.get("relics").and_then(|v| v.as_array()) {
            for raw_r in arr {
                if let Some((mut dto, stats, bonus)) = parse_relic(raw_r) {
                    if dto.occupied_id == 0 {
                        dto.occupied_id = uid;
                    }
                    relic_inventory.insert(dto.id, dto.clone());
                    gear_stats.hp_flat += stats.hp_flat;
                    gear_stats.hp_pct += stats.hp_pct;
                    gear_stats.atk_flat += stats.atk_flat;
                    gear_stats.atk_pct += stats.atk_pct;
                    gear_stats.def_flat += stats.def_flat;
                    gear_stats.def_pct += stats.def_pct;
                    gear_stats.spd += stats.spd;
                    gear_stats.cr += stats.cr;
                    gear_stats.cd += stats.cd;
                    gear_stats.res += stats.res;
                    gear_stats.acc += stats.acc;
                    if let Some(bonus) = bonus {
                        relic_bonuses.push(bonus);
                    }
                    relics.push(dto);
                }
            }
        }

        let db_entry = db.get(&master_id);
        let name = db_entry
            .map(|e| e.name.clone())
            .unwrap_or_else(|| format!("{elem}系魔灵 #{master_id}"));
        let base_name = db_entry
            .map(|e| e.base_name.clone())
            .unwrap_or_else(|| name.clone());
        let awakened_name = db_entry
            .map(|e| e.awakened_name.clone())
            .unwrap_or_default();
        let second_awakened_name = db_entry
            .map(|e| e.second_awakened_name.clone())
            .unwrap_or_default();
        let awaken_level = db_entry.map(|e| e.awaken_level).unwrap_or(0);
        let image = db_entry.map(|e| e.image.clone()).unwrap_or_default();
        let archetype = db_entry.map(|e| e.archetype.clone()).unwrap_or_default();
        let roles = db_entry.map(|e| e.roles.clone()).unwrap_or_default();
        let mut skill_levels = [1, 1, 1];
        if let Some(skills) = raw_u.get("skills").and_then(Value::as_array) {
            for (index, skill) in skills.iter().take(3).enumerate() {
                if let Some(level) = skill.get(1).and_then(Value::as_i64) {
                    skill_levels[index] = level as i32;
                }
            }
        }

        let mon = Monster {
            unit_id: uid,
            master_id,
            name,
            base_name,
            awakened_name,
            second_awakened_name,
            awaken_level,
            image,
            archetype,
            roles,
            element: elem,
            stars: raw_u.get("class").and_then(|v| v.as_i64()).unwrap_or(1) as i32,
            level: raw_u
                .get("unit_level")
                .and_then(|v| v.as_i64())
                .unwrap_or(1) as i32,
            skill_levels,
            base_hp: raw_u.get("con").and_then(|v| v.as_i64()).unwrap_or(0) as i32 * 15,
            base_atk: raw_u.get("atk").and_then(|v| v.as_i64()).unwrap_or(0) as i32,
            base_def: raw_u.get("def").and_then(|v| v.as_i64()).unwrap_or(0) as i32,
            base_spd: raw_u.get("spd").and_then(|v| v.as_i64()).unwrap_or(0) as i32,
            base_cr: raw_u
                .get("critical_rate")
                .and_then(|v| v.as_i64())
                .unwrap_or(15) as i32,
            base_cd: raw_u
                .get("critical_damage")
                .and_then(|v| v.as_i64())
                .unwrap_or(50) as i32,
            base_res: raw_u.get("resist").and_then(|v| v.as_i64()).unwrap_or(15) as i32,
            base_acc: raw_u.get("accuracy").and_then(|v| v.as_i64()).unwrap_or(0) as i32,
            equipped_rune_ids: eq_ids,
            gear_stats,
            artifacts,
            relics,
            relic_bonuses,
            speed_up_effect_pct,
        };
        monsters.insert(uid, mon);
    }

    let shrine = parse_shrine_list(data.get("unit_storage_list"));

    Ok(AccountData {
        wizard_name,
        wizard_id,
        monsters,
        runes,
        artifacts: artifact_inventory,
        relics: relic_inventory,
        shrine,
        source_file: source_file.to_string(),
    })
}

pub fn effect_pair(raw: Option<&Value>) -> Option<(i32, f64)> {
    let arr = raw?.as_array()?;
    let effect_type = arr.first()?.as_i64()? as i32;
    let value = arr.get(1)?.as_f64()?;
    Some((effect_type, value))
}

fn format_effect_value(value: f64) -> String {
    if (value - value.round()).abs() < 0.000001 {
        format!("{}", value.round() as i64)
    } else {
        format!("{value:.1}")
    }
}

fn artifact_effect_label(effect_type: i32) -> String {
    artifact_effect_labels(effect_type).0.to_string()
}

fn artifact_effect_labels(effect_type: i32) -> (&'static str, &'static str) {
    let (label, en) = match effect_type {
        200 => (
            "损失体力比例增加攻击（上限）",
            "ATK increased by missing HP (max)",
        ),
        201 => (
            "损失体力比例增加防御（上限）",
            "DEF increased by missing HP (max)",
        ),
        202 => (
            "损失体力比例增加速度（上限）",
            "SPD increased by missing HP (max)",
        ),
        203 => ("无法行动时速度增加", "SPD increased while unable to act"),
        204 => ("攻击增加效果提升", "ATK buff effect increased"),
        205 => ("防御增加效果提升", "DEF buff effect increased"),
        206 => ("速度增加效果提升", "SPD buff effect increased"),
        207 => ("暴击率增加效果提升", "CRI Rate buff effect increased"),
        208 => ("反击伤害增加", "Counterattack damage increased"),
        209 => ("协同攻击伤害增加", "Collaborative attack damage increased"),
        210 => ("炸弹伤害增加", "Bomb damage increased"),
        211 => ("反射伤害增加", "Reflected damage increased"),
        212 => ("粉碎击伤害增加", "Crushing hit damage increased"),
        213 => (
            "无法行动时受到伤害减少",
            "Damage taken reduced while unable to act",
        ),
        214 => ("受到暴击伤害减少", "CRI Damage taken reduced"),
        215 => ("生命吸取", "Life drain"),
        216 => ("复活时体力增加", "HP increased on revival"),
        217 => ("复活时攻击条增加", "Attack bar increased on revival"),
        218 => ("按体力比例造成额外伤害", "Extra damage proportional to HP"),
        219 => ("按攻击比例造成额外伤害", "Extra damage proportional to ATK"),
        220 => ("按防御比例造成额外伤害", "Extra damage proportional to DEF"),
        221 => ("按速度比例造成额外伤害", "Extra damage proportional to SPD"),
        222 => (
            "敌方体力较高时暴击伤害增加（上限）",
            "CRI Dmg increased against high-HP enemies (max)",
        ),
        223 => (
            "敌方体力较低时暴击伤害增加（上限）",
            "CRI Dmg increased against low-HP enemies (max)",
        ),
        224 => (
            "自身回合单体技能暴击伤害增加",
            "Single-target skill CRI Dmg increased on your turn",
        ),
        225 => (
            "反击/协同攻击伤害增加",
            "Counter/collaborative attack damage increased",
        ),
        226 => ("攻击/防御增加效果提升", "ATK/DEF buff effects increased"),
        300 => ("对火属性伤害增加", "Damage to Fire increased"),
        301 => ("对水属性伤害增加", "Damage to Water increased"),
        302 => ("对风属性伤害增加", "Damage to Wind increased"),
        303 => ("对光属性伤害增加", "Damage to Light increased"),
        304 => ("对暗属性伤害增加", "Damage to Dark increased"),
        305 => ("受到火属性伤害减少", "Fire damage taken reduced"),
        306 => ("受到水属性伤害减少", "Water damage taken reduced"),
        307 => ("受到风属性伤害减少", "Wind damage taken reduced"),
        308 => ("受到光属性伤害减少", "Light damage taken reduced"),
        309 => ("受到暗属性伤害减少", "Dark damage taken reduced"),
        400 => ("1技能暴击伤害增加", "Skill 1 CRI Dmg increased"),
        401 => ("2技能暴击伤害增加", "Skill 2 CRI Dmg increased"),
        402 => ("3技能暴击伤害增加", "Skill 3 CRI Dmg increased"),
        403 => ("4技能暴击伤害增加", "Skill 4 CRI Dmg increased"),
        404 => ("1技能恢复量增加", "Skill 1 healing increased"),
        405 => ("2技能恢复量增加", "Skill 2 healing increased"),
        406 => ("3技能恢复量增加", "Skill 3 healing increased"),
        407 => ("1技能命中增加", "Skill 1 accuracy increased"),
        408 => ("2技能命中增加", "Skill 2 accuracy increased"),
        409 => ("3技能命中增加", "Skill 3 accuracy increased"),
        410 => ("3/4技能暴击伤害增加", "Skill 3/4 CRI Dmg increased"),
        411 => ("首次攻击暴击伤害增加", "First attack CRI Dmg increased"),
        _ => ("未识别神器效果", "Unknown artifact effect"),
    };
    (label, en)
}

fn relic_unique_bonus(effect_type: i32, threshold: i32, pct: i32) -> Option<RelicBonus> {
    if threshold <= 0 || pct <= 0 {
        return None;
    }
    let (target, source) = match effect_type {
        1 => (RelicTarget::DamageDealt, RelicSource::Atk),
        2 => (RelicTarget::DamageDealt, RelicSource::Def),
        3 => (RelicTarget::DamageDealt, RelicSource::Hp),
        4 => (RelicTarget::DamageTaken, RelicSource::Atk),
        5 => (RelicTarget::DamageTaken, RelicSource::Def),
        6 => (RelicTarget::DamageTaken, RelicSource::Hp),
        7 => (RelicTarget::RecoveryShield, RelicSource::Hp),
        8 => (RelicTarget::Def, RelicSource::Atk),
        9 => (RelicTarget::Def, RelicSource::Spd),
        10 => (RelicTarget::Atk, RelicSource::Def),
        11 => (RelicTarget::Hp, RelicSource::Spd),
        12 => (RelicTarget::Def, RelicSource::Hp),
        13 => (RelicTarget::Hp, RelicSource::Atk),
        14 => (RelicTarget::Atk, RelicSource::Spd),
        15 => (RelicTarget::Hp, RelicSource::Def),
        16 => (RelicTarget::Atk, RelicSource::Hp),
        _ => return None,
    };
    Some(RelicBonus {
        target,
        source,
        threshold,
        pct,
    })
}

fn relic_unique_labels(bonus: RelicBonus) -> (String, String) {
    let source = match bonus.source {
        RelicSource::Atk => "攻击",
        RelicSource::Def => "防御",
        RelicSource::Hp => "最大体力",
        RelicSource::Spd => "速度",
    };
    let target = match bonus.target {
        RelicTarget::Atk => "攻击增加",
        RelicTarget::Def => "防御增加",
        RelicTarget::Hp => "最大体力增加",
        RelicTarget::DamageDealt => "造成伤害增加",
        RelicTarget::DamageTaken => "受到伤害减少",
        RelicTarget::RecoveryShield => "恢复/护盾量增加",
    };
    let en_source = match bonus.source {
        RelicSource::Atk => "ATK",
        RelicSource::Def => "DEF",
        RelicSource::Hp => "max HP",
        RelicSource::Spd => "SPD",
    };
    let en_target = match bonus.target {
        RelicTarget::Atk => "ATK increased",
        RelicTarget::Def => "DEF increased",
        RelicTarget::Hp => "max HP increased",
        RelicTarget::DamageDealt => "damage dealt increased",
        RelicTarget::DamageTaken => "damage taken reduced",
        RelicTarget::RecoveryShield => "healing/shield increased",
    };
    (
        format!(
            "战斗开始时每 {} {source}，{target} {}%",
            bonus.threshold, bonus.pct
        ),
        format!(
            "At battle start, per {threshold} {en_source}: {en_target} by {pct}%",
            threshold = bonus.threshold,
            pct = bonus.pct
        ),
    )
}

fn parse_artifact(raw: &Value) -> Option<(GearDto, StatVec, i32)> {
    let id = raw.get("rid").and_then(|v| v.as_i64())?;
    let (pri_type, pri_value) = effect_pair(raw.get("pri_effect"))?;
    let mut stats = StatVec::default();
    let pri_label = match pri_type {
        100 => {
            stats.hp_flat = pri_value.round() as i32;
            "体力"
        }
        101 => {
            stats.atk_flat = pri_value.round() as i32;
            "攻击"
        }
        102 => {
            stats.def_flat = pri_value.round() as i32;
            "防御"
        }
        _ => "未识别主属性",
    };
    let mut effects = vec![GearEffectDto {
        label: match pri_type {
            100 => "HP".into(),
            101 => "ATK".into(),
            102 => "DEF".into(),
            _ => "Unknown main stat".into(),
        },
        zh_label: pri_label.into(),
        value: format_effect_value(pri_value),
    }];
    let mut speed_up_effect_pct = 0;
    if let Some(secs) = raw.get("sec_effects").and_then(|v| v.as_array()) {
        for sec in secs {
            if let Some((effect_type, value)) = effect_pair(Some(sec)) {
                effects.push(GearEffectDto {
                    label: artifact_effect_labels(effect_type).1.into(),
                    zh_label: artifact_effect_label(effect_type),
                    value: format_effect_value(value),
                });
                if effect_type == 206 {
                    speed_up_effect_pct += value.round() as i32;
                }
            }
        }
    }
    Some((
        GearDto {
            kind: "Artifact",
            zh_kind: "神器",
            id,
            occupied_id: raw.get("occupied_id").and_then(|v| v.as_i64()).unwrap_or(0),
            level: raw.get("level").and_then(|v| v.as_i64()).unwrap_or(0) as i32,
            effects,
        },
        stats,
        speed_up_effect_pct,
    ))
}

fn parse_relic(raw: &Value) -> Option<(GearDto, StatVec, Option<RelicBonus>)> {
    let id = raw.get("rid").and_then(|v| v.as_i64())?;
    let (pri_type, pri_value) = effect_pair(raw.get("pri_effect"))?;
    let mut stats = StatVec::default();
    let pri_label = match pri_type {
        100 => {
            stats.hp_pct = pri_value.round() as i32;
            "体力%"
        }
        101 => {
            stats.atk_pct = pri_value.round() as i32;
            "攻击%"
        }
        102 => {
            stats.def_pct = pri_value.round() as i32;
            "防御%"
        }
        _ => "未识别主属性",
    };
    let mut effects = vec![GearEffectDto {
        label: match pri_type {
            100 => "HP".into(),
            101 => "ATK".into(),
            102 => "DEF".into(),
            _ => "Unknown main stat".into(),
        },
        zh_label: pri_label.into(),
        value: format_effect_value(pri_value),
    }];
    let mut bonus = None;
    if let Some((effect_type, threshold)) = effect_pair(raw.get("sec_effect")) {
        let pct = raw
            .get("sec_effect")
            .and_then(|v| v.as_array())
            .and_then(|a| a.get(2))
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0)
            .round() as i32;
        bonus = relic_unique_bonus(effect_type, threshold.round() as i32, pct);
        let label = bonus
            .map(|b| relic_unique_labels(b).0)
            .unwrap_or_else(|| format!("未识别遗物效果（{effect_type}）"));
        let (label, en_label) = bonus
            .map(relic_unique_labels)
            .unwrap_or_else(|| (label, format!("Unknown relic effect ({effect_type})")));
        effects.push(GearEffectDto {
            label: en_label,
            zh_label: label,
            value: format_effect_value(threshold),
        });
    }
    Some((
        GearDto {
            kind: "Relic",
            zh_kind: "遗物",
            id,
            occupied_id: raw.get("occupied_id").and_then(|v| v.as_i64()).unwrap_or(0),
            level: raw
                .get("upgrade_curr")
                .and_then(|v| v.as_i64())
                .unwrap_or(0) as i32,
            effects,
        },
        stats,
        bonus,
    ))
}

fn parse_shrine_list(val: Option<&Value>) -> Vec<ShrineMonsterDto> {
    let Some(arr) = val.and_then(|v| v.as_array()) else {
        return Vec::new();
    };
    let db = monsters_db();
    let mut out = Vec::new();
    for item in arr {
        let Some(mid) = item.get("unit_master_id").and_then(|v| v.as_i64()) else {
            continue;
        };
        let qty = item.get("quantity").and_then(|v| v.as_i64()).unwrap_or(1);
        if qty <= 0 {
            continue;
        }
        let e = db.get(&mid);
        out.push(ShrineMonsterDto {
            master_id: mid,
            name: e
                .map(|x| x.en_name.clone())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| format!("Monster #{mid}")),
            zh_name: e
                .map(|x| x.name.clone())
                .unwrap_or_else(|| format!("魔灵 #{mid}")),
            en_name: e.map(|x| x.en_name.clone()).unwrap_or_default(),
            base_name: e
                .map(|x| english_monster_name(&x.base_name))
                .unwrap_or_default(),
            zh_base_name: e.map(|x| x.base_name.clone()).unwrap_or_default(),
            awakened_name: e
                .map(|x| english_monster_name(&x.awakened_name))
                .unwrap_or_default(),
            zh_awakened_name: e.map(|x| x.awakened_name.clone()).unwrap_or_default(),
            second_awakened_name: e
                .map(|x| english_monster_name(&x.second_awakened_name))
                .unwrap_or_default(),
            zh_second_awakened_name: e
                .map(|x| x.second_awakened_name.clone())
                .unwrap_or_default(),
            element: e
                .map(|x| x.element.clone())
                .unwrap_or_else(|| "未知".to_string()),
            archetype: e.map(|x| x.archetype.clone()).unwrap_or_default(),
            base_stars: e.map(|x| x.base_stars).unwrap_or(1),
            image: e.map(|x| x.image.clone()).unwrap_or_default(),
            quantity: qty,
            roles: e.map(|x| x.roles.clone()).unwrap_or_default(),
        });
    }
    out.sort_by(|a, b| b.base_stars.cmp(&a.base_stars).then(a.name.cmp(&b.name)));
    out
}

pub fn load_account_file(path: &Path) -> Result<AccountData, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("读取文件失败: {e}"))?;
    let val: Value = serde_json::from_str(&text).map_err(|e| format!("JSON 解析失败: {e}"))?;
    parse_account_value(&val, &path.to_string_lossy())
}

pub fn compute_build_stats(
    mon: &Monster,
    runes: &[&Rune],
    simulate_15: bool,
    towers: &TowerBonuses,
) -> BuildStats {
    let mut counts: [(i32, usize); 6] = [(0, 0); 6];
    let mut count_len = 0usize;
    let mut intangible_count = 0usize;

    let mut hp_flat = mon.gear_stats.hp_flat;
    let mut hp_pct = mon.gear_stats.hp_pct;
    let mut atk_flat = mon.gear_stats.atk_flat;
    let mut atk_pct = mon.gear_stats.atk_pct;
    let mut def_flat = mon.gear_stats.def_flat;
    let mut def_pct = mon.gear_stats.def_pct;
    let mut spd_flat = mon.gear_stats.spd;
    let mut cr = mon.gear_stats.cr;
    let mut cd = mon.gear_stats.cd;
    let mut res = mon.gear_stats.res;
    let mut acc = mon.gear_stats.acc;
    let mut eff_sum = 0.0;

    for &r in runes {
        if r.set_id == INTANGIBLE_SET_ID {
            intangible_count += 1;
        } else {
            let mut found = false;
            for item in &mut counts[..count_len] {
                if item.0 == r.set_id {
                    item.1 += 1;
                    found = true;
                    break;
                }
            }
            if !found && count_len < 6 {
                counts[count_len] = (r.set_id, 1);
                count_len += 1;
            }
        }
        let sv = if simulate_15 {
            &r.stats_15
        } else {
            &r.stats_cur
        };
        hp_flat += sv.hp_flat;
        hp_pct += sv.hp_pct;
        atk_flat += sv.atk_flat;
        atk_pct += sv.atk_pct;
        def_flat += sv.def_flat;
        def_pct += sv.def_pct;
        spd_flat += sv.spd;
        cr += sv.cr;
        cd += sv.cd;
        res += sv.res;
        acc += sv.acc;
        eff_sum += r.efficiency;
    }

    if intangible_count >= 1 {
        let mut completed = false;
        for item in &mut counts[..count_len] {
            if let Some(info) = get_set_info(item.0) {
                if info.pieces == 4 && item.1 == 3 {
                    item.1 = 4;
                    completed = true;
                    break;
                }
            }
        }
        if !completed {
            for item in &mut counts[..count_len] {
                if let Some(info) = get_set_info(item.0) {
                    if info.pieces == 2 && (item.1 % 2 == 1) {
                        item.1 += 1;
                        break;
                    }
                }
            }
        }
    }

    let mut active_sets = Vec::new();
    let mut active_set_names = Vec::new();
    let mut set_hp_pct = 0;
    let mut set_atk_pct = 0;
    let mut set_def_pct = 0;
    let mut set_spd_pct = 0;
    let mut set_cr = 0;
    let mut set_cd = 0;
    let mut set_res = 0;
    let mut set_acc = 0;

    for &(sid, cnt) in &counts[..count_len] {
        if let Some(info) = get_set_info(sid) {
            let num = cnt / info.pieces;
            for _ in 0..num {
                active_sets.push(sid);
                active_set_names.push(info.name.to_string());
                match info.bonus_stat {
                    Some("hp_pct") => set_hp_pct += info.bonus_val,
                    Some("atk_pct") => set_atk_pct += info.bonus_val,
                    Some("def_pct") => set_def_pct += info.bonus_val,
                    Some("spd_pct") => set_spd_pct += info.bonus_val,
                    Some("cr") => set_cr += info.bonus_val,
                    Some("cd") => set_cd += info.bonus_val,
                    Some("res") => set_res += info.bonus_val,
                    Some("acc") => set_acc += info.bonus_val,
                    _ => {}
                }
            }
        }
    }

    let mut total_hp = mon.base_hp
        + ((mon.base_hp as f64 * (hp_pct + set_hp_pct + towers.hp_pct) as f64) / 100.0).ceil()
            as i32
        + hp_flat;
    let mut total_atk = mon.base_atk
        + ((mon.base_atk as f64
            * (atk_pct + set_atk_pct + towers.atk_pct + towers.elemental_atk_pct(&mon.element))
                as f64)
            / 100.0)
            .ceil() as i32
        + atk_flat;
    let mut total_def = mon.base_def
        + ((mon.base_def as f64 * (def_pct + set_def_pct + towers.def_pct) as f64) / 100.0).ceil()
            as i32
        + def_flat;
    let total_spd = mon.base_spd
        + ((mon.base_spd as f64 * (set_spd_pct + towers.spd_pct) as f64) / 100.0).ceil() as i32
        + spd_flat;
    let raw_cr = mon.base_cr + cr + set_cr;
    let total_cr = raw_cr.min(100);
    let total_cd = mon.base_cd + cd + set_cd + towers.cd;
    let total_res = (mon.base_res + res + set_res).min(100);
    let total_acc = (mon.base_acc + acc + set_acc).min(100);

    let mut hp_relic_pct = 0;
    let mut atk_relic_pct = 0;
    let mut def_relic_pct = 0;
    let mut dmg_dealt_pct = 0;
    let mut dmg_taken_reduction_pct = 0;
    let mut recovery_shield_pct = 0;
    for bonus in &mon.relic_bonuses {
        let source = match bonus.source {
            RelicSource::Atk => total_atk,
            RelicSource::Def => total_def,
            RelicSource::Hp => total_hp,
            RelicSource::Spd => total_spd,
        };
        let steps = source / bonus.threshold;
        let amount = steps * bonus.pct;
        match bonus.target {
            RelicTarget::Atk => atk_relic_pct += amount,
            RelicTarget::Def => def_relic_pct += amount,
            RelicTarget::Hp => hp_relic_pct += amount,
            RelicTarget::DamageDealt => dmg_dealt_pct += amount,
            RelicTarget::DamageTaken => dmg_taken_reduction_pct += amount,
            RelicTarget::RecoveryShield => recovery_shield_pct += amount,
        }
    }
    if hp_relic_pct > 0 {
        total_hp = (total_hp as f64 * (1.0 + hp_relic_pct as f64 / 100.0)).ceil() as i32;
    }
    if atk_relic_pct > 0 {
        total_atk = (total_atk as f64 * (1.0 + atk_relic_pct as f64 / 100.0)).ceil() as i32;
    }
    if def_relic_pct > 0 {
        total_def = (total_def as f64 * (1.0 + def_relic_pct as f64 / 100.0)).ceil() as i32;
    }
    dmg_taken_reduction_pct = dmg_taken_reduction_pct.min(99);

    let mitigation = (1.0 - dmg_taken_reduction_pct as f64 / 100.0).max(0.01);
    let ehp = ((total_hp as f64 * (1140.0 + 3.5 * total_def as f64) / 1000.0) / mitigation).round()
        as i64;
    let dmg = ((total_atk as f64 * (1.0 + (total_cr as f64 / 100.0) * (total_cd as f64 / 100.0)))
        * (1.0 + dmg_dealt_pct as f64 / 100.0))
        .round() as i64;
    let avg_eff = if runes.is_empty() {
        0.0
    } else {
        ((eff_sum / runes.len() as f64) * 100.0).round() / 100.0
    };

    BuildStats {
        hp: total_hp,
        atk: total_atk,
        def: total_def,
        spd: total_spd,
        cr: total_cr,
        raw_cr,
        cd: total_cd,
        res: total_res,
        acc: total_acc,
        ehp,
        dmg,
        dmg_dealt_pct,
        dmg_taken_reduction_pct,
        recovery_shield_pct,
        speed_up_effect_pct: mon.speed_up_effect_pct,
        avg_eff,
        active_sets,
        active_set_names,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_monster(element: &str) -> Monster {
        Monster {
            unit_id: 1,
            master_id: 1,
            name: "测试魔灵".into(),
            base_name: "测试魔灵".into(),
            awakened_name: String::new(),
            second_awakened_name: String::new(),
            awaken_level: 0,
            image: String::new(),
            archetype: String::new(),
            roles: Vec::new(),
            element: element.into(),
            stars: 6,
            level: 40,
            skill_levels: [1, 1, 1],
            base_hp: 1000,
            base_atk: 500,
            base_def: 300,
            base_spd: 100,
            base_cr: 15,
            base_cd: 50,
            base_res: 15,
            base_acc: 0,
            equipped_rune_ids: Vec::new(),
            gear_stats: StatVec::default(),
            artifacts: Vec::new(),
            relics: Vec::new(),
            relic_bonuses: Vec::new(),
            speed_up_effect_pct: 0,
        }
    }

    #[test]
    fn account_parser_preserves_skill_levels() {
        let raw = serde_json::json!({
            "wizard_info": { "wizard_name": "tester", "wizard_id": 1 },
            "unit_list": [{
                "unit_id": 1,
                "unit_master_id": 14511,
                "attribute": 1,
                "class": 6,
                "unit_level": 40,
                "skills": [[3201, 1], [3206, 2], [3211, 3]]
            }],
            "runes": []
        });

        let account = parse_account_value(&raw, "test").unwrap();
        assert_eq!(account.monsters[&1].skill_levels, [1, 2, 3]);
    }

    #[test]
    fn english_dto_names_come_from_database_not_chinese_storage_names() {
        let raw = serde_json::json!({
            "wizard_info": { "wizard_name": "tester" },
            "unit_list": [{
                "unit_id": 1, "unit_master_id": 14511, "attribute": 4,
                "class": 6, "unit_level": 40
            }],
            "unit_storage_list": [{"unit_master_id": 14511, "quantity": 2}]
        });
        let account = parse_account_value(&raw, "test").unwrap();
        let entry = monsters_db().get(&14511).unwrap();
        assert!(!entry.en_name.is_empty());
        assert_ne!(entry.en_name, entry.name);
        let owned = account.monsters[&1].to_dto(None, false);
        assert_eq!(owned.name, entry.en_name);
        assert_eq!(owned.zh_name, entry.name);
        assert!(account.shrine[0].name.chars().all(|c| c.is_ascii()));
        assert_eq!(account.shrine[0].zh_name, entry.name);
    }

    #[test]
    fn rune_and_gear_dtos_expose_bilingual_labels() {
        let raw = serde_json::json!({
            "unit_list": [{"unit_id": 1, "unit_master_id": 1, "attribute": 2,
                "class": 6, "unit_level": 40,
                "artifacts": [{"rid": 10, "pri_effect": [100, 1500],
                    "sec_effects": [[206, 6]]}],
                "relics": [{"rid": 20, "pri_effect": [101, 10],
                    "sec_effect": [14, 300, 2]}]
            }],
            "runes": [{"rune_id": 10, "slot_no": 1, "set_id": 3,
                "class": 6, "pri_eff": [8, 6], "sec_eff": [[9, 5, 0, 0]]}]
        });
        let account = parse_account_value(&raw, "test").unwrap();
        let rune = account.runes[&10].to_dto("tester");
        assert_eq!(rune.set_name, "Swift");
        assert_eq!(rune.zh_set_name, "迅速");
        assert_eq!(rune.pri_label, "SPD");
        assert_eq!(rune.zh_pri_label, "速度");
        assert_eq!(rune.subs[0].label, "CRI Rate");
        assert_eq!(account.monsters[&1].artifacts[0].kind, "Artifact");
        assert_eq!(account.monsters[&1].relics[0].kind, "Relic");
        assert!(account.monsters[&1].artifacts[0].effects[1]
            .label
            .contains("SPD"));
    }

    #[test]
    fn codex_reports_natural_stars_not_awakened_stars() {
        for (master_id, expected) in [(14712, 4), (11811, 4), (23015, 5)] {
            let entry = monsters_db()
                .get(&master_id)
                .unwrap_or_else(|| panic!("missing monster {master_id}"));
            assert_eq!(
                entry.base_stars, expected,
                "wrong natural stars for {master_id}"
            );
        }
        assert!(monsters_db()
            .values()
            .all(|m| (1..=5).contains(&m.base_stars)));
    }

    #[test]
    fn tower_bonuses_apply_to_all_stats_and_matching_element() {
        let towers = TowerBonuses {
            hp_pct: 20,
            atk_pct: 20,
            def_pct: 20,
            spd_pct: 15,
            cd: 25,
            fire_atk_pct: 21,
            water_atk_pct: 7,
            ..Default::default()
        };
        let fire = compute_build_stats(&test_monster("火"), &[], false, &towers);
        assert_eq!(fire.hp, 1200);
        assert_eq!(fire.atk, 705);
        assert_eq!(fire.def, 360);
        assert_eq!(fire.spd, 115);
        assert_eq!(fire.cd, 75);

        let water = compute_build_stats(&test_monster("水"), &[], false, &towers);
        assert_eq!(water.atk, 635);
    }

    #[test]
    fn relic_unique_mapping_covers_all_categories() {
        let cases = [
            (1, 2500, 1, RelicTarget::DamageDealt, RelicSource::Atk),
            (2, 2500, 1, RelicTarget::DamageDealt, RelicSource::Def),
            (3, 45000, 1, RelicTarget::DamageDealt, RelicSource::Hp),
            (4, 2500, 1, RelicTarget::DamageTaken, RelicSource::Atk),
            (5, 2500, 1, RelicTarget::DamageTaken, RelicSource::Def),
            (6, 27000, 1, RelicTarget::DamageTaken, RelicSource::Hp),
            (7, 27000, 2, RelicTarget::RecoveryShield, RelicSource::Hp),
            (8, 2500, 2, RelicTarget::Def, RelicSource::Atk),
            (9, 200, 2, RelicTarget::Def, RelicSource::Spd),
            (10, 2500, 2, RelicTarget::Atk, RelicSource::Def),
            (11, 200, 2, RelicTarget::Hp, RelicSource::Spd),
            (12, 36000, 2, RelicTarget::Def, RelicSource::Hp),
            (13, 2000, 2, RelicTarget::Hp, RelicSource::Atk),
            (14, 300, 2, RelicTarget::Atk, RelicSource::Spd),
            (15, 2000, 2, RelicTarget::Hp, RelicSource::Def),
            (16, 45000, 2, RelicTarget::Atk, RelicSource::Hp),
        ];
        for (effect_type, threshold, pct, target, source) in cases {
            assert_eq!(
                relic_unique_bonus(effect_type, threshold, pct),
                Some(RelicBonus {
                    target,
                    source,
                    threshold,
                    pct,
                }),
                "relic type {effect_type}"
            );
        }
    }

    #[test]
    fn equipped_artifacts_and_relics_are_counted() {
        let raw = serde_json::json!({
            "unit_list": [{
                "unit_id": 1,
                "unit_master_id": 1,
                "attribute": 2,
                "class": 6,
                "unit_level": 40,
                "con": 100,
                "atk": 500,
                "def": 300,
                "spd": 300,
                "critical_rate": 15,
                "critical_damage": 50,
                "resist": 15,
                "accuracy": 0,
                "runes": [],
                "artifacts": [{
                    "rid": 10,
                    "type": 1,
                    "level": 15,
                    "pri_effect": [100, 1500, 15, 0, 0],
                    "sec_effects": [[206, 6, 0, 0, 0]]
                }],
                "relics": [{
                    "rid": 20,
                    "type": 14,
                    "upgrade_curr": 0,
                    "pri_effect": [101, 10],
                    "sec_effect": [14, 300, 2]
                }]
            }]
        });
        let account = parse_account_value(&raw, "test").unwrap();
        let mon = account.monsters.get(&1).unwrap();
        let stats = compute_build_stats(mon, &[], false, &Default::default());

        assert_eq!(stats.hp, 3000);
        assert_eq!(stats.atk, 561);
        assert_eq!(stats.spd, 300);
        assert_eq!(mon.speed_up_effect_pct, 6);
        assert_eq!(mon.artifacts.len(), 1);
        assert_eq!(mon.relics.len(), 1);
    }
}
