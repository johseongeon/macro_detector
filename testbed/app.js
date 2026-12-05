// 모의 예매 흐름: 카운트다운 → 좌석 선택 → 예매 버튼 → FDS 사이트 전환.
// 예매 버튼을 누르면 FDS API 서버가 신뢰 점수로 본예매 / 추가 인증 / 허니팟 중 하나의 주소를 준다.
//
// 쿼리: ?delay=<초> 예매 오픈 대기 시간(기본 10), ?fds=<주소> FDS API 서버(기본 http://localhost:8080)

import { FDS_URL, fdsRequest, startSession } from "./fds.js";

// 예매 오픈 대기 시간. ?delay=로 지정하면 같은 탭에서 유지된다 (시연용 단축).
const delayParam = new URLSearchParams(location.search).get("delay");
if (delayParam !== null) sessionStorage.setItem("guard-open-delay", delayParam);
const OPEN_DELAY_SEC = Number(sessionStorage.getItem("guard-open-delay") ?? 10);
const ROWS = 6;
const COLS = 12;

const seatsEl = document.getElementById("seats");
const bookBtn = document.getElementById("book");
const resultEl = document.getElementById("result");
const countdownEl = document.getElementById("countdown");
const guardEl = document.getElementById("guard-status");

let selected = null;

for (let r = 0; r < ROWS; r++) {
  for (let c = 0; c < COLS; c++) {
    const seat = document.createElement("button");
    seat.className = "seat";
    seat.setAttribute("aria-label", `${String.fromCharCode(65 + r)}열 ${c + 1}번`);
    seat.setAttribute("aria-pressed", "false");
    seat.disabled = Math.random() < 0.3;
    seat.addEventListener("click", () => {
      selected?.setAttribute("aria-pressed", "false");
      selected = seat;
      seat.setAttribute("aria-pressed", "true");
    });
    seatsEl.append(seat);
  }
}

guardEl.textContent = window.__GUARD__ ? "보안 브라우저 감지됨" : "일반 브라우저 (수집 비활성)";

let remaining = OPEN_DELAY_SEC;
countdownEl.textContent = remaining;
const timer = setInterval(() => {
  remaining -= 1;
  countdownEl.textContent = Math.max(remaining, 0);
  if (remaining <= 0) {
    clearInterval(timer);
    bookBtn.disabled = false;
  }
}, 1000);

const sessionId = startSession();

bookBtn.addEventListener("click", async () => {
  if (!selected) {
    resultEl.textContent = "좌석을 먼저 선택하세요.";
    return;
  }
  // TODO(Phase 3): 서명 토큰 발급(getToken)이 구현되면 POST /v1/transition { token }으로 교체.
  // 그 전까지는 개발용 호스트에서만 제공되는 엔진 점수로 개발용 전환 API를 호출한다.
  const verdict = window.__GUARD__?.debug?.();
  if (!verdict) {
    resultEl.textContent = window.__GUARD__
      ? "탐지 엔진을 불러오는 중입니다. 잠시 후 다시 시도하세요."
      : "보안 브라우저에서만 예매할 수 있습니다.";
    return;
  }
  bookBtn.disabled = true;
  resultEl.textContent = "예매 페이지로 이동 중…";
  try {
    const next = await fdsRequest("/v1/dev/transition", {
      session_id: sessionId,
      score: verdict.score,
      tier: verdict.tier,
    });
    location.assign(next.redirect_url);
  } catch (err) {
    bookBtn.disabled = false;
    resultEl.textContent = `FDS 서버 연결 실패 (${FDS_URL}): ${err.message}`;
  }
});

// ---- 개발용 신뢰도 패널 ----
// __GUARD__.debug()는 개발용 호스트(localhost)에서만 제공된다.

const TIER_LABELS = { trusted: "신뢰", observe: "관찰", challenge: "확인", block: "차단" };
const RULE_LABELS = {
  injected_input: "규칙: OS 수준 주입 입력 감지",
  untrusted_events: "규칙: 스크립트 생성 이벤트 감지",
  native_mismatch: "규칙: OS 입력 없는 마우스 이동 감지",
};
const SHOWN_FEATURES = {
  event_count: "이벤트 수",
  move_count: "마우스 이동",
  speed_mean: "평균 속도 (px/ms)",
  speed_std: "속도 표준편차",
  click_interval_mean_ms: "클릭 간격 평균 (ms)",
  key_dwell_mean_ms: "키 누름 평균 (ms)",
  untrusted_ratio: "비신뢰 이벤트 비율",
  injected_count: "주입 입력 수",
  native_mismatch_count: "OS–DOM 불일치 구간",
};

const debugEl = document.getElementById("debug");
const scoreEl = document.getElementById("score");
const tierEl = document.getElementById("tier");
const ruleEl = document.getElementById("rule");
const meterEl = document.getElementById("meter-fill");
const featuresEl = document.getElementById("features");

const featureCells = {};
for (const [key, label] of Object.entries(SHOWN_FEATURES)) {
  const row = document.createElement("div");
  const dt = document.createElement("dt");
  const dd = document.createElement("dd");
  dt.textContent = label;
  row.append(dt, dd);
  featuresEl.append(row);
  featureCells[key] = dd;
}

function renderDebug() {
  const d = window.__GUARD__?.debug?.();
  if (!d) return;
  debugEl.hidden = false;
  scoreEl.textContent = d.score;
  tierEl.dataset.tier = d.tier;
  tierEl.textContent = TIER_LABELS[d.tier] ?? d.tier;
  ruleEl.textContent = d.rule ? RULE_LABELS[d.rule] ?? d.rule : "";
  meterEl.style.width = `${d.score}%`;
  for (const [key, cell] of Object.entries(featureCells)) {
    const v = d.features[key];
    cell.textContent = Number.isInteger(v) ? v : v.toFixed(3);
  }
}
setInterval(renderDebug, 250);

let simulated = false;

// 스크립트로 직선 이동 + 클릭을 흉내 낸다. dispatchEvent로 만든 이벤트는 isTrusted=false다.
document.getElementById("simulate").addEventListener("click", () => {
  // 시뮬레이션 이벤트가 섞인 세션은 사람 데이터로 저장하지 않는다.
  simulated = true;
  document.querySelector('input[name="label"][value="macro"]').checked = true;
  document.querySelector('input[name="label"][value="human"]').disabled = true;
  const toolEl = document.getElementById("tool");
  if (!toolEl.value) toolEl.value = "testbed-simulation";
  const target = document.querySelector(".seat:not(:disabled)");
  const rect = target.getBoundingClientRect();
  const endX = rect.left + rect.width / 2;
  const endY = rect.top + rect.height / 2;
  const steps = 600;
  for (let i = 0; i <= steps; i++) {
    const init = { bubbles: true, clientX: (endX * i) / steps, clientY: (endY * i) / steps };
    document.body.dispatchEvent(new PointerEvent("pointermove", init));
  }
  const at = { bubbles: true, clientX: endX, clientY: endY };
  target.dispatchEvent(new PointerEvent("pointerdown", at));
  target.dispatchEvent(new PointerEvent("pointerup", at));
  target.click();
  // 매크로처럼 곧바로 예매 버튼까지 누른다. 엔진 점수 갱신(200ms 주기)을 기다린 뒤 누른다.
  setTimeout(() => {
    if (!bookBtn.disabled) bookBtn.click();
  }, 500);
});

// ---- 학습 데이터 저장 ----
// __GUARD__.exportSession()은 개발용 호스트에서만 제공된다. 저장은 testbed/server.py가 받는다.

const collectEl = document.getElementById("collect");
const saveBtn = document.getElementById("save-session");
const collectStatus = document.getElementById("collect-status");
if (window.__GUARD__?.exportSession) collectEl.hidden = false;

saveBtn.addEventListener("click", async () => {
  const session = window.__GUARD__.exportSession();
  const payload = {
    ...session,
    label: document.querySelector('input[name="label"]:checked').value,
    tool: document.getElementById("tool").value.trim(),
    participant: document.getElementById("participant").value.trim(),
  };
  saveBtn.disabled = true;
  collectStatus.textContent = `저장 중… (${session.records.length}건)`;
  try {
    const res = await fetch("/api/sessions", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(payload),
    });
    const body = await res.json();
    if (!res.ok) throw new Error(body.error ?? res.status);
    // 같은 세션을 두 번 저장하면 중복 데이터가 되므로, 새 세션은 새로 고침으로 시작한다.
    collectStatus.textContent = `저장 완료: ${body.session_id} (${body.records}건). 새 세션은 새로 고침(F5) 후 시작하세요.`;
  } catch (err) {
    saveBtn.disabled = false;
    collectStatus.textContent = `저장 실패: ${err.message} (testbed/server.py로 실행했는지 확인하세요)`;
  }
});
