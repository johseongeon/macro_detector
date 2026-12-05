# Guard Browser — 행동 기반 매크로 탐지 보안 브라우저

콘서트·대중교통 예매 사이트 전용 데스크톱 브라우저(.exe)입니다.
WebAssembly로 마우스·키보드 행동을 수집하고 분석해 사용자별 **신뢰도 점수**를 산출합니다.

최우선 목표는 **① 오판 최소화**, **② 최저 지연**입니다. 자세한 내용은 [계획서](plan.html)를 참고하세요.

## 구조

| 경로 | 설명 | 언어 |
|---|---|---|
| `apps/browser/` | Tauri 셸(.exe), 수집기 부트스트랩, 네이티브 입력 감시 | Rust, JS |
| `crates/collector/` | 이벤트 레코드(24바이트)와 고정 크기 링버퍼 | Rust |
| `crates/features/` | 증분 특징 추출기 (이벤트당 O(1)) | Rust |
| `crates/scorer/` | Stage 1 규칙 + Stage 2 GBDT 추론 + 확률 보정 | Rust |
| `crates/token/` | 신뢰도 토큰 서명·검증 (Ed25519) | Rust |
| `crates/wasm/` | 페이지에 주입되는 WASM 엔진 (import 없는 C ABI) | Rust |
| `crates/replay/` | 수집한 세션을 같은 엔진으로 재생해 학습용 특징 추출 (`guard-replay`) | Rust |
| `crates/routing/` | 신뢰 점수로 본예매·추가 인증·허니팟 전환 결정 (`guard-routing`) | Rust |
| `crates/test-driver/` | 시스템 테스트 드라이버: 스트레스·성능 테스트 (`guard-test-driver`) | Rust |
| `server/verify-api/` | FDS API 서버: 토큰 검증, 사이트 전환·추가 인증·입장 (axum) | Rust |
| `server/deep-analyzer/` | Stage 3 정밀 분석 서버 (FastAPI) | Python |
| `sdk/web/` | 예매 사이트 연동 SDK | TypeScript |
| `ml/` | 모델 학습, FlatForest 내보내기, FPR 중심 평가 | Python |
| `bench/` | 지연 시간 벤치마크 (criterion) | Rust |
| `testbed/` | 모의 예매 사이트 + 학습 데이터 수집 서버 | HTML/JS, Python |
| `redteam/` | 난이도별 매크로 재현 도구 (내부 전용) | — |

## 시작하기

### 필요 도구
- Rust stable (`rustup`, `wasm32-unknown-unknown` 타깃 — `rust-toolchain.toml`이 자동 설치)
- Node.js 24 이상
- Python 3.11 이상
- 브라우저 셸 빌드: Windows + WebView2, `cargo install tauri-cli`

### 자주 쓰는 명령

```bash
# Rust: 테스트 (브라우저 셸 제외)
cargo test

# WASM 엔진 빌드 + 수집기 통합 테스트 (브라우저 셸은 build.rs가 자동으로 빌드해 내장)
cargo build -p guard-wasm --target wasm32-unknown-unknown --release
node --test apps/browser/bootstrap/collector-bootstrap.test.mjs

# 지연 벤치마크
cargo bench -p guard-bench

# 검증 API 실행
GUARD_VERIFYING_KEY=<base64url 공개키> cargo run -p guard-verify-api

# 브라우저 셸 (Windows)
cd apps/browser/src-tauri && cargo tauri dev

# 웹 SDK
cd sdk/web && npm install && npm test

# ML
cd ml && pip install -e ".[dev]" && pytest

# 테스트베드 + 데이터 수집 서버
python3 testbed/server.py

# 코딩 표준 검사 / 시스템 테스트(스트레스·성능) / 30초 데모 환경
scripts/check-standards.sh
scripts/system-test.sh
scripts/demo.sh
```

WSL에 Rust가 없으면 `scripts/cargo.sh <인자>`가 Windows의 `cargo.exe`로 대신 실행합니다.
테스트 문서는 [docs/testing/](docs/testing/README.md), 데모 시나리오는 [docs/demo/demo-scenario.md](docs/demo/demo-scenario.md)에 있습니다.

## 사이트 전환 (본예매 / 허니팟)

예매 버튼을 누르면 FDS API 서버가 신뢰 점수로 이동할 곳을 정합니다. 응답에는 이동 주소만 있고 판정 결과는 없습니다.

| 조건 | 이동 | 추가 인증 실패 시 |
|---|---|---|
| Stage 1 차단 규칙 (`Tier::Block`) | 허니팟 (본예매와 같은 화면·주소 형식) | — |
| 점수 < `mfa_threshold`(20) | 보안 캡차 | 허니팟 |
| 점수 < `booking_threshold`(50) | MFA | 접근 제한 |
| 그 외 | 본예매 | — |

FDS 서버를 `GUARD_DEV_MODE=1`로 실행하면 토큰 없이 점수로 전환하는 `/v1/dev/transition`과 CORS(`http://localhost:5173`)가 켜집니다.
서명 토큰 발급(Phase 3) 전까지 테스트베드는 이 개발용 경로를 씁니다.

## 학습 데이터 수집

1. `python3 testbed/server.py`를 실행하고, 보안 브라우저에서 "로컬 테스트베드 열기"를 누릅니다.
2. 예매 흐름을 진행한 뒤 "학습 데이터 저장" 패널에서 라벨(사람/매크로), 도구, 참가자 ID를 입력하고 저장합니다.
   세션은 `ml/datasets/raw/YYYY-MM-DD/<세션 ID>.json`에 저장됩니다(커밋되지 않음).
   새 세션은 새로 고침(F5) 후 시작합니다. 매크로 시뮬레이션을 누른 세션은 매크로로만 저장됩니다.
3. 특징을 추출하고 학습 행렬로 변환합니다.

```bash
cargo run -p guard-replay --release -- -o ml/datasets/processed/features.jsonl ml/datasets/raw
cd ml && python -m guard_ml.datasets.features datasets/processed/features.jsonl --out datasets/processed/data.npz
```

`guard-replay`는 브라우저에 들어가는 것과 같은 엔진(`guard_wasm::Engine`)으로 세션을 재생합니다.
그래서 학습 데이터의 특징이 실제 판정 시점의 특징과 정확히 같습니다.

저장되는 것은 마우스 좌표·시각, 키 범주(문자/숫자 등), 네이티브 입력 보고뿐이며 실제 입력 문자는 저장하지 않습니다.
세션 기록과 `exportSession()`은 개발용 호스트(localhost)에서만 동작합니다.

## Windows 실행 파일 빌드

결과물은 `dist/`에 생성됩니다(커밋되지 않음).

- `guard-browser.exe` — 단독 실행 파일 (WebView2 런타임 필요, Windows 11 기본 포함)
- `Guard Browser_<버전>_x64-setup.exe` — NSIS 설치 파일 (WebView2가 없으면 설치 중 자동 설치)

**WSL에서 빌드** (Windows 쪽에 Rust, MSVC 빌드 도구, tauri-cli 필요)

```bash
scripts/build-windows.sh                # exe + 설치 파일
scripts/build-windows.sh --no-installer # exe만
```

**Windows에서 직접 빌드**

```powershell
cargo install tauri-cli --version "^2" --locked   # 최초 1회
cd apps\browser\src-tauri
cargo tauri build --bundles nsis
```

## 언어 간 계약

다음 값은 여러 언어에 중복 정의되어 있으므로 함께 수정해야 합니다.

- 특징 순서: `crates/features/src/lib.rs` `FEATURE_NAMES` ↔ `ml/guard_ml/feature_schema.py` ↔ `collector-bootstrap.js` (테스트로 일치 검사)
- WASM 함수(`guard_*`): `crates/wasm/src/lib.rs` ↔ `collector-bootstrap.js`
- 세션 파일 형식: `collector-bootstrap.js` `exportSession()` ↔ `testbed/server.py` ↔ `crates/replay`
- 이벤트 종류·플래그·키 범주: `crates/collector/src/lib.rs` ↔ `apps/browser/bootstrap/collector-bootstrap.js`
- 리프 표식 `LEAF`: `crates/scorer/src/gbdt.rs` ↔ `ml/guard_ml/export/flat_forest.py`
- 조치 단계 값: `guard_scorer::Tier` ↔ `crates/wasm`, `server/verify-api`
