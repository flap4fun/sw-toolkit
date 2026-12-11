"""Fetch full Summoners War monster database from SWARFARM API v2.

Produces a compact JSON mapping com2us_id -> {
  id, name, base_name, awakened_name, second_awakened_name,
  awaken_level, element, base_stars, archetype, image, roles
}
"""

from __future__ import annotations

import concurrent.futures
import json
import os
import sys
import tempfile
import urllib.request
from pathlib import Path
from typing import Any

if __package__ in (None, ""):
    sys.path.insert(0, str(Path(__file__).resolve().parents[2]))

from legacy.paths import resolve_legacy_dirs

ROOT = Path(__file__).resolve().parents[2]
OUT_PATH = ROOT / "assets" / "game-data" / "monsters_db.json"
OUT_PATH.parent.mkdir(parents=True, exist_ok=True)

# Chinese translations for popular families & awakened monsters (en -> zh)
ZH_NAMES: dict[str, str] = {
    # Families (Original names)
    "Fairy": "仙女", "Imp": "小恶魔", "Pixie": "小仙子", "Yeti": "雪人",
    "Harpy": "鹰身女妖", "Hellhound": "地狱犬", "Warbear": "战熊", "Elemental": "元素",
    "Garuda": "迦楼罗", "Inugami": "犬神", "Salamander": "火蜥蜴", "Serpent": "巨蛇",
    "Golem": "傀儡", "Griffon": "格里芬", "Inferno": "地狱火", "High Elemental": "高级元素",
    "Harpu": "哈勒普", "Howl": "霍尔", "Werewolf": "狼人", "Viking": "维京",
    "Amazon": "亚马逊", "Martial Cat": "武术猫", "Vagabond": "流浪骑士", "Epikion Priest": "上犬祭司",
    "Magical Archer": "魔法弓箭手", "Bounty Hunter": "赏金猎人", "Imp Champion": "小恶魔冠军",
    "Mystic Witch": "神秘女巫", "Grim Reaper": "死神", "Living Armor": "活铠甲",
    "Drunken Master": "醉拳大师", "Minotauros": "牛头怪", "Lizardman": "蜥蜴人",
    "Taoist": "道士", "Beast Hunter": "野兽猎人", "Penguin Knight": "企鹅骑士",
    "Battle Mammoth": "战斗猛犸", "Cow Girl": "女牛仔", "Charger Shark": "突击鲨",
    "Martial Artist": "武术家", "Mummy": "木乃伊", "Frankenstein": "弗兰肯斯坦",
    "Elven Ranger": "精灵游侠", "Harg": "哈格", "Nine-tailed Fox": "九尾狐",
    "Undine": "温蒂妮", "Sylph": "精灵", "Sylphid": "温蒂妮精灵", "Succubus": "魅魔",
    "Joker": "小丑", "Ninja": "忍者", "Pierret": "皮埃雷", "Phantom Thief": "怪盗",
    "Vampire": "吸血鬼", "Rakshasa": "罗刹", "Death Knight": "死亡骑士", "Lich": "巫妖",
    "Samurai": "武士", "Kung Fu Girl": "功夫妞", "Brownie Magician": "布朗尼法师",
    "Kobold Bomber": "狗头人炸弹手", "Sky Dancer": "天空舞女", "Barbaric King": "野蛮王",
    "Pirate Captain": "海盗船长", "Mermaid": "美人鱼", "Magic Knight": "魔剑士",
    "Assassin": "刺客", "Neostone Fighter": "新石战士", "Neostone Agent": "新石特工",
    "Anubis": "阿努比斯", "Horus": "荷鲁斯", "Jack-o'-lantern": "南瓜杰克",
    "Dice Magician": "骰子魔术师", "Harp Magician": "竖琴魔术师", "Chakram Dancer": "环刃舞女",
    "Boomerang Warrior": "回旋镖战士", "Dryad": "树妖", "Sniper Mk.I": "狙击手",
    "Cannon Girl": "加农炮少女", "Gargoyle": "石像鬼", "String Master": "弦乐大师",
    "Onimusha": "鬼武者", "ROBO": "机器人", "Hypnomeow": "催眠猫", "Blacksmith": "铁匠",
    "Valkyrja": "瓦尔基里", "Dragon": "龙", "Phoenix": "凤凰", "Chimera": "奇美拉",
    "Archangel": "大天使", "Oracle": "奥雷克尔", "Occult Girl": "神秘人", "Dragon Knight": "龙骑",
    "Monkey King": "孙悟空", "Beast Monk": "神兽僧", "Hell Lady": "地狱夫人", "Pioneer": "仙人",
    "Polar Queen": "极地女王", "Ifrit": "伊夫里特", "Sea Emperor": "海王", "Desert Queen": "沙漠女王",
    "Fairy King": "精灵王", "Panda Warrior": "熊猫武士", "Unicorn": "独角兽", "Paladin": "圣骑士",
    "Lightning Emperor": "雷帝", "Druid": "德鲁伊", "Demon": "恶魔", "Beast Rider": "兽骑",
    "Art Master": "画伯", "Slayer": "屠戮者", "Striker": "格斗家", "Onmyouji": "阴阳师",
    "Mage": "魔女", "Sky Surfer": "天空冲浪手", "Totemist": "图腾师", "Weapon Master": "武器大师",
    "Shadowcaster": "暗影施法者", "Battle Angel": "战斗天使", "Pudding Princess": "布丁公主",
    "Devil Maiden": "恶魔少女", "Indra": "因陀罗", "Asura": "阿修罗", "Twin Angels": "双子天使",
    "Hacker": "黑客", "Cyborg": "赛博格", "Centaur": "半人马", "Drakan Warrior": "龙族战士",
    # Popular Awakened Names
    "Veromos": "暗伊夫里特(维罗莫斯)", "Theomars": "水伊夫里特(西奥玛斯)", "Tesarion": "火伊夫里特(特萨里翁)",
    "Akhamamir": "风伊夫里特(阿卡姆米尔)", "Elsharion": "光伊夫里特(艾尔沙里翁)",
    "Lushen": "风小丑(路申)", "Verdehile": "火吸血鬼(维德希尔)", "Galleon": "水海盗(加雷温)",
    "Fran": "光仙女女王(弗兰)", "Loren": "光女牛仔(洛伦)", "Kro": "暗犬神(克罗)",
    "Raoq": "火犬神(拉奥克)", "Belladeon": "光犬神(贝拉德翁)", "Icaru": "水犬神(伊卡鲁)",
    "Bernard": "风格里芬(伯纳德)", "Spectra": "火格里芬(斯佩克特拉)", "Shamann": "光格里芬(沙曼)",
    "Shannon": "风小仙子(香农)", "Mav": "风企鹅(马夫)", "Megan": "水女巫(梅根)",
    "Lapis": "水魔剑(拉皮斯)", "Sigmarus": "水凤凰(西格玛鲁斯)", "Perna": "火凤凰(佩尔纳)",
    "Teshar": "风凤凰(特沙尔)", "Zaiross": "火龙(扎罗斯)", "Verad": "水龙(维拉德)",
    "Jamire": "风龙(贾米尔)", "Tiana": "风极地(蒂安娜)", "Alicia": "水极地(艾丽西亚)",
    "Woosa": "水仙人(伍萨)", "Chiwu": "火仙人(智宇)", "Pungbaek": "风仙人(风仙)",
    "Seara": "风奥雷克尔(瑟拉)", "Juno": "火奥雷克尔(朱诺)", "Praha": "水奥雷克尔(布拉哈)",
    "Leo": "风龙骑(里奥)", "Laika": "火龙骑(莱卡)", "Chow": "水龙骑(周)",
    "Cheongpung": "风画伯(青峰)", "Haegang": "水画伯(海庆)", "Jeogun": "火画伯(济润)",
    "Bastet": "水沙漠(芭丝特)", "Hathor": "风沙漠(哈托尔)", "Sekhmet": "火沙漠(塞赫麦特)",
    "Poseidon": "水海王(波塞冬)", "Triton": "风海王(特里同)", "Okeanos": "火海王(奥克阿诺斯)",
    "Vanessa": "火瓦尔基里(瓦妮莎)", "Camilla": "水瓦尔基里(卡米拉)", "Katarina": "风瓦尔基里(卡塔琳娜)",
    "Sath": "火死神(萨斯)", "Thrain": "暗死神(斯雷因)", "Mellia": "风树妖(梅利亚)",
    "Tatu": "火小仙子(塔图)", "Zinc": "暗活铠甲(津克)", "Eirgar": "暗吸血鬼领主(艾尔加)",
    "Colleen": "火哈勒普(科林)", "Lulu and Friends": "水霍尔(露露)", "Riley": "风图腾师(莱莉)",
    "Vigor": "水狼人(维戈尔)", "Eshir": "光狼人(埃希尔)", "Miho": "暗武术猫(美穗)",
    "Naomi": "风武术猫(直美)", "Astar": "火魔剑(阿斯塔)", "Sabrina": "水回旋镖(萨布丽娜)",
    "Talia": "水环刃(塔利亚)", "Shaina": "火环刃(夏娜)", "Maruna": "火回旋镖(马鲁纳)",
    "Hwa": "火罗刹(花)", "Yen": "风罗刹(燕)", "Chilling": "水南瓜(奇林)",
    "Feng Yan": "风熊猫(风燕)", "Mo Long": "水熊猫(魔龙)", "Xiong Fei": "火熊猫(熊飞)",
    "Savannah": "风兽骑(萨凡纳)", "Barbara": "水兽骑(芭芭拉)", "Masha": "火兽骑(玛莎)",
    "Kaki": "火鬼武者(卡基)", "Suiki": "水鬼武者(水鬼)", "Fuuki": "风鬼武者(风鬼)",
    "Kinki": "光鬼武者(金鬼)", "Ongyouki": "暗鬼武者(隐形鬼)",
    "Bolverk": "水雷帝(博尔韦克)", "Odin": "风雷帝(奥丁)", "Bale": "火雷帝(巴雷格)",
    "Baleygr": "火雷帝(巴雷格)", "Jeanne": "光圣骑士(贞德)", "Josephine": "水圣骑士(约瑟芬)",
    "Rica": "火神秘人(莉卡)", "Anavel": "水神秘人(安娜贝尔)", "Charlotte": "风神秘人(夏洛特)",
    "Mephisto": "风恶魔(梅菲斯托)", "Belial": "水恶魔(贝利亚)", "Bael": "火恶魔(巴尔)",
    "Shizuka": "水阴阳师(静香)", "Oliver": "风天空冲浪手(奥利弗)", "Miles": "水天空冲浪手(迈尔斯)",
    "Dominic": "风武器大师(多米尼克)", "Liam": "水武器大师(利亚姆)", "Carlos": "火武器大师(卡洛斯)",
    "Nana": "水魔女(娜娜)", "Momo": "风魔女(桃子)", "Coco": "火魔女(可可)",
    "Wind Homunculus": "风人造人", "Water Homunculus": "水人造人", "Fire Homunculus": "火人造人",
    "Light Homunculus": "光人造人", "Dark Homunculus": "暗人造人",
}

ELEM_ZH = {"Water": "水", "Fire": "火", "Wind": "风", "Light": "光", "Dark": "暗"}


def fetch_page(page: int) -> dict[str, Any]:
    url = f"https://swarfarm.com/api/v2/monsters/?page={page}&page_size=100"
    req = urllib.request.Request(url, headers={"User-Agent": "SW-Toolkit/1.0"})
    with urllib.request.urlopen(req, timeout=20) as resp:
        return json.loads(resp.read().decode("utf-8"))


def infer_roles(m: dict[str, Any]) -> list[str]:
    roles: set[str] = set()
    arch = (m.get("archetype") or "").lower()
    if arch == "attack":
        roles.add("dps")
    elif arch == "support":
        roles.add("support")
    elif arch in ("hp", "defense"):
        roles.add("tank")

    # Known iconic dungeon specialists by name
    name = m.get("name") or ""
    if name in ("Loren", "Belladeon", "Galleon", "Raoq", "Icaru", "Savannah", "Shaina", "Priya"):
        roles.add("def_break")
    if name in ("Fran", "Riley", "Belladeon", "Colleen", "Lulu and Friends", "Chasun", "Anavel", "Praha", "Woosa"):
        roles.add("healer")
    if name in ("Veromos", "Fran", "Lulu and Friends", "Riley", "Woosa", "Velajuel", "Anavel", "Konamiya", "Lisa"):
        roles.add("cleanser")
    if name in ("Loren", "Chilling", "Belladeon", "Megan", "Elsharion", "Tiana", "Praha", "Juno", "Chiwu", "Triton", "Martina"):
        roles.add("stripper")
    if name in ("Verdehile", "Bernard", "Megan", "Bastet", "Fran", "Kabilla", "Wayne", "Mav", "Purian"):
        roles.add("atb_boost")
    if name in ("Zinc", "Eirgar", "Ling Ling", "Argen", "Megan", "Gina", "Rahool", "Silia", "Pungbaek", "chiwu"):
        roles.add("beneficial_block")
    if name in ("Sath", "Thrain", "Mellia", "Tatu", "Rica", "Veromos", "Baretta", "Gina", "Nora", "Bellenus"):
        roles.add("dot")
    if name in ("Icaru", "Raoq", "Astar", "Sabrina", "Talia", "Shaina", "Loren", "Colleen", "Fran", "Lapis", "Raoq", "Shamann", "Lucasha", "Abigail"):
        roles.add("multihit")
    if name in ("Sigmarus", "Spectra", "Shamann", "Lyn", "Kro", "Naomi", "Teshar", "Lushen", "Liam", "Julie", "Kyle", "Deborah"):
        roles.add("boss_nuker")
    if name in ("Verad", "Tyron", "Jeanne", "Rica", "Charlotte", "Mav", "Spectra", "Gany", "Ganymede", "Cheongpung", "Poseidon", "Woochi"):
        roles.add("cc")
    return sorted(roles)


def main() -> None:
    first = fetch_page(1)
    total = int(first["count"])
    pages = (total + 99) // 100
    print(f"Fetching {total} monsters across {pages} pages from SWARFARM...")

    all_raw: list[dict[str, Any]] = list(first["results"])
    with concurrent.futures.ThreadPoolExecutor(max_workers=10) as ex:
        futs = [ex.submit(fetch_page, p) for p in range(2, pages + 1)]
        for f in concurrent.futures.as_completed(futs):
            all_raw.extend(f.result()["results"])

    by_swarfarm_id: dict[int, dict[str, Any]] = {m["id"]: m for m in all_raw if m.get("id")}
    # Build family chains via awakens_from / awakens_to
    db: dict[str, dict[str, Any]] = {}

    for m in all_raw:
        cid = m.get("com2us_id")
        if not cid:
            continue
        awaken_lvl = int(m.get("awaken_level") or 0)
        en_name = m.get("name") or ""
        elem = m.get("element") or ""
        elem_zh = ELEM_ZH.get(elem, "")

        # Trace original (0), awakened (1), 2A (2) names along awakens_from/awakens_to
        orig_m = m
        seen = {m["id"]}
        while orig_m.get("awakens_from") and orig_m["awakens_from"] in by_swarfarm_id:
            nxt = by_swarfarm_id[orig_m["awakens_from"]]
            if nxt["id"] in seen:
                break
            seen.add(nxt["id"])
            orig_m = nxt

        aw1_m = by_swarfarm_id.get(orig_m["awakens_to"]) if orig_m.get("awakens_to") else None
        aw2_m = by_swarfarm_id.get(aw1_m["awakens_to"]) if (aw1_m and aw1_m.get("awakens_to")) else None

        orig_en = orig_m.get("name") or en_name
        aw1_en = aw1_m.get("name") if aw1_m else (en_name if awaken_lvl == 1 else "")
        aw2_en = aw2_m.get("name") if aw2_m else (en_name if awaken_lvl == 2 else "")

        # Format Chinese + English nicely
        orig_zh = ZH_NAMES.get(orig_en, "")
        orig_display = f"{elem_zh}{orig_zh} ({orig_en})" if orig_zh else f"{elem_zh}{orig_en}"
        aw1_zh = ZH_NAMES.get(aw1_en, "") if aw1_en else ""
        aw1_display = f"{aw1_zh} [{aw1_en}]" if aw1_zh else aw1_en
        aw2_zh = ZH_NAMES.get(aw2_en, "") if aw2_en else ""
        aw2_display = (f"二觉·{aw2_zh} [{aw2_en}]" if aw2_zh else f"二觉·{aw2_en}") if aw2_en else ""

        if awaken_lvl == 2 and aw2_display:
            display_name = aw2_display
        elif awaken_lvl == 1 and aw1_display:
            display_name = aw1_display
        else:
            display_name = orig_display

        db[str(cid)] = {
            "id": int(cid),
            "name": display_name,
            "en_name": en_name,
            "base_name": orig_display,
            "awakened_name": aw1_display,
            "second_awakened_name": aw2_display,
            "awaken_level": awaken_lvl,
            "element": elem_zh or elem,
            "base_stars": int(orig_m.get("natural_stars") or orig_m.get("base_stars") or 1),
            "archetype": m.get("archetype") or "",
            "image": m.get("image_filename") or "",
            "roles": infer_roles(m),
        }

    payload = json.dumps(db, ensure_ascii=False, separators=(",", ":"))
    temp_path = None
    try:
        with tempfile.NamedTemporaryFile(
            "w",
            encoding="utf-8",
            dir=OUT_PATH.parent,
            prefix=".monsters_db-",
            suffix=".tmp",
            delete=False,
        ) as handle:
            temp_path = Path(handle.name)
            handle.write(payload)
            handle.flush()
            os.fsync(handle.fileno())
        os.replace(temp_path, OUT_PATH)
    finally:
        if temp_path is not None:
            temp_path.unlink(missing_ok=True)
    print(f"Saved {len(db)} monsters to {OUT_PATH} ({OUT_PATH.stat().st_size / 1024:.1f} KB)")

    # Verify monsters from a local account snapshot when one is available.
    latest = resolve_legacy_dirs()[0] / "latest.json"
    if latest.exists():
        acc = json.loads(latest.read_text(encoding="utf-8"))
        matched = 0
        for u in acc.get("unit_list") or []:
            mid = str(u.get("unit_master_id"))
            if mid in db:
                matched += 1
        print(f"Matched {matched}/{len(acc.get('unit_list') or [])} monsters in the local account snapshot.")
        for u in (acc.get("unit_list") or [])[:8]:
            mid = str(u.get("unit_master_id"))
            info = db.get(mid)
            if info:
                print(f"  {mid} -> {info['name']} | 原始:{info['base_name']} | 觉醒:{info['awakened_name']} | 二觉:{info['second_awakened_name']} | img:{info['image']}")


if __name__ == "__main__":
    main()
