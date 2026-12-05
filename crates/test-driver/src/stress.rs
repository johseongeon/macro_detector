//! 스트레스 테스트 (Stress Test): 정상 범위를 넘는 부하·입력에서 오류 없이 버티고
//! 판정이 틀어지지 않는지 확인한다.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use guard_collector::{flags, EventKind};
use guard_routing::{RouteTarget, RoutingConfig};
use guard_scorer::Tier;
use guard_verify_api::ServerOptions;
use guard_wasm::Engine;
use reqwest::StatusCode;
use serde_json::{json, Value};
use tokio::task::JoinSet;

use crate::support::{
    http_client, human_like_events, start_server, trust_token, CaseResult, Persona, Rng, Scale,
    TestServer,
};

/// 브라우저 엔진의 링버퍼 크기 (crates/wasm `RING_CAPACITY`).
const RING_CAPACITY: u64 = 8192;

pub async fn run(scale: Scale) -> Vec<CaseResult> {
    vec![
        concurrent_booking_rush(scale).await,
        grant_redeem_race(scale).await,
        pending_capacity_limit(scale).await,
        event_flood(),
        malformed_input_fuzz(scale),
    ]
}

/// 가상 사용자 한 명의 전체 흐름 결과.
#[derive(Debug, PartialEq, Eq)]
enum FlowEnd {
    Entered(RouteTarget),
    Blocked,
}

async fn post(client: &reqwest::Client, url: String, body: Value) -> (StatusCode, Value) {
    let res = client.post(url).json(&body).send().await.expect("request");
    let status = res.status();
    (status, res.json().await.unwrap_or(Value::Null))
}

/// 사이트 전환 → (추가 인증) → 입장까지. 사용자가 보는 응답만으로 진행한다.
async fn user_flow(client: &reqwest::Client, server: &TestServer, i: usize) -> FlowEnd {
    let persona = Persona::for_index(i);
    let (score, tier) = persona.assessment();
    let session_id = format!("rush-{i}");
    let base = &server.base_url;

    let (status, mut res) = post(
        client,
        format!("{base}/v1/transition"),
        json!({ "token": trust_token(&session_id, score, tier) }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "transition {i}");

    if let Some(challenge_id) = res["challenge_id"].as_str().map(str::to_owned) {
        let prompt: Value = client
            .get(format!("{base}/v1/challenges/{challenge_id}"))
            .send()
            .await
            .expect("prompt")
            .json()
            .await
            .expect("prompt json");
        let solves = match persona {
            Persona::Suspicious { solves_captcha } => solves_captcha,
            _ => true,
        };
        let answer = if solves {
            prompt["code"].as_str().unwrap_or_default().to_owned()
        } else {
            "000000x".into()
        };
        let (status, next) = post(
            client,
            format!("{base}/v1/challenges/{challenge_id}"),
            json!({ "answer": answer }),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "challenge {i}");
        res = next;
    }

    let Some(grant_id) = res["grant_id"].as_str() else {
        return FlowEnd::Blocked;
    };
    // 판정은 응답에 없으므로 서버 내부 상태로 실제 대상을 확인한다 (화이트박스 관찰).
    let target = server
        .state
        .routing()
        .grant_target(grant_id)
        .expect("grant exists");
    let (status, receipt) = post(
        client,
        format!("{base}/v1/entries"),
        json!({ "grant_id": grant_id, "session_id": session_id }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "entry {i}");
    assert!(receipt["reservation_no"].is_string());
    FlowEnd::Entered(target)
}

fn expected_end(i: usize) -> FlowEnd {
    match Persona::for_index(i) {
        Persona::Human
        | Persona::Borderline
        | Persona::Suspicious {
            solves_captcha: true,
        } => FlowEnd::Entered(RouteTarget::RealBooking),
        Persona::Macro
        | Persona::Suspicious {
            solves_captcha: false,
        } => FlowEnd::Entered(RouteTarget::Honeypot),
    }
}

/// STRESS-01: 예매 오픈 순간의 동시 접속 폭주. 동시에 관리자가 정책을 바꾼다(Observer 반영).
async fn concurrent_booking_rush(scale: Scale) -> CaseResult {
    let server = Arc::new(start_server(ServerOptions::default()).await);
    let client = http_client();
    let users = scale.pick(2_000, 200);
    let concurrency = scale.pick(500, 100);
    let wrong = Arc::new(AtomicUsize::new(0));
    let failed = Arc::new(AtomicUsize::new(0));
    let stop = Arc::new(AtomicBool::new(false));

    // 부하 중 정책 변경: 같은 구간 경계를 유지하는 버전 갱신이므로 판정 결과는 바뀌지 않아야 한다.
    let policy_task = {
        let (server, stop) = (server.clone(), stop.clone());
        tokio::spawn(async move {
            let mut updates = 0u64;
            while !stop.load(Ordering::Relaxed) {
                server
                    .state
                    .routing()
                    .update_policy(20, 50)
                    .expect("valid policy");
                updates += 1;
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            updates
        })
    };

    let start = Instant::now();
    let next = Arc::new(AtomicUsize::new(0));
    let mut set = JoinSet::new();
    for _ in 0..concurrency {
        let (server, client, next) = (server.clone(), client.clone(), next.clone());
        let (wrong, failed) = (wrong.clone(), failed.clone());
        set.spawn(async move {
            loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                if i >= users {
                    break;
                }
                let flow = tokio::spawn({
                    let (server, client) = (server.clone(), client.clone());
                    async move { user_flow(&client, &server, i).await }
                });
                match flow.await {
                    Ok(end) if end == expected_end(i) => {}
                    Ok(_) => {
                        wrong.fetch_add(1, Ordering::Relaxed);
                    }
                    Err(_) => {
                        failed.fetch_add(1, Ordering::Relaxed);
                    }
                }
            }
        });
    }
    while set.join_next().await.is_some() {}
    let elapsed = start.elapsed();
    stop.store(true, Ordering::Relaxed);
    let policy_updates = policy_task.await.unwrap_or(0);

    let expected_isolated = (0..users)
        .filter(|&i| expected_end(i) == FlowEnd::Entered(RouteTarget::Honeypot))
        .count() as u64;
    let isolated = server.state.routing().stats().isolated_entries;
    let (wrong, failed) = (
        wrong.load(Ordering::Relaxed),
        failed.load(Ordering::Relaxed),
    );
    CaseResult {
        id: "STRESS-01",
        name: "동시 접속 폭주 + 부하 중 정책 변경",
        criterion: "오류 0건, 잘못된 전환 0건, 허니팟 입장 수 = 매크로·캡차 실패 수".into(),
        measured: format!(
            "사용자 {users}명(동시 {concurrency}), {:.2}s, 오류 {failed}, 오판 {wrong}, \
             허니팟 {isolated}/{expected_isolated}, 정책 변경 {policy_updates}회",
            elapsed.as_secs_f64()
        ),
        passed: failed == 0 && wrong == 0 && isolated == expected_isolated,
    }
}

/// STRESS-02: 같은 입장 권한을 동시에 여러 번 사용 → 정확히 한 번만 성공해야 한다.
async fn grant_redeem_race(scale: Scale) -> CaseResult {
    let server = start_server(ServerOptions::default()).await;
    let client = http_client();
    let attempts = scale.pick(500, 100);
    let (_, res) = post(
        &client,
        format!("{}/v1/transition", server.base_url),
        json!({ "token": trust_token("race", 95, Tier::Trusted) }),
    )
    .await;
    let grant_id = res["grant_id"].as_str().expect("grant").to_owned();

    let mut set = JoinSet::new();
    for _ in 0..attempts {
        let (client, url, grant_id) = (
            client.clone(),
            format!("{}/v1/entries", server.base_url),
            grant_id.clone(),
        );
        set.spawn(async move {
            post(
                &client,
                url,
                json!({ "grant_id": grant_id, "session_id": "race" }),
            )
            .await
            .0
        });
    }
    let (mut ok, mut conflict, mut other) = (0, 0, 0);
    while let Some(status) = set.join_next().await {
        match status.expect("task") {
            StatusCode::OK => ok += 1,
            StatusCode::CONFLICT => conflict += 1,
            _ => other += 1,
        }
    }
    CaseResult {
        id: "STRESS-02",
        name: "입장 권한 동시 사용 경합",
        criterion: "성공 정확히 1건, 나머지는 409".into(),
        measured: format!("시도 {attempts}: 성공 {ok}, 409 {conflict}, 기타 {other}"),
        passed: ok == 1 && conflict == attempts - 1 && other == 0,
    }
}

/// STRESS-03: 대기 권한 상한을 넘는 요청 → 503으로 거절하고 메모리는 상한 안에 머문다.
async fn pending_capacity_limit(scale: Scale) -> CaseResult {
    let limit = scale.pick(5_000, 500);
    let server = start_server(ServerOptions {
        routing: RoutingConfig {
            max_pending: limit,
            ..RoutingConfig::default()
        },
        ..ServerOptions::default()
    })
    .await;
    let client = http_client();
    let requests = limit + limit / 2;
    let (mut ok, mut unavailable, mut other) = (0, 0, 0);
    let mut set = JoinSet::new();
    for i in 0..requests {
        let (client, url) = (client.clone(), format!("{}/v1/transition", server.base_url));
        set.spawn(async move {
            let token = trust_token(&format!("cap-{i}"), 90, Tier::Trusted);
            post(&client, url, json!({ "token": token })).await.0
        });
    }
    while let Some(status) = set.join_next().await {
        match status.expect("task") {
            StatusCode::OK => ok += 1,
            StatusCode::SERVICE_UNAVAILABLE => unavailable += 1,
            _ => other += 1,
        }
    }
    let health = client
        .get(format!("{}/healthz", server.base_url))
        .send()
        .await
        .map(|r| r.status() == StatusCode::OK)
        .unwrap_or(false);
    let pending = server.state.routing().stats().pending_grants;
    CaseResult {
        id: "STRESS-03",
        name: "대기 권한 상한 초과 (메모리 상한 보장)",
        criterion: format!("성공 {limit}건, 초과분 503, 대기 ≤ {limit}, 이후 서버 정상"),
        measured: format!(
            "요청 {requests}: 성공 {ok}, 503 {unavailable}, 기타 {other}, 대기 {pending}, healthz {}",
            if health { "OK" } else { "FAIL" }
        ),
        passed: ok == limit && unavailable == requests - limit && pending <= limit && health,
    }
}

/// STRESS-04: 점수 갱신 없이 링버퍼 용량의 10배 이벤트 폭주 → 오래된 이벤트만 버리고 계속 동작.
fn event_flood() -> CaseResult {
    let mut engine = Engine::new();
    let total = RING_CAPACITY * 10;
    let events = human_like_events(total as usize, 11);
    let start = Instant::now();
    for e in &events {
        engine.push(e.kind, e.flags, e.t_us, e.x, e.y, e.extra);
    }
    let verdict = engine.tick();
    let elapsed = start.elapsed();
    let dropped = engine.dropped_events();
    let expected_dropped = total - RING_CAPACITY;
    CaseResult {
        id: "STRESS-04",
        name: "입력 이벤트 폭주 (링버퍼 10배)",
        criterion: format!("패닉 없음, 버림 {expected_dropped}건, 점수 0~100"),
        measured: format!(
            "이벤트 {total}, 버림 {dropped}, 점수 {}, {:.1}ms",
            verdict.score,
            elapsed.as_secs_f64() * 1e3
        ),
        passed: dropped == expected_dropped && verdict.score <= 100,
    }
}

/// STRESS-05: 비정상 입력 퍼징 (NaN·무한대 좌표, 알 수 없는 종류, 역행 시각, 극단 보고값)
/// → 패닉 없이 점수가 0~100 범위를 유지한다.
fn malformed_input_fuzz(scale: Scale) -> CaseResult {
    let rounds = scale.pick(200_000, 20_000);
    let mut rng = Rng::new(99);
    let specials = [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, f32::MAX, -0.0];
    let mut engine = Engine::new();
    let mut out_of_range = 0;
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        for i in 0..rounds {
            let r = rng.next_f32();
            let kind = (r * 12.0) as u8; // 0, 10, 11은 알 수 없는 종류
            let coord = if i % 7 == 0 {
                specials[i % specials.len()]
            } else {
                r * 4000.0 - 1000.0
            };
            let t_us = if i % 13 == 0 { 0 } else { (i as u64) * 1000 };
            let extra = (rng.next_f32() * 70_000.0) as u16;
            let fl = (rng.next_f32() * 8.0) as u8 | flags::TRUSTED;
            engine.push(kind, fl, t_us, coord, coord, extra);
            if i % 500 == 0 {
                engine.record_native_report(u64::MAX, (r * 3.0) as u64);
                if engine.tick().score > 100 {
                    out_of_range += 1;
                }
            }
        }
        engine.push(EventKind::PointerMove as u8, 0, u64::MAX, 0.0, 0.0, 0);
        engine.tick().score
    }));
    let (passed, measured) = match result {
        Ok(score) => (
            out_of_range == 0 && score <= 100,
            format!("입력 {rounds}건, 패닉 없음, 범위 밖 점수 {out_of_range}, 최종 점수 {score}"),
        ),
        Err(_) => (false, format!("입력 {rounds}건 처리 중 패닉")),
    };
    CaseResult {
        id: "STRESS-05",
        name: "비정상 입력 퍼징",
        criterion: "패닉 없음, 점수 항상 0~100".into(),
        measured,
        passed,
    }
}
