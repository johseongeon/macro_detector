# 단위 테스트 케이스 (White-box)

대상: 중요 기능 2개.

| 기능 | 내용 | 코드 |
|---|---|---|
| **F1. 입력 탐지 → 의심 수준 설정** | 마우스·키보드·OS 입력을 특징으로 만들고, 규칙(Stage 1)과 모델(Stage 2)로 점수(0~100)와 단계(Trusted/Observe/Challenge/Block)를 정한다 | `crates/features`, `crates/scorer`, `crates/wasm` |
| **F2. 신뢰 점수 기반 사이트 전환** | 점수를 위험 구간(LOW/MEDIUM/HIGH)으로 나누고 전략에 따라 본예매 / 캡차·MFA / 허니팟 / 접근 제한 주소로 보낸다 | `crates/routing`, `server/verify-api` |

설계 근거: 클래스 다이어그램 v2(신뢰 점수·판정 정책, 사이트 전환·본예매 입장·허니팟), 통합 결정 D2·D3·D6.

## 방법

- **화이트박스 기준**: 함수마다 분기(if/match 갈래)와 복합 조건의 각 조건을 나열하고, 모든 분기를 최소 한 번 실행하도록(분기 커버리지) 케이스를 정한다. 경계값은 "경계 바로 아래 / 정확히 경계" 두 값으로 확인한다.
- **위치**: Rust 단위 테스트(`#[cfg(test)] mod tests`)로 소스 바로 옆에 둔다. 새로 추가한 케이스에는 주석으로 ID(`UT-Dxx`, `UT-Rxx`)를 달았다.
- **실행**

```bash
scripts/cargo.sh test -p guard-features -p guard-scorer -p guard-wasm   # F1
scripts/cargo.sh test -p guard-routing -p guard-verify-api               # F2
```

(`scripts/cargo.sh`는 WSL에 Rust가 없으면 Windows `cargo.exe`로 실행한다. Linux/CI에서는 `cargo test`와 같다.)

- **커버리지 측정(선택)**: `cargo install cargo-llvm-cov` 후 `cargo llvm-cov -p guard-routing -p guard-scorer -p guard-features --html`

## 실행 결과 (2026-12-06)

| 크레이트 | 테스트 수 | 결과 |
|---|---|---|
| guard-features | 11 | 통과 |
| guard-scorer | 21 | 통과 |
| guard-wasm | 6 | 통과 |
| guard-routing | 18 | 통과 |
| guard-verify-api | 9 | 통과 |

---

## F1. 입력 탐지 → 의심 수준 설정

### F1-1 `rules::check(fv) -> Option<HardRule>` (`crates/scorer/src/rules.rs`)

제어 흐름 (위에서부터 먼저 걸린 규칙을 반환):

| 분기 | 조건 | 결과 |
|---|---|---|
| B1 | C1 `event_count >= 50` **AND** C2 `untrusted_ratio > 0.5` | `UntrustedEvents` |
| B2 | `injected_count > 0` | `InjectedInput` |
| B3 | `native_mismatch_count >= 3` | `NativeMismatch` |
| B4 | 그 외 | `None` |

| TC ID | 테스트 함수 | 입력 | 기대 결과 | 커버 |
|---|---|---|---|---|
| UT-D01 | `no_rule_for_clean_vector` | event 500, 나머지 0 | `None` | B4 |
| UT-D02 | `untrusted_rule_boundaries` | ① event 49·ratio 1.0 ② event 50·ratio 0.5 ③ event 50·ratio 0.51 | ① None ② None ③ UntrustedEvents | B1, C1=F, C2=F, C1∧C2=T |
| UT-D03 | `injected_and_mismatch_boundaries` | injected 1 / mismatch 2 / mismatch 3 | Injected / None / NativeMismatch | B2, B3 경계 |
| UT-D04 | `rule_priority` | injected 1 + mismatch 5 | InjectedInput | B2가 B3보다 먼저 |
| — | `untrusted_rule_wins_over_injected` (기존) | ratio 0.9 + injected 5 | 차단 | B1이 B2보다 먼저 |

### F1-2 `HardRule::action()`

| TC ID | 테스트 함수 | 입력 | 기대 결과 | 커버 |
|---|---|---|---|---|
| UT-D05 | `rule_actions` | 규칙 3종 | Untrusted→Block, Injected·Mismatch→Challenge | match 3갈래 |

### F1-3 `Thresholds::tier_for(score)`, `Tier::from_u8` (`crates/scorer/src/lib.rs`)

분기: `>= 80` Trusted / `>= 50` Observe / `>= 20` Challenge / 그 외 Block.

| TC ID | 테스트 함수 | 입력 | 기대 결과 | 커버 |
|---|---|---|---|---|
| UT-D06 | `tier_for_boundaries` | 100, 80, 79, 50, 49, 20, 19, 0 | T, T, O, O, C, C, B, B | 4갈래 + 경계 |
| UT-D07 | `tier_from_u8_roundtrip` | 0~3, 4 | 왕복 일치, 4는 None | 5갈래 |

### F1-4 `Scorer::score(fv, sufficient_evidence) -> Verdict`

| 분기 | 조건 | 결과 |
|---|---|---|
| B1 | 규칙 있음, 조치 Block | 점수 0, Block |
| B2 | 규칙 있음, 조치 Challenge | 점수 `min(모델 점수, 49)`, Challenge |
| B3 | 규칙 없음, 증거 충분 | `tier_for(score)`, 최저 Challenge (모델 단독 차단 금지) |
| B4 | 규칙 없음, 증거 부족 | `tier_for(score)`, 최저 Observe |

| TC ID | 테스트 함수 | 입력 | 기대 결과 | 커버 |
|---|---|---|---|---|
| — | `untrusted_events_block` (기존) | event 100, ratio 0.9 | 0점, Block | B1 |
| — | `injected_input_only_challenges` (기존) | injected 3, 모델 중립/강한 의심 | 49점 / 0점, Challenge | B2, min 양쪽 |
| — | `native_mismatch_only_challenges` (기존) | mismatch 2 / 3 | 규칙 없음 / Challenge | B2 경계 |
| — | `model_alone_never_blocks` (기존) | 모델 강한 의심, 증거 충분 | 0점이어도 Challenge | B3 하한 |
| UT-D08 | `confident_human_is_trusted` | 모델 강한 사람, 증거 충분 | 100점, Trusted | B3 상단 |
| — | `neutral_model_scores_fifty` (기존) | 중립 모델 | 50점, Observe | B3 |
| — | `insufficient_evidence_stays_observe` (기존) | 강한 의심, 증거 부족 | Observe | B4 |

### F1-5 `FeatureExtractor` (`crates/features/src/lib.rs`)

`update(e)`: 비신뢰·주입 플래그 집계 → 종류별 match (Move / Down / KeyDown / KeyUp / 기타).
`record_native_report(injected, moves)`: C1 `dom_moves >= 5` ∧ C2 `moves == 0` ∧ C3 `prev == Some(0)`이면 불일치 +1.

| TC ID | 테스트 함수 | 입력 | 기대 결과 | 커버 |
|---|---|---|---|---|
| — | `counts_untrusted_and_injected` (기존) | 신뢰·비신뢰·주입 이동 각 1 | ratio 1/3, injected 1 | 플래그 분기 |
| — | `constant_speed_has_zero_std` (기존) | 등속 이동 10건 | 평균 2.0, 표준편차 0 | Move |
| — | `measures_click_interval_and_key_dwell` (기존) | 클릭 2, 키 누름 + 자동 반복 + 뗌 | 간격 250ms, 누름 80ms | Down, KeyDown(반복), KeyUp |
| UT-D09 | `ignores_orphan_keyup_bad_slot_and_zero_dt` | 짝 없는 KeyUp, 범주 99, 같은 시각 이동 | 누름·속도 표본 없음 | KeyUp(None), 슬롯 범위 밖, dt=0 |
| UT-D10 | `sufficient_evidence_boundary` | 이동 299 → 300 | false → true | 경계 |
| UT-D11 | `empty_snapshot_is_zero` | 이벤트 없음 | 모두 0 | 0으로 나누기 분기 |
| — | `detects_dom_moves_without_native_input` (기존) | 구간마다 DOM 10, native 0 | 불일치 3 | C1∧C2∧C3 = T |
| — | `no_mismatch_when_native_saw_moves` (기존) | 직전 native 12 / 첫 보고 | 0 | C3 = F (Some≠0, None) |
| — | `ignores_touch_pen_untrusted_and_few_moves` (기존) | 터치·펜·비신뢰·4건 | 0 | 이동 집계 조건, C1 = F |
| — | `adds_native_injected_reports` (기존) | injected u64::MAX | 포화 덧셈 | saturating 분기 |
| — | `matches_two_pass_computation` (기존, stats.rs) | 8개 표본 | 평균 5, 분산 32/7 | Welford |

### F1-6 `Engine` (`crates/wasm/src/lib.rs`) — 수집 → 특징 → 점수 연결

| 테스트 함수 | 확인 내용 |
|---|---|
| `injected_input_challenges_after_tick` | tick 전에는 점수가 바뀌지 않고, tick 후 Challenge |
| `native_report_challenges_after_tick` | 네이티브 주입 보고가 다음 tick에 반영 |
| `report_compares_against_events_pushed_before_it` | 보고 전에 쌓인 이벤트를 먼저 비교 |
| `ignores_unknown_kind` | 알 수 없는 이벤트 종류 무시 |
| `c_abi_roundtrip`, `c_abi_native_injected` | JS에 노출되는 C ABI 값 |

---

## F2. 신뢰 점수 기반 사이트 전환 (본예매 / 허니팟)

### F2-1 `ThresholdPolicy::classify`, `validate` (`crates/routing/src/policy.rs`)

`classify`: `score < mfa` LOW / `score < booking` MEDIUM / 그 외 HIGH.
`validate`: 각 임계값 1..=100 (V1), `mfa < booking` (V2).

| TC ID | 테스트 함수 | 입력 | 기대 결과 | 커버 |
|---|---|---|---|---|
| UT-R01 | `classify_covers_every_branch_at_boundaries` | 기본 정책(20/50), 0·19·20·49·50·100 | L, L, M, M, H, H | 3갈래 + 경계 |
| UT-R02 | `validate_accepts_default_and_extremes` | (20,50), (1,100) | Ok | V1·V2 통과 |
| UT-R03 | `validate_rejects_out_of_range` | (0,50), (20,101) | OutOfRange | V1 실패 (각 임계값) |
| UT-R04 | `validate_rejects_non_increasing` | (50,50), (60,40) | NotIncreasing | V2 실패 (같음·역전) |

### F2-2 `select_strategy(tier, band)` + 전략 (`crates/routing/src/strategy.rs`, Strategy 패턴)

| TC ID | 테스트 함수 | 입력 | 기대 결과 | 커버 |
|---|---|---|---|---|
| UT-R05 | `select_strategy_covers_every_branch` | (Block,HIGH), (Trusted,HIGH), (Observe,MEDIUM), (Challenge,LOW) | 격리, 입장, MFA, 캡차 | Block 우선 + 3갈래 |
| UT-R06 | `challenge_failure_actions` | 전략 4종 인증 실패 | 캡차·허니팟→격리, MFA·본예매→접근 제한 | D2 |

### F2-3 `RoutingService` (`crates/routing/src/service.rs`)

`decide` → `apply(action)`: Enter / Isolate / Challenge / Deny 4갈래.
`on_challenge_result`: 미존재·만료 / 정답 / 오답(전략의 실패 조치).
`redeem_grant`: 미존재·만료 / 다른 세션 / 이미 사용 / 성공(본예매·허니팟).
`ensure_capacity`: 여유 있음 / 가득 참(만료 정리 후 여유) / 가득 참(Overloaded).

| TC ID | 테스트 함수 | 입력 | 기대 결과 | 커버 |
|---|---|---|---|---|
| UT-R07 | `high_score_enters_real_booking` | 90점 Trusted | 본예매, `/booking.html?grant=` | apply: Enter |
| UT-R08 | `hard_block_is_isolated_with_indistinguishable_response` | 0점 Block vs 90점 | 허니팟, 클라이언트 응답 형식 동일 | apply: Isolate, D6 |
| UT-R09 | `low_and_medium_scores_get_challenges` | 10점, 30점 | 캡차, MFA | apply: Challenge 2종 |
| UT-R10 | `passing_challenge_enters_real_booking` | 정답 | 본예매 | 정답 갈래 |
| UT-R11 | `failing_challenge_follows_strategy` | 오답 (캡차/MFA) | 허니팟 / 접근 제한(`/blocked.html`) | 오답 갈래, apply: Deny |
| UT-R12 | `challenge_is_single_use_and_expires` | 두 번 답변, 만료 후 조회·답변 | NotFound | 미존재·만료 갈래 |
| UT-R13 | `grant_redeem_paths` | 다른 세션 → 정상 → 재사용 → 없는 ID → 만료 | SessionMismatch, 성공, AlreadyUsed, NotFound, NotFound | redeem 전 갈래 |
| UT-R14 | `honeypot_entry_looks_successful` | 허니팟 권한 사용 | 같은 형식 예약번호, 격리 건수 1 | isolated = true |
| UT-R15 | `policy_update_applies_immediately` | 60점, 정책 20/50 → 30/70 → 잘못된 70/30 | 본예매 → 인증(버전 2) → 거절, 버전 유지 | Observer 반영, 실패 갈래 |
| UT-R16 | `capacity_is_bounded` | 상한 2, 3번째 요청, 만료 후 요청 | Overloaded, 이후 성공(대기 1) | ensure_capacity 3갈래 |
| UT-R17 | `new_rejects_invalid_policy` | mfa 0 | Err | 생성자 검증 |
| UT-R18 | `client_response_hides_target` | 허니팟 결정 | JSON에 target·honeypot 없음 | D6 |

### F2-4 FDS API 핸들러 (`server/verify-api/src/lib.rs`)

| 테스트 함수 | 확인 내용 |
|---|---|
| `transition_routes_by_score_without_exposing_target` | 서명 토큰 → 사람은 본예매, 매크로는 허니팟. 두 응답의 키 구성이 같음 |
| `transition_rejects_invalid_token` | 위조 토큰 401 |
| `captcha_failure_then_entry_is_single_use` | 캡차 조회 → 오답 → 허니팟 입장 성공 → 재사용 409 |
| `dev_endpoints_only_in_dev_mode` | 운영 모드에서 `/v1/dev/*` 404 |
| `cors_preflight_when_origin_configured` | 허용 Origin에 CORS 응답 |
| `allows_trusted`, `blocks_block_tier`, `rejects_expired`, `rejects_bad_signature` (기존) | 토큰 검증 |
