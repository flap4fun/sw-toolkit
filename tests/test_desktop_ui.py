"""Static regression checks for the embedded desktop UI."""

from __future__ import annotations

import re
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
HTML = ROOT / "sw-desktop" / "assets" / "index.html"


class DesktopUiTests(unittest.TestCase):
    def test_html_ids_are_unique(self) -> None:
        ids = re.findall(r'\bid="([^"]+)"', HTML.read_text(encoding="utf-8"))
        duplicates = sorted({item for item in ids if ids.count(item) > 1})
        self.assertEqual(duplicates, [], f"duplicate HTML ids: {duplicates}")

    def test_desktop_tabs_are_present(self) -> None:
        html = HTML.read_text(encoding="utf-8")
        for tab_id in ("tab-home", "tab-codex", "tab-runes", "tab-single", "tab-dungeons"):
            self.assertIn(f'id="{tab_id}"', html)

    def test_active_actions_are_wired_to_current_routes(self) -> None:
        html = HTML.read_text(encoding="utf-8")
        for action in ("startExporter", "toggleBattleCapture", "runSingleOptimize", "saveCurrentDungeonPlan"):
            self.assertIn(action, html)
        for route in ("/api/exporter/start", "/api/exporter/battle-capture/start", "/api/optimize/single", "/api/dungeon/plans"):
            self.assertIn(route, html)

    def test_default_language_and_persistent_toggle(self) -> None:
        html = HTML.read_text(encoding="utf-8")
        self.assertIn('let LANG =', html)
        self.assertIn("localStorage.getItem('sw-toolkit-language')", html)
        self.assertIn("localStorage.setItem('sw-toolkit-language'", html)
        self.assertIn('id="languageToggle"', html)
        self.assertIn("LANG = LANG === 'en' ? 'zh' : 'en'", html)

    def test_key_ui_strings_have_english_translations(self) -> None:
        html = HTML.read_text(encoding="utf-8")
        for zh, en in (
            ("魔灵图鉴", "Monster Codex"),
            ("符文管理", "Rune Inventory"),
            ("一键抓包导出", "Steam Export"),
            ("地下城配装", "Dungeon Loadouts"),
            ("清除筛选", "Clear filters"),
            ("暂无配装方案。", "No dungeon plans yet."),
            ("请求失败", "Request failed"),
        ):
            self.assertIn(f'"{zh}": "{en}"', html)

    def test_english_monster_names_are_localized_in_frontend(self) -> None:
        html = HTML.read_text(encoding="utf-8")
        self.assertIn("function monsterName(", html)
        self.assertIn("m.zh_name || m.name", html)
        self.assertIn("m.name", html)
        self.assertIn("runeOwnerName(r)", html)
        self.assertIn("ACCOUNT.shrine", html)

    def test_removed_simulator_is_not_referenced(self) -> None:
        html = HTML.read_text(encoding="utf-8")
        self.assertNotIn('id="tab-sim"', html)
        self.assertNotIn("/api/simulate/", html)


if __name__ == "__main__":
    unittest.main()
