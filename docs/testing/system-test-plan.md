# 시스템 테스트 계획 — Test Driver (Stress / Performance)

## Test Driver

`crates/test-driver` (`guard-test-driver`) 실행 파일이 시스템을 실제 구성 그대로 띄우고 외부에서 구동한다.

```
 Test Driver ──HTTP(실제 TCP)──▶ FDS API 서버 (guard-verify-api)
     │                              └ RoutingService (guard-routing)
     └── 직접 호출 ──▶ 탐지 엔진 (guard-wasm Engine = 브라우저에 들어가는 것과 같은 코드)
```

- 서버는 `127.0.0.1`의 임의 포트에 띄우고, 가상 사용자는 HTTP 클라이언트로 `전환 → (추가 인증) → 입장` 흐름을 그대로 밟는다.
- 신뢰도 토큰은 보안 브라우저가 발급하는 것과 같은 형식(Ed25519 서명)으로 만든다.
- 가상 사용자 구성(20명 주기): 정상 70%, 경계 점수(MFA) 10%, 의심 점수(캡차, 절반은 실패) 10%, 매크로(Stage 1 차단 규칙) 10%.
- 서버 응답에는 판정 결과가 없으므로(D6), 올바르게 보냈는지는 서버 내부 상태(`grant_target`)로 확인한다.

### 실행

```bash
scripts/system-test.sh            # 전체 (stress + perf), 결과 → docs/testing/system-test-report.md
scripts/system-test.sh stress     # 스트레스만
scripts/system-test.sh perf       # 성능만
scripts/system-test.sh all --quick  # 축소 규모 (약 1/10, CI·시연용)
```

직접 실행: `cargo run -p guard-test-driver --release -- [all|perf|stress] [--quick] [--report <path>]`.
실패한 케이스가 있으면 종료 코드 1을 돌려준다. 성능 수치는 반드시 `--release`로 잰다.

## Stress Test

정상 범위를 넘는 부하와 입력에서 오류 없이 버티는지, 그리고 판정이 틀어지지 않는지 확인한다.

| ID | 시나리오 | 부하 (full / quick) | 통과 기준 | 관련 기능 |
|---|---|---|---|---|
| STRESS-01 | 예매 오픈 순간 동시 접속 폭주. 부하 중 관리자가 정책을 5ms마다 갱신 | 사용자 2,000명, 동시 500 / 200명, 동시 100 | 오류 0, 잘못된 전환 0, 허니팟 입장 수 = 매크로 + 캡차 실패 수 | F2 |
| STRESS-02 | 같은 입장 권한을 동시에 여러 번 사용 (재사용 공격) | 동시 500 / 100 | 성공 정확히 1, 나머지 409 | F2 |
| STRESS-03 | 대기 권한 상한(메모리 상한)을 넘는 요청 | 상한 5,000에 7,500건 / 500에 750건 | 상한까지 성공, 초과분 503, 이후 서버 정상 | F2 |
| STRESS-04 | 점수 갱신 없이 링버퍼 용량의 10배 이벤트 | 81,920건 | 패닉 없음, 오래된 73,728건만 버림, 점수 0~100 | F1 |
| STRESS-05 | 비정상 입력 퍼징: NaN·무한대 좌표, 알 수 없는 종류, 역행 시각, u64 최대 보고값 | 200,000건 / 20,000건 | 패닉 없음, 점수 항상 0~100 | F1 |

## Performance Test

| ID | 측정 | 방법 | 통과 기준 (근거) |
|---|---|---|---|
| PERF-01 | 이벤트당 처리 지연 (기록 + 특징 갱신) | 200ms마다 40건씩 사람 같은 입력, 5,000구간 | p99 < 50µs (계획서 8장 지연 예산) |
| PERF-02 | 점수 산출(tick) 지연 | 위와 같음 | p99 < 1ms (계획서 8장) |
| PERF-03 | 토큰 검증 API 응답 지연 | 순차 3,000건, HTTP 왕복 | p99 < 5ms (verify-api 목표) |
| PERF-04 | 사이트 전환 API 응답 지연 | 순차 3,000건, 사용자 유형 섞음 | p99 < 5ms |
| PERF-05 | 전환 API 처리량 | 동시 연결 64, 40,000건 | ≥ 1,000 req/s |

참고: PERF-01·02는 네이티브 빌드에서 잰 엔진 코드 경로다. 브라우저 안 WASM 실행은 이보다 느리므로, 실제 브라우저 기준 수치는 `cargo bench -p guard-bench`와 수집기 통합 테스트로 함께 본다.

## 결과

최신 실행 결과: [system-test-report.md](system-test-report.md)
