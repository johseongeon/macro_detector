#!/usr/bin/env bash
# cargo 실행 래퍼. 이 환경에 cargo가 있으면 그대로 쓰고,
# WSL에 Rust가 없으면 Windows의 cargo.exe로 실행한다 (scripts/build-windows.sh와 같은 방식).
#
# 사용법: scripts/cargo.sh <cargo 인자...>        예) scripts/cargo.sh test
#        CARGO_ENV="GUARD_DEV_MODE=1" scripts/cargo.sh run -p guard-verify-api
#
# Windows 실행 시 소스를 %LOCALAPPDATA%\Temp\guard-build\src로 복사해 빌드하므로,
# cargo fmt처럼 파일을 고치는 명령은 저장소에 반영되지 않는다 (검사는 --check로).
set -euo pipefail

repo="$(cd "$(dirname "$0")/.." && pwd)"

if command -v cargo >/dev/null 2>&1; then
  cd "$repo"
  if [ -n "${CARGO_ENV:-}" ]; then
    # shellcheck disable=SC2086
    exec env $CARGO_ENV cargo "$@"
  fi
  exec cargo "$@"
fi

command -v cmd.exe >/dev/null || { echo "error: cargo가 없습니다 (https://rustup.rs)" >&2; exit 1; }

win_local="$(cd /mnt/c && cmd.exe /c "echo %LOCALAPPDATA%" 2>/dev/null | tr -d '\r')"
build_win="$win_local\\Temp\\guard-build"
build="$(wslpath -u "$build_win")"

mkdir -p "$build/src"
tar -C "$repo" --exclude=./.git --exclude=./target --exclude=./dist \
  --exclude='*/node_modules' --exclude='*/__pycache__' --exclude='./ml/.venv' -cf - . \
  | tar -C "$build/src" -xf -

env_lines=""
for kv in ${CARGO_ENV:-}; do env_lines+="set \"$kv\""$'\r\n'; done
# 따옴표·공백이 WSL→cmd 전달 과정에서 깨지지 않도록 임시 .cmd 파일로 실행한다.
printf '@echo off\r\nset "PATH=%%USERPROFILE%%\\.cargo\\bin;%%PATH%%"\r\nset "CARGO_TARGET_DIR=%s\\target"\r\n%scd /d %s\\src\r\ncargo %s\r\n' \
  "$build_win" "$env_lines" "$build_win" "$*" > "$build/run-$$.cmd"
trap 'rm -f "$build/run-$$.cmd"' EXIT
(cd /mnt/c && cmd.exe /c "$build_win\\run-$$.cmd") 2>&1 | tr -d '\r'
exit "${PIPESTATUS[0]}"
