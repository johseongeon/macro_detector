// 수집기 부트스트랩. Tauri initialization_script로 모든 페이지에 주입된다.
//
// 브라우저 셸(main.rs)이 이 파일을 IIFE로 감싸고, 그 안에 WASM 엔진 바이트를
// `GUARD_ENGINE_WASM_B64` 상수로 넣어 준다. 그래서 페이지 전역에는 `__GUARD__`만 노출된다.
//
// 이벤트 종류·플래그·키 범주·특징 이름은 crates/collector, crates/features와 반드시 일치해야 한다.
(() => {
  "use strict";

  // TODO(Phase 1): 서버에서 받은 서명된 허용 목록으로 교체
  const ALLOWED_HOSTS = ["localhost", "127.0.0.1"];
  // 점수·특징을 페이지에 노출하는 개발용 호스트. 운영 호스트에서는 절대 노출하지 않는다
  // (매크로가 점수를 읽고 행동을 조정할 수 있으므로).
  const DEBUG_HOSTS = ["localhost", "127.0.0.1"];
  if (!ALLOWED_HOSTS.includes(location.hostname) || window.__GUARD__) return;

  const KIND = { move: 1, down: 2, up: 3, wheel: 4, keydown: 5, keyup: 6, focus: 7, blur: 8, visibility: 9 };
  const FLAG_TRUSTED = 1 << 0;
  const FLAG_COALESCED = 1 << 2;
  const KEY = { other: 0, letter: 1, digit: 2, modifier: 3, navigation: 4, function: 5, whitespace: 6 };
  const TIER_NAMES = ["block", "challenge", "observe", "trusted"];
  const RULE_NAMES = [null, "injected_input", "untrusted_events", "native_mismatch"];
  const POINTER = { mouse: 0, pen: 1, touch: 2 };
  const FEATURE_NAMES = [
    "event_count",
    "move_count",
    "speed_mean",
    "speed_std",
    "click_interval_mean_ms",
    "click_interval_std_ms",
    "key_dwell_mean_ms",
    "key_dwell_std_ms",
    "untrusted_ratio",
    "injected_count",
    "native_mismatch_count",
  ];

  // 점수 갱신 주기. 예매 클릭 시에는 새로 계산하지 않고 마지막 값을 쓴다.
  // TODO(Phase 1): 계획서대로 SharedArrayBuffer 링버퍼 + Worker로 옮기기
  const TICK_MS = 200;
  // 엔진 로드 전 대기열 상한(이벤트 수). 넘치면 이후 이벤트는 버린다.
  const MAX_PENDING = 8192;
  const STRIDE = 6;

  let engine = null;
  const pending = [];

  // 학습 데이터 수집용 세션 기록. 개발용 호스트에서만 켠다.
  // 엔진에 실제로 전달된 이벤트·보고만, 전달 순서 그대로 남긴다. 그래야 리플레이 도구
  // (crates/replay)가 같은 엔진 코드로 같은 특징을 재현할 수 있다.
  //   이벤트: [0, kind, flags, t_us, x, y, extra]
  //   네이티브 보고: [1, t_us, injected, native_moves]
  const SESSION_FORMAT_VERSION = 1;
  const MAX_RECORDS = 500_000;
  const recording = DEBUG_HOSTS.includes(location.hostname) ? [] : null;
  let recordingTruncated = false;

  function keep(rec) {
    if (!recording) return;
    if (recording.length < MAX_RECORDS) recording.push(rec);
    else recordingTruncated = true;
  }

  // 실제 키 값은 기록하지 않고 범주만 남긴다.
  function keyCategory(e) {
    const c = e.code || "";
    if (c.startsWith("Key")) return KEY.letter;
    if (c.startsWith("Digit") || c.startsWith("Numpad")) return KEY.digit;
    if (/^(Shift|Control|Alt|Meta)/.test(c)) return KEY.modifier;
    if (/^(Arrow|Home|End|Page|Tab)/.test(c)) return KEY.navigation;
    if (/^F\d+$/.test(c)) return KEY.function;
    if (c === "Space" || c === "Enter") return KEY.whitespace;
    return KEY.other;
  }

  function record(kind, e, x, y, extra, extraFlags) {
    const flags = (e.isTrusted ? FLAG_TRUSTED : 0) | (extraFlags || 0);
    const tUs = e.timeStamp * 1000;
    if (engine) {
      engine.guard_push(kind, flags, tUs, x, y, extra);
    } else if (pending.length < MAX_PENDING * STRIDE) {
      pending.push(kind, flags, tUs, x, y, extra);
    } else {
      return;
    }
    keep([0, kind, flags, tUs, x, y, extra]);
  }

  async function loadEngine() {
    if (typeof GUARD_ENGINE_WASM_B64 !== "string") {
      throw new Error("engine bytes missing (bootstrap must be injected by the Guard Browser shell)");
    }
    const bytes = Uint8Array.from(atob(GUARD_ENGINE_WASM_B64), (c) => c.charCodeAt(0));
    const { instance } = await WebAssembly.instantiate(bytes, {});
    const ex = instance.exports;
    for (let i = 0; i < pending.length; i += STRIDE) {
      ex.guard_push(pending[i], pending[i + 1], pending[i + 2], pending[i + 3], pending[i + 4], pending[i + 5]);
    }
    pending.length = 0;
    engine = ex;
    engine.guard_tick();
    setInterval(() => engine.guard_tick(), TICK_MS);
  }

  // 브라우저 셸(main.rs)이 webview.eval()로 주기적으로(200ms) 호출한다.
  // - injected: OS 수준 주입 입력 수
  // - nativeMoves: OS 입력 훅이 본 실제 마우스 이동 수 (DOM 이동과 비교해 불일치 탐지)
  // 엔진 로드 전 보고는 버린다. 불일치 비교는 같은 구간의 DOM 이벤트가 있어야 의미가 있다.
  // 페이지 스크립트도 호출할 수 있지만, 자기 점수를 낮추는 것 외에는 할 수 있는 일이 없다.
  // TODO(Phase 4): 페이지가 호출할 수 없는 인증된 채널(WebView2 host object 등)로 교체
  const MAX_REPORT = 1_000_000;
  function reportNative(injected, nativeMoves) {
    const valid = (n) => Number.isInteger(n) && n >= 0 && n <= MAX_REPORT;
    if (!engine || !valid(injected) || !valid(nativeMoves)) return;
    engine.guard_native_report(injected, nativeMoves);
    keep([1, performance.now() * 1000, injected, nativeMoves]);
  }

  function pointerType(e) {
    return POINTER[e.pointerType] ?? POINTER.mouse;
  }

  const opts = { passive: true, capture: true };

  addEventListener("pointermove", (e) => {
    const samples = e.getCoalescedEvents ? e.getCoalescedEvents() : [];
    if (samples.length > 1) {
      for (const s of samples) record(KIND.move, s, s.clientX, s.clientY, pointerType(e), FLAG_COALESCED);
    } else {
      record(KIND.move, e, e.clientX, e.clientY, pointerType(e));
    }
  }, opts);
  addEventListener("pointerdown", (e) => record(KIND.down, e, e.clientX, e.clientY, e.button), opts);
  addEventListener("pointerup", (e) => record(KIND.up, e, e.clientX, e.clientY, e.button), opts);
  addEventListener("wheel", (e) => record(KIND.wheel, e, e.clientX, e.clientY, Math.sign(e.deltaY) + 1), opts);
  addEventListener("keydown", (e) => record(KIND.keydown, e, 0, 0, keyCategory(e)), opts);
  addEventListener("keyup", (e) => record(KIND.keyup, e, 0, 0, keyCategory(e)), opts);
  addEventListener("focus", (e) => record(KIND.focus, e, 0, 0, 0), opts);
  addEventListener("blur", (e) => record(KIND.blur, e, 0, 0, 0), opts);
  document.addEventListener("visibilitychange", (e) => record(KIND.visibility, e, 0, 0, document.hidden ? 1 : 0), opts);

  // 사이트 SDK(sdk/web)가 사용하는 인터페이스.
  const api = {
    version: 1,
    ready: () => engine !== null,
    reportNative,
    // TODO(Phase 3): WASM 엔진 점수 + 네이티브 서명으로 실제 토큰 발급
    getToken: async (_nonce) => {
      throw new Error("guard token issuance is not implemented yet");
    },
  };

  if (DEBUG_HOSTS.includes(location.hostname)) {
    api.debug = () => {
      if (!engine) return null;
      const tier = engine.guard_tier();
      return {
        score: engine.guard_score(),
        tier: TIER_NAMES[tier] ?? "unknown",
        rule: RULE_NAMES[engine.guard_rule()] ?? null,
        sufficientEvidence: engine.guard_sufficient_evidence() === 1,
        droppedEvents: engine.guard_dropped_events(),
        features: Object.fromEntries(FEATURE_NAMES.map((name, i) => [name, engine.guard_feature(i)])),
      };
    };
    // 지금까지의 세션 기록. 라벨 등 메타데이터는 수집 페이지가 붙인다.
    api.exportSession = () => ({
      version: SESSION_FORMAT_VERSION,
      truncated: recordingTruncated,
      records: recording.slice(),
    });
  }

  Object.defineProperty(window, "__GUARD__", {
    value: Object.freeze(api),
    configurable: false,
    writable: false,
  });

  loadEngine().catch((err) => console.error("[guard] engine load failed:", err));
})();
