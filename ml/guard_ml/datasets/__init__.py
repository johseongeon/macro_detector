"""세션 데이터 수집·전처리.

데이터 흐름:
1. 보안 브라우저 + 테스트베드(testbed/server.py)에서 라벨을 붙여 세션 저장 → ml/datasets/raw/
2. guard-replay로 특징 추출 (브라우저와 같은 Rust 엔진 사용):
   cargo run -p guard-replay --release -- -o ml/datasets/processed/features.jsonl ml/datasets/raw
3. guard_ml.datasets.features로 학습 행렬 생성

TODO(Phase 1): 테스트셋에는 학습에 쓰지 않은 매크로 도구를 반드시 포함 (도구 단위 분할)
"""
