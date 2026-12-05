# 코딩 표준 준수 확인

## 적용 표준

| 언어 | 표준 | 검사 도구 |
|---|---|---|
| Rust | [Rust API Guidelines — Naming (C-CASE)](https://rust-lang.github.io/api-guidelines/naming.html), rustfmt 기본 스타일 | `cargo fmt --check`, `cargo clippy -D warnings -D nonstandard_style` |
| JavaScript | 프로젝트 규칙: 함수·변수 `camelCase`, 상수 `UPPER_SNAKE_CASE`, 2칸 들여쓰기, `"use strict"`/ES 모듈 | `node --check` + 리뷰 |
| Python | PEP 8 (함수·변수 `snake_case`, 클래스 `CapWords`, 상수 `UPPER_SNAKE_CASE`) | `py_compile` + 리뷰 |

공통 규칙 (프로젝트 README·기존 코드):
- 주석·문서는 한국어. 왜 그렇게 했는지(오판 최소화, 계약 일치 등)를 남긴다.
- 언어 간 값(이벤트 종류, 특징 순서, `Tier` 값)은 README "언어 간 계약"의 파일들과 함께 바꾼다.
- 클래스 다이어그램의 이름을 그대로 쓰되 언어 규칙에 맞게 바꾼다. 예: `onChallengeResult` → `on_challenge_result`.

## 검사 실행

```bash
scripts/check-standards.sh
```

검사 순서: rustfmt → clippy(경고 0건, 명명 규칙 위반은 오류) → JS 문법 → Python 문법. 하나라도 실패하면 종료 코드 1을 돌려준다.

## 결과 (2026-12-06)

```
==> rustfmt                                   통과 (차이 없음)
==> clippy + 명명 규칙 (nonstandard_style)    통과 (경고 0건)
==> JavaScript 문법                            collector-bootstrap.js, app.js, fds.js 통과
==> Python 문법                                testbed/*.py 통과
코딩 표준 검사 통과
```

## 명명 점검표 (중요 기능 대상 파일)

### F1. 입력 탐지 → 의심 수준 설정

| 구분 | 규칙 | 예 (실제 코드) | 결과 |
|---|---|---|---|
| 타입 | UpperCamelCase | `FeatureExtractor`, `FeatureVector`, `RunningStats`, `Scorer`, `Verdict`, `Thresholds`, `HardRule`, `RuleAction`, `Tier` | 준수 |
| enum 값 | UpperCamelCase | `Tier::Challenge`, `HardRule::NativeMismatch`, `EventKind::PointerMove` | 준수 |
| 함수·메서드 | snake_case, 동사 | `update`, `record_native_report`, `has_sufficient_evidence`, `snapshot`, `score`, `tier_for`, `check` | 준수 |
| 불리언 함수 | `is_`/`has_` 접두 | `is_trusted`, `is_injected`, `has_sufficient_evidence` | 준수 |
| 변환 함수 | `from_`/`as_`/`to_` (C-CONV) | `Tier::from_u8`, `FeatureVector::as_slice` | 준수 |
| 상수 | SCREAMING_SNAKE_CASE, 단위 접미사 | `MIN_MOVES_FOR_VERDICT`, `MIN_DOM_MOVES_FOR_MISMATCH`, `UNTRUSTED_RATIO_LIMIT`, `CLICK_INTERVAL_MEAN_MS` | 준수 |
| 변수 | snake_case, 단위 접미사 | `t_us`, `dt_ms`, `dom_mouse_moves_since_report` | 준수 |
| JS (수집기) | camelCase / UPPER_SNAKE | `keyCategory`, `reportNative`, `TICK_MS`, `MAX_PENDING` | 준수 |
| C ABI | `guard_` 접두 snake_case (JS와 계약) | `guard_push`, `guard_tick`, `guard_tier` | 준수 |

### F2. 신뢰 점수 기반 사이트 전환

| 구분 | 규칙 | 예 (실제 코드) | 결과 |
|---|---|---|---|
| 타입 (다이어그램 이름 유지) | UpperCamelCase | `ThresholdPolicy`, `RiskBand`, `RouteTarget`, `RoutingDecision`, `TransitionResponse`, `RoutingService`, `TrustAssessment` | 준수 |
| 전략 (Strategy 패턴) | `<대상>Strategy` | `RoutingStrategy`(trait), `BookingStrategy`, `MfaStrategy`, `CaptchaStrategy`, `HoneypotStrategy` | 준수 |
| 메서드 | snake_case | `classify`, `validate`, `decide`, `on_challenge_result`, `redeem_grant`, `update_policy`, `to_client_response` | 준수 |
| 오류 타입 | `<영역>Error` + thiserror | `PolicyError`, `RoutingError` | 준수 |
| 필드 | snake_case, 단위 접미사 | `mfa_threshold`, `booking_threshold`, `grant_ttl_ms`, `expires_at_ms` | 준수 |
| JSON 필드 | snake_case (serde 기본) | `redirect_url`, `grant_id`, `challenge_id`, `reservation_no` | 준수 |
| JS (테스트베드) | camelCase / UPPER_SNAKE | `fdsRequest`, `startSession`, `FDS_URL`, `OPEN_DELAY_SEC` | 준수 |

### 다이어그램 이름 ↔ 코드 이름

| 클래스 다이어그램 v2 | 코드 | 비고 |
|---|---|---|
| `ThresholdPolicy.classify(score): RiskBand` | `ThresholdPolicy::classify(&self, score: u8) -> RiskBand` | |
| `ThresholdPolicy.validate(): boolean` | `validate(&self) -> Result<(), PolicyError>` | 실패 이유를 함께 돌려주도록 Result로 |
| `RoutingService.decide(sessionId)` | `RoutingService::decide(&TrustAssessment, now_ms)` | 평가를 인자로 받아 저장소 없이 단위 테스트 가능 |
| `RoutingService.onChallengeResult(challengeId)` | `on_challenge_result(challenge_id, answer, now_ms)` | |
| `BookingEntryService.verifyGrant` + `BookingEntryGrant.consumeOnce` | `redeem_grant(grant_id, session_id, now_ms)` | 확인과 1회 소비를 한 잠금 안에서 처리 (경합 방지) |
| `HoneypotService.disguisedRedirectUrl` | `apply()`의 Isolate 갈래 | 본예매와 같은 `/booking.html?grant=` 형식 |
| `RoutingDecision.toClientResponse()` | `RoutingDecision::to_client_response()` | |
| `RouteTarget { REAL_BOOKING, CHALLENGE, HONEYPOT, BLOCKED }` | `RouteTarget::{RealBooking, Challenge, Honeypot, Blocked}` | Rust enum 명명 규칙 |
