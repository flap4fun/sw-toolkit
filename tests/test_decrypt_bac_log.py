"""Tests for the hand-authored synthetic bac_log fixture (no account data)."""

import json
import sys
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "scripts"))

from decrypt_bac_log import decrypt_bac_log, summarize  # noqa: E402


class DecryptBacLogTests(unittest.TestCase):
    def test_synthetic_batch2_sample(self) -> None:
        fixture = ROOT / "tests" / "fixtures" / "bac_log_batch2_01.dat"
        obj, metadata = decrypt_bac_log(fixture.read_bytes())
        summary = summarize(obj)
        self.assertTrue(metadata["roundtrip_match"])
        self.assertEqual(metadata["nul_terminator_bytes"], 4)
        self.assertEqual(summary["version"], "1.0.0")
        self.assertEqual(summary["try_count"], 1)
        self.assertEqual(summary["dungeon_uid"], 9999)
        self.assertEqual(summary["stage_number"], 7)
        self.assertEqual(summary["clear_total_time"], 12345)
        self.assertEqual(summary["clear_best_time"], 12345)
        self.assertEqual(summary["mana_quantity"], 2345)
        self.assertEqual(summary["reward_entries"], 30)
        self.assertEqual(summary["nonempty_reward_entries"], 1)
        self.assertEqual(obj["battle_info"]["rewards"][0]["item_master_id"], 9000000001)

    def test_decrypted_json_is_serializable(self) -> None:
        fixture = ROOT / "tests" / "fixtures" / "bac_log_batch2_01.dat"
        obj, _ = decrypt_bac_log(fixture.read_bytes(), verify_roundtrip=False)
        self.assertEqual(json.loads(json.dumps(obj, ensure_ascii=False)), obj)


if __name__ == "__main__":
    unittest.main()
