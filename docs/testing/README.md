# 테스트

중요 기능 2개를 대상으로 한다.

1. **F1. 입력 탐지 → 의심 수준 설정**: `crates/features`, `crates/scorer`, `crates/wasm`
2. **F2. 신뢰 점수 기반 예매 사이트/허니팟 전환**: `crates/routing`, `server/verify-api`

| 활동 | 문서 | 실행 |
|---|---|---|
| 단위 테스트 (White-box) | [unit-test-cases.md](unit-test-cases.md) | `scripts/cargo.sh test` |
| 코딩 표준 준수 확인 (변수·함수명 포함) | [coding-standards.md](coding-standards.md) | `scripts/check-standards.sh` |
| 시스템 테스트: Stress / Performance (Test Driver) | [system-test-plan.md](system-test-plan.md), [결과](system-test-report.md) | `scripts/system-test.sh` |
| 데모 (30초) | [../demo/demo-scenario.md](../demo/demo-scenario.md) | `scripts/demo.sh` |

`scripts/cargo.sh`는 cargo가 있으면 그대로 실행하고, WSL에 Rust가 없으면 Windows `cargo.exe`로 실행한다.
