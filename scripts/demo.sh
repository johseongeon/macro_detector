#!/usr/bin/env bash
# 시연 환경 실행: FDS API 서버(개발 모드) + 테스트베드. Ctrl+C로 둘 다 종료한다.
#
# 준비: 보안 브라우저를 최신 코드로 빌드해 둔다 (scripts/build-windows.sh --no-installer).
# 시나리오: docs/demo/demo-scenario.md
set -euo pipefail
cd "$(dirname "$0")/.."

cleanup() {
  [ -n "${fds_pid:-}" ] && kill "$fds_pid" 2>/dev/null || true
  [ -n "${testbed_pid:-}" ] && kill "$testbed_pid" 2>/dev/null || true
  # Windows cargo로 띄운 서버는 WSL 프로세스를 종료해도 남으므로 직접 정리한다.
  if command -v taskkill.exe >/dev/null 2>&1; then
    (cd /mnt/c && taskkill.exe /IM guard-verify-api.exe /F >/dev/null 2>&1) || true
  fi
}
trap cleanup EXIT INT TERM

echo "==> FDS API 서버 빌드·실행 (개발 모드, http://localhost:8080)"
CARGO_ENV="GUARD_DEV_MODE=1 RUST_LOG=info" scripts/cargo.sh run -p guard-verify-api --release --quiet &
fds_pid=$!

echo "==> 테스트베드 실행 (http://localhost:5173)"
python3 testbed/server.py &
testbed_pid=$!

cat <<'MSG'

준비되면 보안 브라우저(dist/guard-browser.exe)에서 "시연 모드로 열기"를 누르세요.
  - 일반 사용: 마우스로 좌석 선택 → 예매하기 → 예매 완료 (서버 판정: 본예매)
  - 매크로:   새로 고침 → "매크로 시뮬레이션" → 자동 예매 → 같은 완료 화면 (서버 판정: 허니팟)
종료: Ctrl+C
MSG
wait
