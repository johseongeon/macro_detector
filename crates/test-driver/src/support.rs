//! 테스트 드라이버 공통 도구: 서버 기동, 토큰 생성, 합성 입력, 지연 통계, 결과 기록.

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use ed25519_dalek::SigningKey;
use guard_collector::{flags, EventKind, EventRecord};
use guard_scorer::Tier;
use guard_token::{encode, TokenClaims, TOKEN_VERSION};
use guard_verify_api::{now_ms, router, AppState, ServerOptions};

/// 테스트 전용 서명 키. 서버는 이 키의 공개키로 토큰을 검증한다.
const DRIVER_SIGNING_KEY: [u8; 32] = [42u8; 32];

pub fn signing_key() -> SigningKey {
    SigningKey::from_bytes(&DRIVER_SIGNING_KEY)
}

/// 실제 TCP 포트에 FDS API 서버(guard-verify-api)를 띄운다.
pub struct TestServer {
    pub base_url: String,
    pub state: Arc<AppState>,
}

pub async fn start_server(options: ServerOptions) -> TestServer {
    let state = AppState::with_options(signing_key().verifying_key(), options)
        .expect("valid server options");
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind ephemeral port");
    let addr: SocketAddr = listener.local_addr().expect("local addr");
    let app = router(state.clone());
    tokio::spawn(async move {
        axum::serve(listener, app).await.expect("server stopped");
    });
    TestServer {
        base_url: format!("http://{addr}"),
        state,
    }
}

pub fn http_client() -> reqwest::Client {
    reqwest::Client::builder()
        .pool_max_idle_per_host(1024)
        .timeout(Duration::from_secs(10))
        .build()
        .expect("http client")
}

/// 보안 브라우저가 발급하는 것과 같은 형식의 서명된 신뢰도 토큰.
pub fn trust_token(session_id: &str, score: u8, tier: Tier) -> String {
    let claims = TokenClaims {
        version: TOKEN_VERSION,
        session_id: session_id.to_owned(),
        nonce: format!("n-{session_id}"),
        issued_at_ms: now_ms(),
        score,
        tier: tier as u8,
        features: vec![],
        binary_hash: "test-driver".into(),
    };
    encode(&claims, &signing_key())
}

/// 가상 사용자 유형과 그 신뢰 평가.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Persona {
    /// 정상 사용자 (점수 높음).
    Human,
    /// 모델 점수가 낮은 의심 사용자 → 캡차. 답을 틀리면 허니팟.
    Suspicious { solves_captcha: bool },
    /// 중간 점수 → MFA.
    Borderline,
    /// Stage 1 차단 규칙에 걸린 매크로 → 허니팟.
    Macro,
}

impl Persona {
    pub fn assessment(self) -> (u8, Tier) {
        match self {
            Persona::Human => (90, Tier::Trusted),
            Persona::Suspicious { .. } => (10, Tier::Challenge),
            Persona::Borderline => (35, Tier::Challenge),
            Persona::Macro => (0, Tier::Block),
        }
    }

    /// 사용자 i의 유형. 70% 정상, 10% 경계, 10% 의심(절반은 캡차 실패), 10% 매크로.
    pub fn for_index(i: usize) -> Self {
        match i % 20 {
            0 | 1 => Persona::Macro,
            2 => Persona::Suspicious {
                solves_captcha: true,
            },
            3 => Persona::Suspicious {
                solves_captcha: false,
            },
            4 | 5 => Persona::Borderline,
            _ => Persona::Human,
        }
    }
}

/// 결정적 의사 난수 (xorshift). 테스트 재현성을 위해 시드를 고정한다.
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Self(seed.max(1))
    }

    pub fn next_f32(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 40) as f32 / (1u64 << 24) as f32
    }
}

/// 사람과 비슷한 입력 스트림: 125Hz 곡선 이동 + 흔들림, 주기적 클릭과 키 입력.
pub fn human_like_events(n: usize, seed: u64) -> Vec<EventRecord> {
    let mut rng = Rng::new(seed);
    let (mut x, mut y) = (400.0f32, 300.0f32);
    (0..n)
        .map(|i| {
            let t_us = i as u64 * 8_000 + (rng.next_f32() * 2_000.0) as u64;
            let (kind, extra) = match i % 60 {
                59 => (EventKind::PointerDown, 0),
                29 => (EventKind::KeyDown, 1),
                31 => (EventKind::KeyUp, 1),
                _ => (EventKind::PointerMove, 0),
            };
            x += (i as f32 * 0.03).cos() * 4.0 + rng.next_f32() - 0.5;
            y += (i as f32 * 0.02).sin() * 3.0 + rng.next_f32() - 0.5;
            EventRecord::new(kind, t_us, x, y, flags::TRUSTED, extra)
        })
        .collect()
}

/// 지연 시간 표본의 요약.
#[derive(Clone, Copy, Debug)]
pub struct LatencySummary {
    pub count: usize,
    pub p50: Duration,
    pub p95: Duration,
    pub p99: Duration,
    pub max: Duration,
}

pub fn summarize(samples: &mut [Duration]) -> LatencySummary {
    assert!(!samples.is_empty(), "no samples");
    samples.sort_unstable();
    let at = |q: f64| samples[((samples.len() - 1) as f64 * q).round() as usize];
    LatencySummary {
        count: samples.len(),
        p50: at(0.50),
        p95: at(0.95),
        p99: at(0.99),
        max: samples[samples.len() - 1],
    }
}

pub fn fmt_duration(d: Duration) -> String {
    let us = d.as_secs_f64() * 1e6;
    if us < 1.0 {
        format!("{}ns", d.as_nanos())
    } else if us < 1000.0 {
        format!("{us:.1}µs")
    } else {
        format!("{:.2}ms", us / 1000.0)
    }
}

impl LatencySummary {
    pub fn describe(&self) -> String {
        format!(
            "n={} p50={} p95={} p99={} max={}",
            self.count,
            fmt_duration(self.p50),
            fmt_duration(self.p95),
            fmt_duration(self.p99),
            fmt_duration(self.max)
        )
    }
}

/// 테스트 케이스 하나의 결과.
#[derive(Clone, Debug)]
pub struct CaseResult {
    pub id: &'static str,
    pub name: &'static str,
    pub criterion: String,
    pub measured: String,
    pub passed: bool,
}

/// 테스트 규모. `--quick`은 CI·시연용 축소 규모.
#[derive(Clone, Copy, Debug)]
pub struct Scale {
    pub quick: bool,
}

impl Scale {
    pub fn pick(self, full: usize, quick: usize) -> usize {
        if self.quick {
            quick
        } else {
            full
        }
    }
}
