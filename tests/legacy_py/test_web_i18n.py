"""Internationalization regression tests for the legacy Web optimizer."""

from __future__ import annotations

import json
import re
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path
from unittest import mock

from legacy.optimizer.parser import parse_account_dict
from legacy.web import server

from .test_web_security import asgi_request


ROOT = Path(__file__).resolve().parents[2]


def run_i18n_script(test_script: str) -> None:
    if shutil.which("node") is None:
        raise unittest.SkipTest("Node.js is required for Web JavaScript behavior tests")
    html = (ROOT / "legacy" / "web" / "index.html").read_text(encoding="utf-8")
    source = re.search(r"<script>(.*?)</script>", html, re.DOTALL).group(1)
    source = source.split("(async function init()", 1)[0]
    harness = (
        "const __source=" + json.dumps(source) + ";"
        "const __html=" + json.dumps(html) + ";"
        "const __elements=new Map();"
        "function makeElement(id=''){const el={id,innerHTML:'',textContent:'',value:'',style:{},"
        "children:[],dataset:{},classList:{add(){},remove(){}},appendChild(c){this.children.push(c)},"
        "getAttribute(){return null},setAttribute(){},querySelector(s){return makeElement(id+s)}};"
        "elementsSet(el);return el;}"
        "function elementsSet(el){__elements.set(el.id,el)}"
        "const document={documentElement:{lang:''},getElementById(id){if(!__elements.has(id))"
        "elementsSet(makeElement(id));return __elements.get(id)},querySelectorAll(){return []},"
        "querySelector(s){return s==='meta[name=\"sw-token\"]'?{content:'token'}:null},createElement(t){return makeElement(t+__elements.size)}};"
        "const context={console,document,Headers,setTimeout,clearTimeout,fetch:async()=>({ok:true,json:async()=>({})})};"
        "vm.createContext(context);context.__source=__source;context.__html=__html;context.__elements=__elements;vm.runInContext(__source,context);"
    )
    with tempfile.TemporaryDirectory() as tmp:
        script_path = Path(tmp) / "web-i18n-test.js"
        script_path.write_text(
            "const vm=require('node:vm');\n" + harness + "\nconst __test=" + json.dumps(test_script) + ";\nvm.runInContext(__test, context);",
            encoding="utf-8",
        )
        result = subprocess.run(
            ["node", str(script_path)], text=True, encoding="utf-8", capture_output=True, timeout=20, check=False,
        )
    if result.returncode:
        raise AssertionError(f"i18n JavaScript test failed:\n{result.stdout}\n{result.stderr}")


class WebEnglishDataTests(unittest.IsolatedAsyncioTestCase):
    async def test_parser_defaults_to_english_monster_metadata_and_safe_fallback(self) -> None:
        raw = {
            "unit_list": [
                {"unit_id": 1, "unit_master_id": 13211, "attribute": 1},
                {"unit_id": 2, "unit_master_id": 999999, "attribute": 2},
            ]
        }
        account = parse_account_dict(raw)
        self.assertEqual(account.monsters[1].name, "Lulu")
        self.assertEqual(account.monsters[2].name, "Fire Monster #999999")
        self.assertEqual(account.monsters[1].element, "Water")

    async def test_awakened_metadata_is_used_in_both_languages(self) -> None:
        raw = {"unit_list": [{"unit_id": 1, "unit_master_id": 11014, "attribute": 4,
                              "awakening_info": {"awaken_master_id": 11034}}]}
        english = parse_account_dict(raw)
        chinese = parse_account_dict(raw, language="zh")
        self.assertEqual(english.monsters[1].name, "Belladeon")
        self.assertIn("二觉", chinese.monsters[1].name)

    async def test_missing_wizard_name_has_english_fallback(self) -> None:
        account = parse_account_dict({"unit_list": []})
        self.assertEqual(account.summary()["wizard_name"], "Unknown Summoner")

    async def test_account_api_defaults_to_english_names_owners_sets_and_stats(self) -> None:
        account = parse_account_dict({
            "wizard_info": {"wizard_name": "Tester"},
            "unit_list": [{
                "unit_id": 1, "unit_master_id": 13211, "attribute": 1, "class": 6,
                "runes": [{"rune_id": 10, "slot_no": 2, "set_id": 15, "class": 6,
                           "pri_eff": [8, 42], "prefix_eff": [9, 5], "sec_eff": [[9, 6, False, 0]]},
                          {"rune_id": 11, "slot_no": 4, "set_id": 15, "class": 6,
                           "pri_eff": [10, 80], "sec_eff": []}],
            }],
        })
        state = {"account": account, "locked_unit_ids": set(), "locked_rune_ids": set()}
        with mock.patch.object(server, "_STATE", state):
            status, _headers, body = await asgi_request(
                server.app, path="/api/account", headers={"X-SW-Token": server._LAUNCH_TOKEN}
            )
        self.assertEqual(status, 200)
        data = json.loads(body)
        monster, rune = data["monsters"][0], data["top_runes"][0]
        self.assertEqual(monster["name"], "Lulu")
        self.assertEqual(monster["element"], "Water")
        self.assertEqual(rune["owner_name"], "Lulu")
        self.assertEqual(rune["set_name"], "Will")
        self.assertEqual(rune["pri_label"], "SPD")
        self.assertEqual(rune["subs"][0]["label"], "CRI Rate %")
        self.assertEqual(rune["prefix"], "CRI Rate % +5")
        self.assertEqual(monster["current"]["active_set_names"], ["Will"])

    async def test_chinese_language_parameter_restores_chinese_names(self) -> None:
        account = parse_account_dict({
            "unit_list": [{"unit_id": 1, "unit_master_id": 13211, "attribute": 1}],
        }, language="zh")
        self.assertIn("水霍尔", account.monsters[1].name)
        self.assertEqual(account.monsters[1].element, "水")
        self.assertEqual(account.summary()["wizard_name"], "未知召唤师")
        status, _headers, body = await asgi_request(
            server.app, path="/api/meta?lang=zh", headers={"X-SW-Token": server._LAUNCH_TOKEN}
        )
        self.assertEqual(status, 200)
        self.assertEqual(json.loads(body)["rune_sets"]["3"]["name"], "迅速")


class WebLanguageToggleTests(unittest.TestCase):
    def test_default_is_english_and_toggle_persists_without_refetching_account(self) -> None:
        run_i18n_script(
            r"""
            if (LANG !== 'en') throw new Error(`expected English default, got ${LANG}`);
            if (!__html.includes('id="languageToggle"')) throw new Error('missing visible language toggle');
            let stored = null;
            globalThis.localStorage = {
              getItem() { return stored; },
              setItem(_key, value) { stored = value; },
            };
            setLanguage('zh');
            if (LANG !== 'zh' || stored !== 'zh') throw new Error('Chinese toggle was not persisted');
            if (document.documentElement.lang !== 'zh-CN') throw new Error('document language not updated');
            if (__elements.get('tab-single').dataset.i18nApplied !== 'zh') {
              throw new Error('static translations were not applied');
            }
            setLanguage('en');
            if (LANG !== 'en' || stored !== 'en') throw new Error('English toggle was not persisted');
            if (!__elements.get('singleResultsBox').textContent.includes('Select a monster')) {
              throw new Error('English empty state missing');
            }
            """
        )

    def test_key_translations_cover_every_static_translation_marker(self) -> None:
        run_i18n_script(
            r"""
            const source = __html;
            const markers = [...source.matchAll(/data-i18n(?:-placeholder)?="([^"]+)"/g)].map(m => m[1]);
            if (!markers.length) throw new Error('no translation markers found');
            for (const key of markers) {
              if (!I18N.en[key] || !I18N.zh[key]) throw new Error(`missing translation: ${key}`);
            }
            for (const key of ['optimize', 'monster', 'set', 'loose', 'requestFailed']) {
              if (!I18N.en[key] || !I18N.zh[key]) throw new Error(`missing key: ${key}`);
              if (I18N.en[key] === I18N.zh[key]) throw new Error(`untranslated key: ${key}`);
            }
            """
        )


if __name__ == "__main__":
    unittest.main()
