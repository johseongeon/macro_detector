#!/usr/bin/env bash
# 시스템 테스트 (Test Driver: crates/test-driver) — 스트레스 + 성능.
#
# 사용법: scripts/system-test.sh [all|perf|stress] [--quick]
# 결과는 docs/testing/system-test-report.md에 저장한다.
set -euo pipefail
cd "$(dirname "$0")/.."

report="docs/testing/system-test-report.md"
# Windows cargo로 실행하면 작업 폴더가 복사본이므로, 표준 출력에서 리포트를 받아 저장한다.
scripts/cargo.sh run -p guard-test-driver --release --quiet -- "${@:-all}" \
  | tee /dev/stderr | sed -n '/^# 시스템 테스트 결과/,$p' > "$report"
echo "report: $report" >&2
