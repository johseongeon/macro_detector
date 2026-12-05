import json
import tempfile
import unittest
from pathlib import Path

from guard_ml.datasets.features import load_rows, to_dataset
from guard_ml.feature_schema import FEATURE_NAMES


def row(session_id, label, participant="", truncated=False, names=FEATURE_NAMES):
    return {
        "session_id": session_id,
        "label": label,
        "tool": "t",
        "participant": participant,
        "truncated": truncated,
        "features": {n: float(i) for i, n in enumerate(names)},
    }


class DatasetTest(unittest.TestCase):
    def test_builds_matrix_in_schema_order(self):
        with tempfile.TemporaryDirectory() as d:
            p = Path(d) / "f.jsonl"
            p.write_text("\n".join(json.dumps(r) for r in [row("a", "human", "p1"), row("b", "macro")]) + "\n")
            ds = to_dataset(load_rows(p))
        self.assertEqual(ds.y, [0, 1])
        self.assertEqual(ds.x[0], [float(i) for i in range(len(FEATURE_NAMES))])
        self.assertEqual(ds.groups, ["p1", "b"])

    def test_key_order_does_not_matter(self):
        r = row("a", "human")
        r["features"] = dict(sorted(r["features"].items()))  # guard-replay는 알파벳순으로 출력
        ds = to_dataset([r])
        self.assertEqual(ds.x[0], [float(i) for i in range(len(FEATURE_NAMES))])

    def test_drops_truncated_sessions(self):
        ds = to_dataset([row("a", "human"), row("b", "human", truncated=True)])
        self.assertEqual(ds.session_ids, ["a"])

    def test_rejects_schema_mismatch(self):
        with self.assertRaises(ValueError):
            to_dataset([row("a", "human", names=FEATURE_NAMES[:-1])])


if __name__ == "__main__":
    unittest.main()
