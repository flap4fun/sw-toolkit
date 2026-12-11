//! Summoners War constants: rune sets, stat types, and +15 tables.

use serde::Serialize;

pub const INTANGIBLE_SET_ID: i32 = 25;

#[derive(Debug, Clone, Serialize)]
pub struct RuneSetInfo {
    pub id: i32,
    pub name: &'static str,
    pub en: &'static str,
    pub pieces: usize,
    pub bonus_stat: Option<&'static str>,
    pub bonus_val: i32,
}

pub const RUNE_SETS: &[RuneSetInfo] = &[
    RuneSetInfo {
        id: 1,
        name: "祝福",
        en: "Energy",
        pieces: 2,
        bonus_stat: Some("hp_pct"),
        bonus_val: 15,
    },
    RuneSetInfo {
        id: 2,
        name: "守护",
        en: "Guard",
        pieces: 2,
        bonus_stat: Some("def_pct"),
        bonus_val: 15,
    },
    RuneSetInfo {
        id: 3,
        name: "迅速",
        en: "Swift",
        pieces: 4,
        bonus_stat: Some("spd_pct"),
        bonus_val: 25,
    },
    RuneSetInfo {
        id: 4,
        name: "刀刃",
        en: "Blade",
        pieces: 2,
        bonus_stat: Some("cr"),
        bonus_val: 12,
    },
    RuneSetInfo {
        id: 5,
        name: "激怒",
        en: "Rage",
        pieces: 4,
        bonus_stat: Some("cd"),
        bonus_val: 40,
    },
    RuneSetInfo {
        id: 6,
        name: "集中",
        en: "Focus",
        pieces: 2,
        bonus_stat: Some("acc"),
        bonus_val: 20,
    },
    RuneSetInfo {
        id: 7,
        name: "忍耐",
        en: "Endure",
        pieces: 2,
        bonus_stat: Some("res"),
        bonus_val: 20,
    },
    RuneSetInfo {
        id: 8,
        name: "猛攻",
        en: "Fatal",
        pieces: 4,
        bonus_stat: Some("atk_pct"),
        bonus_val: 35,
    },
    RuneSetInfo {
        id: 10,
        name: "绝望",
        en: "Despair",
        pieces: 4,
        bonus_stat: None,
        bonus_val: 0,
    },
    RuneSetInfo {
        id: 11,
        name: "吸血",
        en: "Vampire",
        pieces: 4,
        bonus_stat: None,
        bonus_val: 0,
    },
    RuneSetInfo {
        id: 13,
        name: "暴走",
        en: "Violent",
        pieces: 4,
        bonus_stat: None,
        bonus_val: 0,
    },
    RuneSetInfo {
        id: 14,
        name: "应报",
        en: "Nemesis",
        pieces: 2,
        bonus_stat: None,
        bonus_val: 0,
    },
    RuneSetInfo {
        id: 15,
        name: "意志",
        en: "Will",
        pieces: 2,
        bonus_stat: None,
        bonus_val: 0,
    },
    RuneSetInfo {
        id: 16,
        name: "保护",
        en: "Shield",
        pieces: 2,
        bonus_stat: None,
        bonus_val: 0,
    },
    RuneSetInfo {
        id: 17,
        name: "反击",
        en: "Revenge",
        pieces: 2,
        bonus_stat: None,
        bonus_val: 0,
    },
    RuneSetInfo {
        id: 18,
        name: "破坏",
        en: "Destroy",
        pieces: 2,
        bonus_stat: None,
        bonus_val: 0,
    },
    RuneSetInfo {
        id: 19,
        name: "斗志",
        en: "Fight",
        pieces: 2,
        bonus_stat: Some("atk_pct"),
        bonus_val: 8,
    },
    RuneSetInfo {
        id: 20,
        name: "决心",
        en: "Determination",
        pieces: 2,
        bonus_stat: Some("def_pct"),
        bonus_val: 8,
    },
    RuneSetInfo {
        id: 21,
        name: "高扬",
        en: "Enhance",
        pieces: 2,
        bonus_stat: Some("hp_pct"),
        bonus_val: 8,
    },
    RuneSetInfo {
        id: 22,
        name: "命中",
        en: "Accuracy",
        pieces: 2,
        bonus_stat: Some("acc"),
        bonus_val: 10,
    },
    RuneSetInfo {
        id: 23,
        name: "根性",
        en: "Tolerance",
        pieces: 2,
        bonus_stat: Some("res"),
        bonus_val: 10,
    },
    RuneSetInfo {
        id: 24,
        name: "封印",
        en: "Seal",
        pieces: 2,
        bonus_stat: None,
        bonus_val: 0,
    },
    RuneSetInfo {
        id: 25,
        name: "无形",
        en: "Intangible",
        pieces: 2,
        bonus_stat: None,
        bonus_val: 0,
    },
];

pub fn get_set_info(set_id: i32) -> Option<&'static RuneSetInfo> {
    RUNE_SETS.iter().find(|s| s.id == set_id)
}

pub fn stat_label(stat_type: i32) -> (&'static str, &'static str) {
    match stat_type {
        1 => ("hp_flat", "体力+"),
        2 => ("hp_pct", "体力%"),
        3 => ("atk_flat", "攻击+"),
        4 => ("atk_pct", "攻击%"),
        5 => ("def_flat", "防御+"),
        6 => ("def_pct", "防御%"),
        8 => ("spd", "速度"),
        9 => ("cr", "暴击率%"),
        10 => ("cd", "暴击伤害%"),
        11 => ("res", "效果抵抗%"),
        12 => ("acc", "效果命中%"),
        _ => ("unknown", "未知"),
    }
}

pub fn stat_label_en(stat_type: i32) -> &'static str {
    match stat_type {
        1 => "HP+",
        2 => "HP%",
        3 => "ATK+",
        4 => "ATK%",
        5 => "DEF+",
        6 => "DEF%",
        8 => "SPD",
        9 => "CRI Rate",
        10 => "CRI Dmg",
        11 => "Resistance",
        12 => "Accuracy",
        _ => "Unknown",
    }
}

pub fn element_zh(attr: i32) -> &'static str {
    match attr {
        1 => "水",
        2 => "火",
        3 => "风",
        4 => "光",
        5 => "暗",
        _ => "未知",
    }
}

pub fn max_main_stat_15(stars: i32, stat_type: i32) -> i32 {
    if stars >= 6 {
        match stat_type {
            1 => 2448,
            2 => 63,
            3 => 160,
            4 => 63,
            5 => 160,
            6 => 63,
            8 => 42,
            9 => 58,
            10 => 80,
            11 => 64,
            12 => 64,
            _ => 0,
        }
    } else if stars == 5 {
        match stat_type {
            1 => 2088,
            2 => 51,
            3 => 135,
            4 => 51,
            5 => 135,
            6 => 51,
            8 => 39,
            9 => 47,
            10 => 65,
            11 => 51,
            12 => 51,
            _ => 0,
        }
    } else {
        match stat_type {
            1 => 1704,
            2 => 43,
            3 => 113,
            4 => 43,
            5 => 113,
            6 => 43,
            8 => 30,
            9 => 41,
            10 => 58,
            11 => 44,
            12 => 44,
            _ => 0,
        }
    }
}

pub fn max_sub_roll_6(stat_type: i32) -> Option<(f64, f64)> {
    // Returns (max_single_roll, weight)
    match stat_type {
        1 => Some((375.0, 0.5)),
        2 => Some((8.0, 1.0)),
        3 => Some((20.0, 0.5)),
        4 => Some((8.0, 1.0)),
        5 => Some((20.0, 0.5)),
        6 => Some((8.0, 1.0)),
        8 => Some((6.0, 1.0)),
        9 => Some((6.0, 1.0)),
        10 => Some((7.0, 1.0)),
        11 => Some((8.0, 1.0)),
        12 => Some((8.0, 1.0)),
        _ => None,
    }
}
