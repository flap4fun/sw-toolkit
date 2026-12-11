"""Summoners War game constants: rune sets, stat types, +15 tables, and Chinese labels."""

from __future__ import annotations

ELEMENTS: dict[int, str] = {
    1: "水",
    2: "火",
    3: "风",
    4: "光",
    5: "暗",
}

STAT_TYPES: dict[int, tuple[str, str, str]] = {
    1: ("hp_flat", "体力+", "HP +"),
    2: ("hp_pct", "体力%", "HP %"),
    3: ("atk_flat", "攻击+", "ATK +"),
    4: ("atk_pct", "攻击%", "ATK %"),
    5: ("def_flat", "防御+", "DEF +"),
    6: ("def_pct", "防御%", "DEF %"),
    8: ("spd", "速度", "SPD"),
    9: ("cr", "暴击率%", "CRI Rate %"),
    10: ("cd", "暴击伤害%", "CRI Dmg %"),
    11: ("res", "效果抵抗%", "Resistance %"),
    12: ("acc", "效果命中%", "Accuracy %"),
}

STAT_KEY_TO_ID: dict[str, int] = {k: sid for sid, (k, _lbl, _en) in STAT_TYPES.items()}

ELEMENTS_EN: dict[int, str] = {
    1: "Water", 2: "Fire", 3: "Wind", 4: "Light", 5: "Dark",
}

# set_id -> {name, en, pieces, bonus_stat, bonus_val}
RUNE_SETS: dict[int, dict] = {
    1: {"name": "祝福", "en": "Energy", "pieces": 2, "bonus_stat": "hp_pct", "bonus_val": 15},
    2: {"name": "守护", "en": "Guard", "pieces": 2, "bonus_stat": "def_pct", "bonus_val": 15},
    3: {"name": "迅速", "en": "Swift", "pieces": 4, "bonus_stat": "spd_pct", "bonus_val": 25},
    4: {"name": "刀刃", "en": "Blade", "pieces": 2, "bonus_stat": "cr", "bonus_val": 12},
    5: {"name": "激怒", "en": "Rage", "pieces": 4, "bonus_stat": "cd", "bonus_val": 40},
    6: {"name": "集中", "en": "Focus", "pieces": 2, "bonus_stat": "acc", "bonus_val": 20},
    7: {"name": "忍耐", "en": "Endure", "pieces": 2, "bonus_stat": "res", "bonus_val": 20},
    8: {"name": "猛攻", "en": "Fatal", "pieces": 4, "bonus_stat": "atk_pct", "bonus_val": 35},
    10: {"name": "绝望", "en": "Despair", "pieces": 4, "bonus_stat": None, "bonus_val": 0},
    11: {"name": "吸血", "en": "Vampire", "pieces": 4, "bonus_stat": None, "bonus_val": 0},
    13: {"name": "暴走", "en": "Violent", "pieces": 4, "bonus_stat": None, "bonus_val": 0},
    14: {"name": "应报", "en": "Nemesis", "pieces": 2, "bonus_stat": None, "bonus_val": 0},
    15: {"name": "意志", "en": "Will", "pieces": 2, "bonus_stat": None, "bonus_val": 0},
    16: {"name": "保护", "en": "Shield", "pieces": 2, "bonus_stat": None, "bonus_val": 0},
    17: {"name": "反击", "en": "Revenge", "pieces": 2, "bonus_stat": None, "bonus_val": 0},
    18: {"name": "破坏", "en": "Destroy", "pieces": 2, "bonus_stat": None, "bonus_val": 0},
    19: {"name": "斗志", "en": "Fight", "pieces": 2, "bonus_stat": "atk_pct", "bonus_val": 8},
    20: {"name": "决心", "en": "Determination", "pieces": 2, "bonus_stat": "def_pct", "bonus_val": 8},
    21: {"name": "高扬", "en": "Enhance", "pieces": 2, "bonus_stat": "hp_pct", "bonus_val": 8},
    22: {"name": "命中", "en": "Accuracy", "pieces": 2, "bonus_stat": "acc", "bonus_val": 10},
    23: {"name": "根性", "en": "Tolerance", "pieces": 2, "bonus_stat": "res", "bonus_val": 10},
    24: {"name": "封印", "en": "Seal", "pieces": 2, "bonus_stat": None, "bonus_val": 0},
    25: {"name": "无形", "en": "Intangible", "pieces": 2, "bonus_stat": None, "bonus_val": 0},
}

INTANGIBLE_SET_ID = 25

# Max +15 main stat values by star (class % 10; ancient runes have class 16 -> 6)
MAX_MAIN_STAT_15: dict[int, dict[int, int]] = {
    6: {1: 2448, 2: 63, 3: 160, 4: 63, 5: 160, 6: 63, 8: 42, 9: 58, 10: 80, 11: 64, 12: 64},
    5: {1: 2088, 2: 51, 3: 135, 4: 51, 5: 135, 6: 51, 8: 39, 9: 47, 10: 65, 11: 51, 12: 51},
    4: {1: 1704, 2: 43, 3: 113, 4: 43, 5: 113, 6: 43, 8: 30, 9: 41, 10: 58, 11: 44, 12: 44},
}

# Max single roll for 6-star rune substats (for Barion efficiency calculation)
MAX_SUB_ROLL_6: dict[int, float] = {
    1: 375.0,
    2: 8.0,
    3: 20.0,
    4: 8.0,
    5: 20.0,
    6: 8.0,
    8: 6.0,
    9: 6.0,
    10: 7.0,
    11: 8.0,
    12: 8.0,
}

# Common monster master_id -> Chinese name lookup (fallback displays Element + ID)
COMMON_MONSTER_NAMES: dict[int, str] = {
    10111: "水仙女", 10112: "火仙女", 10113: "风仙女",
    10612: "火犬神(拉奥克)", 10614: "光犬神(贝拉德翁)", 10615: "暗犬神(克罗)",
    11111: "水格里芬", 11113: "风格里芬(伯纳德)",
    11412: "火吸血鬼(维德希尔)",
    11613: "风小丑(路申)",
    11911: "水女巫(梅根)",
    13211: "水凤凰(西格玛鲁斯)", 13212: "火凤凰(佩尔纳)", 13213: "风凤凰(特沙尔)",
    13411: "水瓦尔基里(卡米拉)", 13412: "火瓦尔基里(瓦妮莎)", 13413: "风瓦尔基里(卡塔琳娜)",
    13711: "水龙(维拉德)", 13712: "火龙(扎罗斯)", 13713: "风龙(贾米尔)",
    13811: "水龙骑(周)", 13812: "火龙骑(莱卡)", 13813: "风龙骑(里奥)",
    14411: "水方舟(阿里尔)", 14412: "火方舟(维拉朱尔)", 14413: "风方舟(伊拉德里尔)",
    15711: "水奥雷克尔(布拉哈)", 15712: "火奥雷克尔(朱诺)", 15713: "风奥雷克尔(瑟拉)",
    16611: "水极地(艾丽西亚)", 16612: "火极地(布兰迪亚)", 16613: "风极地(蒂安娜)",
    19211: "水伊夫里特(西奥玛斯)", 19212: "火伊夫里特(特萨里翁)", 19213: "风伊夫里特(阿卡姆米尔)", 19215: "暗伊夫里特(维罗莫斯)",
    19411: "水海王(波塞冬)", 19412: "火海王(奥克阿诺斯)", 19413: "风海王(特里同)",
    20511: "水沙漠(芭丝特)", 20512: "火沙漠(塞赫麦特)", 20513: "风沙漠(哈托尔)",
    21011: "水仙人(伍萨)", 21012: "火仙人(智宇)", 21013: "风仙人(风仙)",
    23611: "水画伯(海庆)", 23612: "火画伯(济润)", 23613: "风画伯(青峰)",
}
