#!/usr/bin/env bash
# 코딩 표준 검사 (docs/testing/coding-standards.md).
#
# 1. rustfmt        — 서식 (cargo fmt --check)
# 2. clippy         — 정적 분석, 경고 0건 (-D warnings)
# 3. 명명 규칙      — rustc nonstandard_style 린트를 오류로 승격
#                     (함수·변수 snake_case, 타입 UpperCamelCase, 상수 SCREAMING_SNAKE_CASE)
# 4. JS 문법        — node --check (수집기·테스트베드)
# 5. Python 문법    — py_compile (테스트베드 서버)
set -euo pipefail
cd "$(dirname "$0")/.."

fail=0
step() { echo; echo "==> $*"; }

step "rustfmt"
scripts/cargo.sh fmt --all --check || fail=1

step "clippy + 명명 규칙 (nonstandard_style)"
scripts/cargo.sh clippy --all-targets -- -D warnings -D nonstandard_style || fail=1

step "JavaScript 문법"
for f in apps/browser/bootstrap/collector-bootstrap.js testbed/app.js testbed/fds.js; do
  node --check "$f" && echo "ok  $f" || fail=1
done

step "Python 문법"
python3 -m py_compile testbed/server.py testbed/test_server.py && echo "ok  testbed/*.py" || fail=1

echo
if [ "$fail" = 0 ]; then echo "코딩 표준 검사 통과"; else echo "코딩 표준 검사 실패" >&2; fi
exit "$fail"
