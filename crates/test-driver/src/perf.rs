//! 성능 테스트 (Performance Test): 지연 예산과 처리량을 측정한다.
//!
//! 기준은 계획서 8장의 지연 예산과 검증 API 목표에서 가져왔다.
//! - 특징 갱신: 이벤트당 < 50µs
//! - 점수 산출(tick): < 1ms
//! - 검증·전환 API: p99 < 5ms (로컬 루프백 기준)

use std::time::{Duration, Instant};

use guard_verify_api::ServerOptions;
use guard_wasm::Engine;
use tokio::task::JoinSet;

use crate::support::{
    fmt_duration, http_client, human_like_events, start_server, summarize, trust_token, CaseResult,
    Persona, Scale,
};

const EVENT_BUDGET: Duration = Duration::from_micros(50);
const TICK_BUDGET: Duration = Duration::from_millis(1);
const API_P99_BUDGET: Duration = Duration::from_millis(5);
const MIN_THROUGHPUT_RPS: f64 = 1_000.0;
/// 브라우저 수집기 기준: 200ms마다 tick, 그 사이 약 25~40건의 이벤트.
const EVENTS_PER_TICK: usize = 40;

pub async fn run(scale: Scale) -> Vec<CaseResult> {
    let mut results = engine_latency(scale);
    results.extend(api_latency(scale).await);
    results.push(api_throughput(scale).await);
    results
}

/// PERF-01, PERF-02: 탐지 엔진(기능 1)의 이벤트 처리·점수 산출 지연.
fn engine_latency(scale: Scale) -> Vec<CaseResult> {
    let ticks = scale.pick(5_000, 500);
    let events = human_like_events(ticks * EVENTS_PER_TICK, 7);
    let mut engine = Engine::new();
    let mut push_per_event = Vec::with_capacity(ticks);
    let mut tick_times = Vec::with_capacity(ticks);

    for chunk in events.chunks(EVENTS_PER_TICK) {
        let start = Instant::now();
        for e in chunk {
            engine.push(e.kind, e.flags, e.t_us, e.x, e.y, e.extra);
        }
        let pushed = start.elapsed();
        let start = Instant::now();
        let verdict = engine.tick();
        let ticked = start.elapsed();
        assert!(verdict.score <= 100);
        // 이벤트 처리 비용 = 기록(push) + 특징 갱신(tick 안의 drain)
        push_per_event.push((pushed + ticked) / chunk.len() as u32);
        tick_times.push(ticked);
    }

    let per_event = summarize(&mut push_per_event);
    let tick = summarize(&mut tick_times);
    vec![
        CaseResult {
            id: "PERF-01",
            name: "이벤트당 처리 지연 (기록 + 특징 갱신)",
            criterion: format!("p99 < {}", fmt_duration(EVENT_BUDGET)),
            measured: per_event.describe(),
            passed: per_event.p99 < EVENT_BUDGET,
        },
        CaseResult {
            id: "PERF-02",
            name: "점수 산출(tick) 지연 — 이벤트 40건 묶음",
            criterion: format!("p99 < {}", fmt_duration(TICK_BUDGET)),
            measured: tick.describe(),
            passed: tick.p99 < TICK_BUDGET,
        },
    ]
}

/// PERF-03, PERF-04: FDS API 서버 응답 지연 (순차 요청, HTTP 왕복 포함).
async fn api_latency(scale: Scale) -> Vec<CaseResult> {
    let server = start_server(ServerOptions::default()).await;
    let client = http_client();
    let n = scale.pick(3_000, 300);
    let mut results = Vec::new();

    for (id, name, path) in [
        ("PERF-03", "토큰 검증 API 응답 지연", "/v1/verify"),
        (
            "PERF-04",
            "사이트 전환(redirect 결정) API 응답 지연",
            "/v1/transition",
        ),
    ] {
        let url = format!("{}{path}", server.base_url);
        // 연결 수립 비용을 빼기 위한 예열
        for i in 0..20 {
            send_transition(&client, &url, i).await;
        }
        let mut samples = Vec::with_capacity(n);
        for i in 0..n {
            let start = Instant::now();
            send_transition(&client, &url, i).await;
            samples.push(start.elapsed());
        }
        let s = summarize(&mut samples);
        results.push(CaseResult {
            id,
            name,
            criterion: format!("p99 < {}", fmt_duration(API_P99_BUDGET)),
            measured: s.describe(),
            passed: s.p99 < API_P99_BUDGET,
        });
    }
    results
}

async fn send_transition(client: &reqwest::Client, url: &str, i: usize) {
    let (score, tier) = Persona::for_index(i).assessment();
    let token = trust_token(&format!("perf-{i}"), score, tier);
    let res = client
        .post(url)
        .json(&serde_json::json!({ "token": token }))
        .send()
        .await
        .expect("request");
    assert!(res.status().is_success(), "{url}: {}", res.status());
}

/// PERF-05: 동시 64 연결에서의 전환 API 처리량.
async fn api_throughput(scale: Scale) -> CaseResult {
    let server = start_server(ServerOptions::default()).await;
    let client = http_client();
    let total = scale.pick(40_000, 4_000);
    let workers = 64;
    let url = format!("{}/v1/transition", server.base_url);

    let start = Instant::now();
    let mut set = JoinSet::new();
    for w in 0..workers {
        let (client, url) = (client.clone(), url.clone());
        set.spawn(async move {
            for i in (w..total).step_by(workers) {
                send_transition(&client, &url, i).await;
            }
        });
    }
    while let Some(r) = set.join_next().await {
        r.expect("worker panicked");
    }
    let rps = total as f64 / start.elapsed().as_secs_f64();
    CaseResult {
        id: "PERF-05",
        name: "전환 API 처리량 (동시 연결 64)",
        criterion: format!(">= {MIN_THROUGHPUT_RPS:.0} req/s"),
        measured: format!("{total}건, {rps:.0} req/s"),
        passed: rps >= MIN_THROUGHPUT_RPS,
    }
}
