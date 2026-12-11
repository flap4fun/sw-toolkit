"""Synthetic optimizer regression tests (no account export required)."""

from __future__ import annotations

import unittest

from legacy.optimizer.parser import AccountData, Monster, Rune, _build_stat_vectors
from legacy.optimizer.solver import OptimizeRequest, optimize_single


def synthetic_account() -> AccountData:
    monster = Monster(
        unit_id=900001,
        master_id=900001,
        name="Synthetic Test Monster",
        element="水",
        stars=6,
        level=60,
        base_hp=12000,
        base_atk=900,
        base_def=500,
        base_spd=110,
        base_cr=15,
        base_cd=50,
        base_res=15,
        base_acc=0,
    )
    runes = {}
    for slot in range(1, 7):
        rune = Rune(
            rune_id=910000 + slot,
            slot=slot,
            set_id=3 if slot <= 4 else 15,
            stars=6,
            upgrade=15,
            ancient=False,
            occupied_id=0,
            pri_type=8 if slot == 2 else 2,
            pri_val=42 if slot == 2 else 63,
            prefix_type=0,
            prefix_val=0,
            subs=[(9, 6, False, 0), (10, 7, False, 0)],
            efficiency=50.0,
        )
        _build_stat_vectors(rune)
        runes[rune.rune_id] = rune
    return AccountData("Synthetic Tester", 900000, {monster.unit_id: monster}, runes)


class OptimizerBoundsTests(unittest.TestCase):
    def setUp(self) -> None:
        self.account = synthetic_account()

    def test_positive_top_n_limits_results(self) -> None:
        result = optimize_single(self.account, OptimizeRequest(unit_id=900001, top_n=1))
        self.assertEqual(len(result["results"]), 1)
        self.assertEqual(result["valid_count"], 1)

    def test_invalid_top_n_raises_value_error(self) -> None:
        for value in (0, -1, 1.5, "2", True, None):
            with self.subTest(top_n=value):
                with self.assertRaisesRegex(ValueError, "top_n"):
                    optimize_single(self.account, OptimizeRequest(unit_id=900001, top_n=value))

    def test_invalid_per_slot_limit_raises_value_error(self) -> None:
        for value in (0, -1, 1.5, "20", True, None):
            with self.subTest(per_slot_limit=value):
                with self.assertRaisesRegex(ValueError, "per_slot_limit"):
                    optimize_single(
                        self.account,
                        OptimizeRequest(unit_id=900001, per_slot_limit=value),
                    )


if __name__ == "__main__":
    unittest.main()
