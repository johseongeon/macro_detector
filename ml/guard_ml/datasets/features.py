"""guard-replay가 출력한 특징 JSON Lines를 학습용 행렬로 변환한다.

사용법: python -m guard_ml.datasets.features ml/datasets/processed/features.jsonl --out data.npz
"""

import argparse
import json
from dataclasses import dataclass
from pathlib import Path

from guard_ml.feature_schema import FEATURE_NAMES

LABEL_VALUES = {"human": 0, "macro": 1}


@dataclass
class Dataset:
    x: list[list[float]]
    y: list[int]  # 1 = 매크로, 0 = 사람
    groups: list[str]  # 사용자 단위 분할용 (참가자 ID, 없으면 세션 ID)
    tools: list[str]
    session_ids: list[str]


def load_rows(path: Path) -> list[dict]:
    with path.open(encoding="utf-8") as f:
        return [json.loads(line) for line in f if line.strip()]


def to_dataset(rows: list[dict], drop_truncated: bool = True) -> Dataset:
    """행을 특징 순서(FEATURE_NAMES)대로 정렬해 행렬로 만든다.

    JSON의 키 순서는 보장되지 않으므로(guard-replay는 알파벳순으로 출력) 이름으로 찾는다.
    특징 이름 집합이 스키마와 다르면 클라이언트·학습 코드 버전이 어긋난 것이므로 실패한다.
    잘린 세션(truncated)은 기본적으로 제외한다.
    """
    expected = set(FEATURE_NAMES)
    ds = Dataset(x=[], y=[], groups=[], tools=[], session_ids=[])
    for row in rows:
        names = set(row["features"])
        if names != expected:
            raise ValueError(
                f"session {row['session_id']}: feature names do not match schema "
                f"(missing {sorted(expected - names)}, unknown {sorted(names - expected)})"
            )
        if drop_truncated and row.get("truncated"):
            continue
        ds.x.append([float(row["features"][n]) for n in FEATURE_NAMES])
        ds.y.append(LABEL_VALUES[row["label"]])
        ds.groups.append(row.get("participant") or row["session_id"])
        ds.tools.append(row.get("tool", ""))
        ds.session_ids.append(row["session_id"])
    return ds


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("features", type=Path)
    parser.add_argument("--out", type=Path, required=True)
    args = parser.parse_args()

    import numpy as np  # 무거운 의존성은 실제 변환 시에만 로드

    ds = to_dataset(load_rows(args.features))
    np.savez(
        args.out,
        x=np.asarray(ds.x, dtype=np.float32),
        y=np.asarray(ds.y, dtype=np.int8),
        groups=np.asarray(ds.groups),
        tools=np.asarray(ds.tools),
    )
    print(f"{len(ds.y)} sessions (macro {sum(ds.y)}, human {len(ds.y) - sum(ds.y)}) → {args.out}")


if __name__ == "__main__":
    main()
