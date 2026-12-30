"""Static regression checks for the embedded desktop UI."""

from __future__ import annotations

import re
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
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
        for action in ("startExporter", "runSingleOptimize", "saveCurrentDungeonPlan"):
            self.assertIn(action, html)
        for route in ("/api/exporter/start", "/api/optimize/single", "/api/dungeon/plans"):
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

    def test_removed_battle_capture_is_not_referenced(self) -> None:
        html = HTML.read_text(encoding="utf-8")
        self.assertNotIn("battleCaptureMode", html)
        self.assertNotIn("toggleBattleCapture", html)
        self.assertNotIn("/api/exporter/battle-capture/", html)

    def test_header_and_primary_grid_are_wrap_safe(self) -> None:
        html = HTML.read_text(encoding="utf-8")
        css = re.search(r"<style>(.*?)</style>", html, re.DOTALL).group(1)
        self.assertRegex(css, r'header\s*\{[^}]*grid-template-areas:\s*"brand actions"\s+"tabs tabs"')
        self.assertRegex(css, r"\.tabs\s*\{[^}]*flex-wrap:\s*nowrap")
        self.assertRegex(css, r"\.tab-btn\s*\{[^}]*white-space:\s*nowrap")
        self.assertRegex(css, r"\.grid-2\s*\{[^}]*minmax\(360px,\s*420px\)")

    def test_english_tab_labels_are_compact(self) -> None:
        html = HTML.read_text(encoding="utf-8")
        expected = {
            "1. 一键抓包导出": "1. Steam Capture",
            "2. 魔灵图鉴": "2. Monster Codex",
            "3. 符文管理": "3. Rune Inventory",
            "4. 单魔灵精算": "4. Single Optimizer",
            "5. 地下城配装": "5. Dungeon Loadouts",
        }
        for key, value in expected.items():
            self.assertIn(f'"{key}": "{value}"', html)

    def test_home_grid_balances_columns_and_constrains_log(self) -> None:
        html = HTML.read_text(encoding="utf-8")
        css = re.search(r"<style>(.*?)</style>", html, re.DOTALL).group(1)
        self.assertRegex(css, r'#tab-home \.grid-2\s*\{[^}]*"capture log"\s+"data log"\s+"files files"')
        self.assertRegex(css, r"\.log-card\s*\{[^}]*display:\s*flex")
        self.assertRegex(css, r"#tab-home \.grid-2 \.log-card\s*\{[^}]*position:\s*static[^}]*height:\s*clamp\([^}]*overflow:\s*hidden")
        self.assertRegex(css, r"\.log-card \.log-box\s*\{[^}]*flex:\s*1 1 0[^}]*min-height:\s*0[^}]*max-height:\s*100%")
        self.assertRegex(css, r"\.log-box\s*\{[^}]*overflow-y:\s*auto")
        self.assertIn('class="card log-card"', html)

    def test_secondary_pages_balance_empty_states(self) -> None:
        html = HTML.read_text(encoding="utf-8")
        css = re.search(r"<style>(.*?)</style>", html, re.DOTALL).group(1)
        self.assertRegex(css, r"\.optimizer-layout\s*\{[^}]*align-items:\s*stretch")
        self.assertRegex(css, r"\.optimizer-layout > div:last-child\s*\{[^}]*display:\s*flex")
        self.assertRegex(css, r"\.optimizer-results #singleResultsBox\s*\{[^}]*min-height:\s*360px")
        self.assertRegex(css, r"#tab-dungeons \.plan-layout > \.card:first-child\s*\{[^}]*position:\s*sticky")
        self.assertIn('class="grid-2 optimizer-layout"', html)
        self.assertIn('class="card optimizer-results"', html)

    def test_plan_member_notes_placeholder_is_quoted(self) -> None:
        html = HTML.read_text(encoding="utf-8")
        self.assertIn('placeholder="${esc(t(\'速度、技能要求、出手顺序等\'))}"', html)
        self.assertNotIn("placeholder=t('速度、技能要求、出手顺序等')", html)


if __name__ == "__main__":
    unittest.main()
