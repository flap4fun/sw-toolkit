"""Regression tests for reconciling stale account unit scalars from battle results."""

from __future__ import annotations

import unittest

from scripts.capture.reconcile_latest_from_battle_results import reconcile_unit_scalars


class ReconcileLatestTests(unittest.TestCase):
    def test_reconcile_updates_level_and_base_stats_but_preserves_equipment(self) -> None:
        latest = {
            "unit_list": [
                {
                    "unit_id": 100,
                    "unit_level": 1,
                    "con": 428,
                    "atk": 371,
                    "def": 412,
                    "runes": [{"rune_id": 11}],
                    "artifacts": [{"artifact_id": 201}],
                }
            ]
        }
        captured = [
            {
                "unit_id": 100,
                "unit_level": 28,
                "con": 529,
                "atk": 459,
                "def": 509,
                "runes": [{"rune_id": 10}],
                "artifacts": [],
            }
        ]

        changes = reconcile_unit_scalars(latest, captured)

        unit = latest["unit_list"][0]
        self.assertEqual(unit["unit_level"], 28)
        self.assertEqual(unit["con"], 529)
        self.assertEqual(unit["atk"], 459)
        self.assertEqual(unit["def"], 509)
        self.assertEqual(unit["runes"], [{"rune_id": 11}])
        self.assertEqual(unit["artifacts"], [{"artifact_id": 201}])
        self.assertEqual(changes, [{"unit_id": 100, "fields": ["unit_level", "con", "atk", "def"]}])

    def test_reconcile_uses_the_latest_progression_snapshot(self) -> None:
        latest = {"unit_list": [{"unit_id": 100, "unit_level": 1, "con": 428}]}
        captured = [
            {"unit_id": 100, "unit_level": 19, "con": 500},
            {"unit_id": 100, "unit_level": 28, "con": 529},
        ]

        changes = reconcile_unit_scalars(latest, captured)

        self.assertEqual(latest["unit_list"][0]["unit_level"], 28)
        self.assertEqual(latest["unit_list"][0]["con"], 529)
        self.assertEqual(changes[-1], {"unit_id": 100, "fields": ["unit_level", "con"]})

    def test_reconcile_does_not_regress_a_newer_unit(self) -> None:
        latest = {"unit_list": [{"unit_id": 100, "unit_level": 40, "con": 600}]}
        captured = [{"unit_id": 100, "unit_level": 28, "con": 529}]

        changes = reconcile_unit_scalars(latest, captured)

        self.assertEqual(latest["unit_list"][0]["unit_level"], 40)
        self.assertEqual(latest["unit_list"][0]["con"], 600)
        self.assertEqual(changes, [])


if __name__ == "__main__":
    unittest.main()
