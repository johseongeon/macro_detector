//! FDS API 서버 (Fast path).
//!
//! - `POST /v1/verify`: 토큰 서명·신선도만 확인해 허용/확인/차단을 돌려준다 (목표 p99 < 5ms).
//! - `POST /v1/transition`: 사이트 전환 요청. 신뢰 점수로 본예매·추가 인증·허니팟 중 하나로 보낸다
//!   (guard-routing). 응답에는 이동 주소만 있고 판정 결과는 없다.
//! - `GET|POST /v1/challenges/{id}`: 추가 인증(모의 CAPTCHA·OTP) 문제 조회·답변.
//! - `POST /v1/entries`: 입장 권한 사용(1회). 허니팟도 같은 형식으로 성공 응답한다.
//! - 개발 모드(`dev_mode`)에서만: `POST /v1/dev/transition`(토큰 없이 점수로 전환),
//!   `GET /v1/dev/grants/{id}`(권한의 실제 대상 조회). 토큰 발급(Phase 3) 전 테스트베드용이다.

use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use axum::extract::{Path, Request, State};
use axum::http::{header, HeaderValue, Method, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use ed25519_dalek::VerifyingKey;
use guard_routing::{
    ChallengePrompt, EntryReceipt, RouteTarget, RoutingConfig, RoutingError, RoutingService,
    ThresholdPolicy, TransitionResponse, TrustAssessment,
};
use guard_scorer::Tier;
use guard_token::{decode_and_verify, TokenClaims, TokenError};
use serde::{Deserialize, Serialize};

/// 토큰 유효 시간. 점수는 클라이언트에서 계속 갱신되므로 짧게 둔다.
const MAX_TOKEN_AGE_MS: u64 = 30_000;
/// 클라이언트·서버 시계 차이 허용치.
const MAX_CLOCK_SKEW_MS: u64 = 5_000;

#[derive(Clone, Debug, Default)]
pub struct ServerOptions {
    /// 개발용 엔드포인트(`/v1/dev/*`) 활성화. 운영에서는 끈다.
    pub dev_mode: bool,
    /// 지정하면 이 Origin에 CORS를 허용한다 (테스트베드가 다른 포트에서 호출할 때).
    pub allow_origin: Option<String>,
    pub routing: RoutingConfig,
    pub policy: ThresholdPolicy,
}

pub struct AppState {
    verifying_key: VerifyingKey,
    routing: RoutingService,
    options: ServerOptions,
}

impl AppState {
    pub fn new(verifying_key: VerifyingKey) -> Arc<Self> {
        Self::with_options(verifying_key, ServerOptions::default())
            .expect("default routing policy is valid")
    }

    pub fn with_options(
        verifying_key: VerifyingKey,
        options: ServerOptions,
    ) -> Result<Arc<Self>, RoutingError> {
        let routing = RoutingService::new(options.routing.clone(), options.policy)?;
        Ok(Arc::new(Self {
            verifying_key,
            routing,
            options,
        }))
    }

    pub fn routing(&self) -> &RoutingService {
        &self.routing
    }
}

pub fn router(state: Arc<AppState>) -> Router {
    let mut app = Router::new()
        .route("/healthz", get(|| async { "ok" }))
        .route("/v1/verify", post(verify))
        .route("/v1/transition", post(transition))
        .route(
            "/v1/challenges/{id}",
            get(challenge_prompt).post(challenge_answer),
        )
        .route("/v1/entries", post(redeem_entry));
    if state.options.dev_mode {
        app = app
            .route("/v1/dev/transition", post(dev_transition))
            .route("/v1/dev/grants/{id}", get(dev_grant));
    }
    if state.options.allow_origin.is_some() {
        app = app.layer(middleware::from_fn_with_state(state.clone(), cors));
    }
    app.with_state(state)
}

#[derive(Deserialize)]
pub struct VerifyRequest {
    pub token: String,
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Decision {
    Allow,
    Challenge,
    Block,
}

#[derive(Serialize, Deserialize)]
pub struct VerifyResponse {
    pub decision: Decision,
    pub score: u8,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ChallengeAnswer {
    pub answer: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct EntryRequest {
    pub grant_id: String,
    pub session_id: String,
}

/// 개발용 전환 요청. 운영 경로는 서명된 토큰으로 같은 값을 받는다.
#[derive(Debug, Serialize, Deserialize)]
pub struct DevTransitionRequest {
    pub session_id: String,
    pub score: u8,
    pub tier: Tier,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct DevGrantResponse {
    pub target: RouteTarget,
}

pub enum ApiError {
    InvalidToken(TokenError),
    Expired,
    Routing(RoutingError),
}

impl From<RoutingError> for ApiError {
    fn from(e: RoutingError) -> Self {
        ApiError::Routing(e)
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let (status, msg) = match self {
            ApiError::InvalidToken(e) => (StatusCode::UNAUTHORIZED, e.to_string()),
            ApiError::Expired => (StatusCode::UNAUTHORIZED, "token expired".to_string()),
            ApiError::Routing(e) => {
                let status = match e {
                    RoutingError::NotFound => StatusCode::NOT_FOUND,
                    RoutingError::AlreadyUsed => StatusCode::CONFLICT,
                    RoutingError::SessionMismatch => StatusCode::FORBIDDEN,
                    RoutingError::Overloaded => StatusCode::SERVICE_UNAVAILABLE,
                    RoutingError::InvalidPolicy(_) => StatusCode::INTERNAL_SERVER_ERROR,
                };
                (status, e.to_string())
            }
        };
        (status, Json(serde_json::json!({ "error": msg }))).into_response()
    }
}

fn verified_claims(state: &AppState, token: &str) -> Result<TokenClaims, ApiError> {
    let claims = decode_and_verify(token, &state.verifying_key).map_err(ApiError::InvalidToken)?;
    let now = now_ms();
    if claims.issued_at_ms > now + MAX_CLOCK_SKEW_MS
        || now.saturating_sub(claims.issued_at_ms) > MAX_TOKEN_AGE_MS
    {
        return Err(ApiError::Expired);
    }
    // TODO(Phase 3): nonce 일회성 검사(Redis), features 기반 점수 재계산 표본 검증,
    //                Observe 단계는 Deep Analyzer에 비동기 분석 요청.
    Ok(claims)
}

/// 알 수 없는 단계 값은 차단하지 않고 확인 단계로 본다(오판 최소화).
fn claimed_tier(claims: &TokenClaims) -> Tier {
    Tier::from_u8(claims.tier).unwrap_or(Tier::Challenge)
}

async fn verify(
    State(state): State<Arc<AppState>>,
    Json(req): Json<VerifyRequest>,
) -> Result<Json<VerifyResponse>, ApiError> {
    let claims = verified_claims(&state, &req.token)?;
    let decision = match claimed_tier(&claims) {
        Tier::Trusted | Tier::Observe => Decision::Allow,
        Tier::Block => Decision::Block,
        Tier::Challenge => Decision::Challenge,
    };
    Ok(Json(VerifyResponse {
        decision,
        score: claims.score,
    }))
}

async fn transition(
    State(state): State<Arc<AppState>>,
    Json(req): Json<VerifyRequest>,
) -> Result<Json<TransitionResponse>, ApiError> {
    let claims = verified_claims(&state, &req.token)?;
    let assessment = TrustAssessment {
        tier: claimed_tier(&claims),
        session_id: claims.session_id,
        score: claims.score.min(100),
    };
    let decision = state.routing.decide(&assessment, now_ms())?;
    Ok(Json(decision.to_client_response()))
}

async fn challenge_prompt(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Result<Json<ChallengePrompt>, ApiError> {
    Ok(Json(state.routing.challenge_prompt(&id, now_ms())?))
}

async fn challenge_answer(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Json(req): Json<ChallengeAnswer>,
) -> Result<Json<TransitionResponse>, ApiError> {
    let decision = state
        .routing
        .on_challenge_result(&id, &req.answer, now_ms())?;
    Ok(Json(decision.to_client_response()))
}

async fn redeem_entry(
    State(state): State<Arc<AppState>>,
    Json(req): Json<EntryRequest>,
) -> Result<Json<EntryReceipt>, ApiError> {
    let outcome = state
        .routing
        .redeem_grant(&req.grant_id, &req.session_id, now_ms())?;
    if outcome.isolated {
        tracing::info!(session_id = %req.session_id, "honeypot entry recorded");
    }
    Ok(Json(outcome.receipt))
}

async fn dev_transition(
    State(state): State<Arc<AppState>>,
    Json(req): Json<DevTransitionRequest>,
) -> Result<Json<TransitionResponse>, ApiError> {
    let assessment = TrustAssessment {
        session_id: req.session_id,
        score: req.score.min(100),
        tier: req.tier,
    };
    let decision = state.routing.decide(&assessment, now_ms())?;
    Ok(Json(decision.to_client_response()))
}

async fn dev_grant(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Result<Json<DevGrantResponse>, ApiError> {
    let target = state
        .routing
        .grant_target(&id)
        .ok_or(RoutingError::NotFound)?;
    Ok(Json(DevGrantResponse { target }))
}

async fn cors(State(state): State<Arc<AppState>>, req: Request, next: Next) -> Response {
    let mut res = if req.method() == Method::OPTIONS {
        StatusCode::NO_CONTENT.into_response()
    } else {
        next.run(req).await
    };
    if let Some(origin) = state
        .options
        .allow_origin
        .as_deref()
        .and_then(|o| HeaderValue::from_str(o).ok())
    {
        let headers = res.headers_mut();
        headers.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, origin);
        headers.insert(
            header::ACCESS_CONTROL_ALLOW_METHODS,
            HeaderValue::from_static("GET, POST, OPTIONS"),
        );
        headers.insert(
            header::ACCESS_CONTROL_ALLOW_HEADERS,
            HeaderValue::from_static("content-type"),
        );
    }
    res
}

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::Request;
    use ed25519_dalek::SigningKey;
    use guard_token::{encode, TokenClaims, TOKEN_VERSION};
    use http_body_util::BodyExt;
    use tower::ServiceExt;

    fn signing_key() -> SigningKey {
        SigningKey::from_bytes(&[1u8; 32])
    }

    fn token(tier: Tier, issued_at_ms: u64) -> String {
        let claims = TokenClaims {
            version: TOKEN_VERSION,
            session_id: "s".into(),
            nonce: "n".into(),
            issued_at_ms,
            score: 90,
            tier: tier as u8,
            features: vec![],
            binary_hash: "h".into(),
        };
        encode(&claims, &signing_key())
    }

    async fn call(token: String) -> (StatusCode, serde_json::Value) {
        let app = router(AppState::new(signing_key().verifying_key()));
        let req = Request::post("/v1/verify")
            .header("content-type", "application/json")
            .body(Body::from(
                serde_json::json!({ "token": token }).to_string(),
            ))
            .unwrap();
        let res = app.oneshot(req).await.unwrap();
        let status = res.status();
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        (status, serde_json::from_slice(&bytes).unwrap())
    }

    #[tokio::test]
    async fn allows_trusted() {
        let (status, body) = call(token(Tier::Trusted, now_ms())).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["decision"], "allow");
    }

    #[tokio::test]
    async fn blocks_block_tier() {
        let (_, body) = call(token(Tier::Block, now_ms())).await;
        assert_eq!(body["decision"], "block");
    }

    #[tokio::test]
    async fn rejects_expired() {
        let (status, _) = call(token(Tier::Trusted, now_ms() - MAX_TOKEN_AGE_MS - 1)).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
    }

    async fn send(
        app: &Router,
        method: &str,
        uri: &str,
        body: Option<serde_json::Value>,
    ) -> (StatusCode, serde_json::Value) {
        let req = Request::builder()
            .method(method)
            .uri(uri)
            .header("content-type", "application/json")
            .body(body.map_or(Body::empty(), |b| Body::from(b.to_string())))
            .unwrap();
        let res = app.clone().oneshot(req).await.unwrap();
        let status = res.status();
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null),
        )
    }

    fn token_with(score: u8, tier: Tier) -> String {
        let mut claims =
            guard_token::decode_and_verify(&token(tier, now_ms()), &signing_key().verifying_key())
                .unwrap();
        claims.score = score;
        encode(&claims, &signing_key())
    }

    fn app(options: ServerOptions) -> (Arc<AppState>, Router) {
        let state = AppState::with_options(signing_key().verifying_key(), options).unwrap();
        (state.clone(), router(state))
    }

    #[tokio::test]
    async fn transition_routes_by_score_without_exposing_target() {
        let (state, app) = app(ServerOptions::default());
        let (status, human) = send(
            &app,
            "POST",
            "/v1/transition",
            Some(serde_json::json!({ "token": token_with(90, Tier::Trusted) })),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let (_, bot) = send(
            &app,
            "POST",
            "/v1/transition",
            Some(serde_json::json!({ "token": token_with(0, Tier::Block) })),
        )
        .await;
        // 응답 키 구성은 같고 판정 결과는 없다 (D6)
        let keys = |v: &serde_json::Value| {
            let mut k: Vec<_> = v.as_object().unwrap().keys().cloned().collect();
            k.sort();
            k
        };
        assert_eq!(keys(&human), keys(&bot));
        assert!(bot.get("target").is_none());
        let grant = |v: &serde_json::Value| v["grant_id"].as_str().unwrap().to_owned();
        assert_eq!(
            state.routing().grant_target(&grant(&human)),
            Some(RouteTarget::RealBooking)
        );
        assert_eq!(
            state.routing().grant_target(&grant(&bot)),
            Some(RouteTarget::Honeypot)
        );
    }

    #[tokio::test]
    async fn transition_rejects_invalid_token() {
        let (_, app) = app(ServerOptions::default());
        let (status, _) = send(
            &app,
            "POST",
            "/v1/transition",
            Some(serde_json::json!({ "token": "x.y" })),
        )
        .await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn captcha_failure_then_entry_is_single_use() {
        let (_, app) = app(ServerOptions::default());
        let (_, res) = send(
            &app,
            "POST",
            "/v1/transition",
            Some(serde_json::json!({ "token": token_with(5, Tier::Challenge) })),
        )
        .await;
        let id = res["challenge_id"].as_str().unwrap();
        let (status, prompt) = send(&app, "GET", &format!("/v1/challenges/{id}"), None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(prompt["kind"], "captcha");

        let (_, res) = send(
            &app,
            "POST",
            &format!("/v1/challenges/{id}"),
            Some(serde_json::json!({ "answer": "nope" })),
        )
        .await;
        let entry = serde_json::json!({ "grant_id": res["grant_id"], "session_id": "s" });
        let (status, receipt) = send(&app, "POST", "/v1/entries", Some(entry.clone())).await;
        assert_eq!(status, StatusCode::OK);
        assert!(receipt["reservation_no"].is_string());
        let (status, _) = send(&app, "POST", "/v1/entries", Some(entry)).await;
        assert_eq!(status, StatusCode::CONFLICT);
    }

    #[tokio::test]
    async fn dev_endpoints_only_in_dev_mode() {
        let body = serde_json::json!({ "session_id": "s", "score": 90, "tier": "trusted" });
        let (_, prod) = app(ServerOptions::default());
        let (status, _) = send(&prod, "POST", "/v1/dev/transition", Some(body.clone())).await;
        assert_eq!(status, StatusCode::NOT_FOUND);

        let (_, dev) = app(ServerOptions {
            dev_mode: true,
            ..ServerOptions::default()
        });
        let (status, res) = send(&dev, "POST", "/v1/dev/transition", Some(body)).await;
        assert_eq!(status, StatusCode::OK);
        let grant = res["grant_id"].as_str().unwrap();
        let (_, target) = send(&dev, "GET", &format!("/v1/dev/grants/{grant}"), None).await;
        assert_eq!(target["target"], "real_booking");
    }

    #[tokio::test]
    async fn cors_preflight_when_origin_configured() {
        let (_, app) = app(ServerOptions {
            allow_origin: Some("http://localhost:5173".into()),
            ..ServerOptions::default()
        });
        let req = Request::builder()
            .method("OPTIONS")
            .uri("/v1/transition")
            .body(Body::empty())
            .unwrap();
        let res = app.oneshot(req).await.unwrap();
        assert_eq!(res.status(), StatusCode::NO_CONTENT);
        assert_eq!(
            res.headers()["access-control-allow-origin"],
            "http://localhost:5173"
        );
    }

    #[tokio::test]
    async fn rejects_bad_signature() {
        let other = SigningKey::from_bytes(&[2u8; 32]);
        let claims = guard_token::decode_and_verify(
            &token(Tier::Trusted, now_ms()),
            &signing_key().verifying_key(),
        )
        .unwrap();
        let (status, _) = call(encode(&claims, &other)).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
    }
}
