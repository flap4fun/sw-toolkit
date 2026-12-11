//! Manual dungeon loadout plans: team, leader, runes, artifacts, relics, and notes.

use std::collections::HashSet;
use std::fs;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::models::AccountData;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DungeonInfo {
    pub id: &'static str,
    pub name: &'static str,
    pub default_members: usize,
}

pub const DUNGEONS: &[DungeonInfo] = &[
    DungeonInfo {
        id: "giants_b10",
        name: "巨人地下城 B10",
        default_members: 5,
    },
    DungeonInfo {
        id: "dragon_b10",
        name: "龙之地下城 B10",
        default_members: 5,
    },
    DungeonInfo {
        id: "necropolis_b10",
        name: "死亡地下城 B10",
        default_members: 5,
    },
    DungeonInfo {
        id: "rift_beast",
        name: "精灵地下城",
        default_members: 6,
    },
    DungeonInfo {
        id: "spiritual_realm",
        name: "深渊",
        default_members: 5,
    },
    DungeonInfo {
        id: "dimensional_raid",
        name: "次元突袭",
        default_members: 3,
    },
    DungeonInfo {
        id: "tartarus_labyrinth",
        name: "塔尔塔罗斯迷宫",
        default_members: 5,
    },
];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlanMember {
    pub unit_id: i64,
    #[serde(default)]
    pub rune_ids: Vec<i64>,
    #[serde(default)]
    pub artifact_id: i64,
    #[serde(default)]
    pub relic_id: i64,
    #[serde(default)]
    pub notes: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DungeonPlan {
    pub id: String,
    pub dungeon_id: String,
    pub dungeon_name: String,
    pub name: String,
    pub leader_unit_id: i64,
    #[serde(default)]
    pub members: Vec<PlanMember>,
    #[serde(default)]
    pub notes: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PlanFile {
    version: u32,
    plans: Vec<DungeonPlan>,
}

pub fn dungeon_info(id: &str) -> Option<&'static DungeonInfo> {
    DUNGEONS.iter().find(|d| d.id == id)
}

pub fn new_plan_id() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("plan-{nanos}")
}

pub fn normalize_plan(plan: &mut DungeonPlan) {
    plan.id = plan.id.trim().to_string();
    plan.dungeon_id = plan.dungeon_id.trim().to_string();
    plan.dungeon_name = plan.dungeon_name.trim().to_string();
    if plan.dungeon_name.is_empty() {
        if let Some(info) = dungeon_info(&plan.dungeon_id) {
            plan.dungeon_name = info.name.to_string();
        }
    }
    plan.name = plan.name.trim().to_string();
    plan.notes = plan.notes.trim().to_string();
    plan.members.retain(|m| m.unit_id != 0);
    for member in &mut plan.members {
        member.notes = member.notes.trim().to_string();
        if member.rune_ids.len() < 6 {
            member.rune_ids.resize(6, 0);
        }
    }
}

pub fn validate_plan(plan: &DungeonPlan, account: &AccountData) -> Result<(), String> {
    if plan.name.trim().is_empty() {
        return Err("方案名称不能为空".into());
    }
    if plan.dungeon_id.trim().is_empty() {
        return Err("请选择地下城".into());
    }
    if plan.members.is_empty() {
        return Err("队伍至少需要 1 只魔灵".into());
    }
    if plan.members.len() > 6 {
        return Err("队伍最多 6 只魔灵".into());
    }

    let mut unit_ids = HashSet::new();
    let mut rune_ids = HashSet::new();
    let mut artifact_ids = HashSet::new();
    for member in &plan.members {
        if !account.monsters.contains_key(&member.unit_id) {
            return Err(format!("魔灵 unit_id={} 不在当前账号中", member.unit_id));
        }
        if !unit_ids.insert(member.unit_id) {
            return Err("队伍中存在重复魔灵".into());
        }
        if member.rune_ids.len() > 6 {
            return Err("每只魔灵最多 6 个符文".into());
        }
        for (index, &rune_id) in member.rune_ids.iter().enumerate() {
            if rune_id == 0 {
                continue;
            }
            let rune = account
                .runes
                .get(&rune_id)
                .ok_or_else(|| format!("符文 {rune_id} 不在当前账号中"))?;
            if rune.slot != index + 1 {
                return Err(format!(
                    "符文 {rune_id} 是 {} 号位，不能放在 {} 号位",
                    rune.slot,
                    index + 1
                ));
            }
            if !rune_ids.insert(rune_id) {
                return Err(format!("符文 {rune_id} 被队伍内多只魔灵重复使用"));
            }
        }
        if member.artifact_id != 0 {
            if !account.artifacts.contains_key(&member.artifact_id) {
                return Err(format!("神器 {} 不在当前账号中", member.artifact_id));
            }
            if !artifact_ids.insert(member.artifact_id) {
                return Err(format!(
                    "神器 {} 被队伍内多只魔灵重复使用",
                    member.artifact_id
                ));
            }
        }
        if member.relic_id != 0 && !account.relics.contains_key(&member.relic_id) {
            return Err(format!("遗物 {} 不在当前账号中", member.relic_id));
        }
    }

    if !unit_ids.contains(&plan.leader_unit_id) {
        return Err("队长必须是队伍成员之一".into());
    }
    Ok(())
}

pub fn load_plans(path: &Path) -> Vec<DungeonPlan> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(_) => return Vec::new(),
    };
    if let Ok(file) = serde_json::from_str::<PlanFile>(&text) {
        return file.plans;
    }
    serde_json::from_str::<Vec<DungeonPlan>>(&text).unwrap_or_default()
}

pub fn save_plans(path: &Path, plans: &[DungeonPlan]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("创建配装数据目录失败: {e}"))?;
    }
    let file = PlanFile {
        version: 1,
        plans: plans.to_vec(),
    };
    let text =
        serde_json::to_string_pretty(&file).map_err(|e| format!("序列化配装方案失败: {e}"))?;
    if path.exists() {
        let backup = path.with_extension("json.bak");
        fs::copy(path, &backup).map_err(|e| format!("备份旧配装方案失败: {e}"))?;
    }
    let temp = path.with_extension("json.tmp");
    fs::write(&temp, text).map_err(|e| format!("写入配装方案失败: {e}"))?;
    if path.exists() {
        fs::remove_file(path).map_err(|e| format!("替换旧配装方案失败: {e}"))?;
    }
    fs::rename(&temp, path).map_err(|e| format!("保存配装方案失败: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::parse_account_value;
    use serde_json::json;

    fn test_account() -> AccountData {
        let raw = json!({
            "unit_list": [
                {"unit_id": 1, "unit_master_id": 1, "attribute": 2, "class": 6, "unit_level": 40},
                {"unit_id": 2, "unit_master_id": 2, "attribute": 1, "class": 6, "unit_level": 40}
            ],
            "runes": [
                {"rune_id": 101, "slot_no": 1, "set_id": 1, "class": 6, "upgrade_curr": 15, "pri_eff": [3, 20, 0, 0, 0], "sec_eff": []},
                {"rune_id": 102, "slot_no": 2, "set_id": 3, "class": 6, "upgrade_curr": 15, "pri_eff": [8, 6, 0, 0, 0], "sec_eff": []},
                {"rune_id": 103, "slot_no": 3, "set_id": 1, "class": 6, "upgrade_curr": 15, "pri_eff": [5, 20, 0, 0, 0], "sec_eff": []},
                {"rune_id": 104, "slot_no": 4, "set_id": 4, "class": 6, "upgrade_curr": 15, "pri_eff": [10, 7, 0, 0, 0], "sec_eff": []},
                {"rune_id": 105, "slot_no": 5, "set_id": 1, "class": 6, "upgrade_curr": 15, "pri_eff": [1, 375, 0, 0, 0], "sec_eff": []},
                {"rune_id": 106, "slot_no": 6, "set_id": 8, "class": 6, "upgrade_curr": 15, "pri_eff": [4, 8, 0, 0, 0], "sec_eff": []}
            ],
            "artifacts": [{"rid": 201, "type": 1, "level": 15, "pri_effect": [100, 1500, 15, 0, 0], "sec_effects": []}],
            "relics": [{"rid": 301, "type": 14, "upgrade_curr": 0, "pri_effect": [101, 3], "sec_effect": [14, 300, 2]}]
        });
        parse_account_value(&raw, "test").unwrap()
    }

    fn valid_plan() -> DungeonPlan {
        DungeonPlan {
            id: "plan-1".into(),
            dungeon_id: "giants_b10".into(),
            dungeon_name: "巨人地下城 B10".into(),
            name: "稳定手动队".into(),
            leader_unit_id: 1,
            members: vec![PlanMember {
                unit_id: 1,
                rune_ids: vec![101, 102, 103, 104, 105, 106],
                artifact_id: 201,
                relic_id: 301,
                notes: "".into(),
            }],
            notes: "先手清debuff".into(),
        }
    }

    #[test]
    fn validates_team_leader_runes_and_gear() {
        assert!(validate_plan(&valid_plan(), &test_account()).is_ok());
    }

    #[test]
    fn rejects_duplicate_runes_across_members() {
        let mut plan = valid_plan();
        plan.members.push(PlanMember {
            unit_id: 2,
            rune_ids: vec![101, 0, 0, 0, 0, 0],
            artifact_id: 0,
            relic_id: 0,
            notes: String::new(),
        });
        assert!(validate_plan(&plan, &test_account()).is_err());
    }

    #[test]
    fn rejects_rune_in_wrong_slot() {
        let mut plan = valid_plan();
        plan.members[0].rune_ids[0] = 102;
        assert!(validate_plan(&plan, &test_account()).is_err());
    }

    #[test]
    fn rejects_leader_outside_team() {
        let mut plan = valid_plan();
        plan.leader_unit_id = 2;
        assert!(validate_plan(&plan, &test_account()).is_err());
    }

    #[test]
    fn plans_round_trip_through_json_file() {
        let dir = std::env::temp_dir().join(format!("sw-dungeon-plans-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("dungeon_plans.json");
        save_plans(&path, std::slice::from_ref(&valid_plan())).unwrap();
        let loaded = load_plans(&path);
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].name, "稳定手动队");
        assert_eq!(loaded[0].members[0].rune_ids.len(), 6);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn save_plans_keeps_previous_file_as_backup() {
        let dir =
            std::env::temp_dir().join(format!("sw-dungeon-plans-backup-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("dungeon_plans.json");
        save_plans(&path, std::slice::from_ref(&valid_plan())).unwrap();

        let mut replacement = valid_plan();
        replacement.id = "plan-2".into();
        replacement.name = "替换方案".into();
        save_plans(&path, std::slice::from_ref(&replacement)).unwrap();

        let backup = load_plans(&path.with_extension("json.bak"));
        assert_eq!(backup.len(), 1);
        assert_eq!(backup[0].id, "plan-1");
        let _ = std::fs::remove_dir_all(dir);
    }
}
