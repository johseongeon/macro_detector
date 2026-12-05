"""테스트베드 + 학습 데이터 수집 서버 (표준 라이브러리만 사용).

- GET  /...            testbed/ 정적 파일
- POST /api/sessions   세션 기록 저장 → ml/datasets/raw/YYYY-MM-DD/<session_id>.json

실행: python3 testbed/server.py [--port 5173] [--host 127.0.0.1] [--data-dir ml/datasets/raw]

저장 형식은 crates/replay(guard-replay)가 읽는 세션 파일 형식과 같다.
세션 ID와 수집 시각은 서버가 정한다(클라이언트 값을 믿지 않는다).
"""

import argparse
import json
import math
import os
import re
import uuid
from datetime import datetime, timezone
from functools import partial
from http import HTTPStatus
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO = HERE.parent

SESSION_FORMAT_VERSION = 1
MAX_BODY_BYTES = 64 * 1024 * 1024
MAX_RECORDS = 500_000
LABELS = {"human", "macro"}
MAX_TOOL_LEN = 100
PARTICIPANT_RE = re.compile(r"^[A-Za-z0-9_-]{0,64}$")


def _is_number(v) -> bool:
    return isinstance(v, (int, float)) and not isinstance(v, bool) and math.isfinite(v)


def validate_session(obj) -> dict:
    """요청 본문을 검증하고 저장할 세션(메타데이터 포함)을 만든다. 잘못되면 ValueError."""
    if not isinstance(obj, dict):
        raise ValueError("body must be a JSON object")
    if obj.get("version") != SESSION_FORMAT_VERSION:
        raise ValueError(f"version must be {SESSION_FORMAT_VERSION}")

    label = obj.get("label")
    if label not in LABELS:
        raise ValueError(f"label must be one of {sorted(LABELS)}")
    tool = obj.get("tool", "")
    if not isinstance(tool, str) or len(tool) > MAX_TOOL_LEN:
        raise ValueError(f"tool must be a string of at most {MAX_TOOL_LEN} chars")
    participant = obj.get("participant", "")
    if not isinstance(participant, str) or not PARTICIPANT_RE.match(participant):
        raise ValueError("participant must match [A-Za-z0-9_-]{0,64}")
    truncated = obj.get("truncated", False)
    if not isinstance(truncated, bool):
        raise ValueError("truncated must be a boolean")

    records = obj.get("records")
    if not isinstance(records, list) or not 0 < len(records) <= MAX_RECORDS:
        raise ValueError(f"records must be a non-empty list of at most {MAX_RECORDS}")
    for i, r in enumerate(records):
        ok = (
            isinstance(r, list)
            and all(_is_number(v) for v in r)
            and ((len(r) == 7 and r[0] == 0) or (len(r) == 4 and r[0] == 1))
        )
        if not ok:
            raise ValueError(f"record {i} is malformed")

    return {
        "version": SESSION_FORMAT_VERSION,
        "session_id": str(uuid.uuid4()),
        "collected_at": datetime.now(timezone.utc).isoformat(timespec="seconds"),
        "label": label,
        "tool": tool.strip(),
        "participant": participant,
        "truncated": truncated,
        "records": records,
    }


def save_session(session: dict, data_dir: Path) -> Path:
    day_dir = data_dir / session["collected_at"][:10]
    day_dir.mkdir(parents=True, exist_ok=True)
    path = day_dir / f"{session['session_id']}.json"
    tmp = path.with_suffix(".json.tmp")
    tmp.write_text(json.dumps(session, separators=(",", ":")), encoding="utf-8")
    os.replace(tmp, path)  # 원자적 교체: 읽는 쪽이 반쯤 쓰인 파일을 보지 않게
    return path


class Handler(SimpleHTTPRequestHandler):
    data_dir: Path = REPO / "ml" / "datasets" / "raw"

    def end_headers(self):
        # 개발용 서버: 테스트베드를 고친 뒤 브라우저(WebView2)가 옛 파일을 캐시해 쓰지 않게 한다.
        self.send_header("Cache-Control", "no-store")
        super().end_headers()

    def do_POST(self):
        if self.path != "/api/sessions":
            self._json(HTTPStatus.NOT_FOUND, {"error": "not found"})
            return
        try:
            length = int(self.headers.get("Content-Length", "0"))
        except ValueError:
            length = -1
        if not 0 < length <= MAX_BODY_BYTES:
            self._json(HTTPStatus.REQUEST_ENTITY_TOO_LARGE, {"error": "invalid body size"})
            return
        try:
            session = validate_session(json.loads(self.rfile.read(length)))
        except (ValueError, json.JSONDecodeError) as err:
            self._json(HTTPStatus.BAD_REQUEST, {"error": str(err)})
            return
        path = save_session(session, self.data_dir)
        self.log_message("saved %s (%s, %d records)", path.name, session["label"], len(session["records"]))
        self._json(
            HTTPStatus.CREATED,
            {"session_id": session["session_id"], "records": len(session["records"])},
        )

    def _json(self, status: HTTPStatus, body: dict) -> None:
        data = json.dumps(body).encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)


def main() -> None:
    parser = argparse.ArgumentParser(description="테스트베드 + 학습 데이터 수집 서버")
    parser.add_argument("--host", default="127.0.0.1")
    parser.add_argument("--port", type=int, default=5173)
    parser.add_argument("--data-dir", type=Path, default=Handler.data_dir)
    args = parser.parse_args()

    Handler.data_dir = args.data_dir.resolve()
    server = ThreadingHTTPServer((args.host, args.port), partial(Handler, directory=str(HERE)))
    print(f"testbed: http://{args.host}:{args.port}/  (sessions → {Handler.data_dir})")
    try:
        server.serve_forever()
    except KeyboardInterrupt:
        pass


if __name__ == "__main__":
    main()
