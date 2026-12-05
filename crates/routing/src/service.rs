//! 사이트 전환 결정 (클래스 다이어그램 v2 `RoutingService`, `BookingEntryService`, `HoneypotService`).
//!
//! 흐름: 신뢰 평가 → [`ThresholdPolicy::classify`] → [`select_strategy`] → 조치별 이동 주소.
//! 클라이언트에는 [`TransitionResponse`]만 주며 판정 결과(`RouteTarget`)는 보내지 않는다.
//! 허니팟도 본예매와 같은 형식의 주소와 입장 권한을 받으므로 응답으로 구별할 수 없다 (D6).
//!
//! 추가 인증은 모의 인증 제공자로 처리한다. 실제 서비스에서는 외부 CAPTCHA/OTP 제공자
//! (Adapter)로 바꾸며, 이때 [`ChallengePrompt::code`]는 클라이언트에 주지 않는다.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard, RwLock};

use guard_scorer::Tier;
use serde::{Deserialize, Serialize};
use thiserror::Error;
use uuid::Uuid;

use crate::policy::{PolicyError, ThresholdPolicy};
use crate::strategy::{select_strategy, ChallengeKind, RouteAction};

/// 서버가 결정한 전환 대상. 클라이언트에 노출하지 않는다.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RouteTarget {
    RealBooking,
    Challenge,
    Honeypot,
    Blocked,
}

/// 라우팅 입력. 검증된 신뢰도 토큰(또는 개발용 입력)에서 만든다.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrustAssessment {
    pub session_id: String,
    /// 0~100, 높을수록 사람.
    pub score: u8,
    pub tier: Tier,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RoutingDecision {
    pub decision_id: String,
    pub session_id: String,
    pub target: RouteTarget,
    pub redirect_url: String,
    pub grant_id: Option<String>,
    pub challenge_id: Option<String>,
    pub expires_at_ms: u64,
    pub policy_version: u64,
}

/// 클라이언트 전환 응답. 판정 결과는 포함하지 않는다.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TransitionResponse {
    pub redirect_url: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub grant_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub challenge_id: Option<String>,
}

impl RoutingDecision {
    pub fn to_client_response(&self) -> TransitionResponse {
        TransitionResponse {
            redirect_url: self.redirect_url.clone(),
            grant_id: self.grant_id.clone(),
            challenge_id: self.challenge_id.clone(),
        }
    }
}

/// 모의 인증 제공자가 보여 주는 문제.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChallengePrompt {
    pub kind: ChallengeKind,
    /// 사용자가 다시 입력해야 하는 6자리 코드.
    pub code: String,
}

/// 입장 결과. 본예매와 허니팟 모두 같은 형식이다.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EntryReceipt {
    pub reservation_no: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EntryOutcome {
    pub receipt: EntryReceipt,
    /// 허니팟 격리 세션이면 true. 관리자 기록용이며 클라이언트에 보내지 않는다.
    pub isolated: bool,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum RoutingError {
    #[error("unknown or expired id")]
    NotFound,
    #[error("entry grant already used")]
    AlreadyUsed,
    #[error("session does not own this grant")]
    SessionMismatch,
    #[error("too many pending grants or challenges")]
    Overloaded,
    #[error(transparent)]
    InvalidPolicy(#[from] PolicyError),
}

#[derive(Clone, Debug)]
pub struct RoutingConfig {
    /// 본예매 페이지. 허니팟도 같은 주소를 쓴다(`?grant=<id>`만 다르다).
    pub booking_url: String,
    pub challenge_url: String,
    pub blocked_url: String,
    pub grant_ttl_ms: u64,
    pub challenge_ttl_ms: u64,
    /// 대기 중인 입장 권한·추가 인증 각각의 상한. 넘으면 만료된 항목을 정리하고,
    /// 그래도 넘으면 [`RoutingError::Overloaded`]를 돌려준다 (메모리 상한 보장).
    pub max_pending: usize,
}

impl Default for RoutingConfig {
    fn default() -> Self {
        Self {
            booking_url: "/booking.html".into(),
            challenge_url: "/challenge.html".into(),
            blocked_url: "/blocked.html".into(),
            grant_ttl_ms: 120_000,
            challenge_ttl_ms: 120_000,
            max_pending: 100_000,
        }
    }
}

#[derive(Debug)]
struct EntryGrant {
    session_id: String,
    isolated: bool,
    expires_at_ms: u64,
    consumed: bool,
}

#[derive(Debug)]
struct PendingChallenge {
    session_id: String,
    kind: ChallengeKind,
    code: String,
    on_failure: RouteAction,
    expires_at_ms: u64,
}

#[derive(Debug, Default)]
struct RoutingState {
    grants: HashMap<String, EntryGrant>,
    challenges: HashMap<String, PendingChallenge>,
    isolated_entries: u64,
}

/// 운영 통계 (테스트 드라이버·관리자 화면용).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RoutingStats {
    pub pending_grants: usize,
    pub pending_challenges: usize,
    pub isolated_entries: u64,
}

pub struct RoutingService {
    config: RoutingConfig,
    policy: RwLock<ThresholdPolicy>,
    state: Mutex<RoutingState>,
}

impl RoutingService {
    pub fn new(config: RoutingConfig, policy: ThresholdPolicy) -> Result<Self, RoutingError> {
        policy.validate()?;
        Ok(Self {
            config,
            policy: RwLock::new(policy),
            state: Mutex::new(RoutingState::default()),
        })
    }

    pub fn policy(&self) -> ThresholdPolicy {
        *self.policy.read().unwrap_or_else(|e| e.into_inner())
    }

    /// 관리자 정책 변경 (Observer). 다음 판정부터 즉시 반영되며 버전이 1 올라간다.
    pub fn update_policy(
        &self,
        mfa_threshold: u8,
        booking_threshold: u8,
    ) -> Result<u64, RoutingError> {
        let mut current = self.policy.write().unwrap_or_else(|e| e.into_inner());
        let next = ThresholdPolicy {
            version: current.version + 1,
            mfa_threshold,
            booking_threshold,
        };
        next.validate()?;
        *current = next;
        Ok(next.version)
    }

    /// 사이트 전환 요청에 대한 2차 판정.
    pub fn decide(
        &self,
        assessment: &TrustAssessment,
        now_ms: u64,
    ) -> Result<RoutingDecision, RoutingError> {
        let policy = self.policy();
        let band = policy.classify(assessment.score);
        let strategy = select_strategy(assessment.tier, band);
        self.apply(
            strategy.on_assessment(),
            strategy.on_challenge_failed(),
            &assessment.session_id,
            policy.version,
            now_ms,
        )
    }

    /// 모의 인증 제공자의 문제를 돌려준다.
    pub fn challenge_prompt(
        &self,
        challenge_id: &str,
        now_ms: u64,
    ) -> Result<ChallengePrompt, RoutingError> {
        let state = self.lock();
        match state.challenges.get(challenge_id) {
            Some(c) if c.expires_at_ms > now_ms => Ok(ChallengePrompt {
                kind: c.kind,
                code: c.code.clone(),
            }),
            _ => Err(RoutingError::NotFound),
        }
    }

    /// 추가 인증 결과 처리. 문제당 한 번만 답할 수 있다(재시도 공격 방지).
    pub fn on_challenge_result(
        &self,
        challenge_id: &str,
        answer: &str,
        now_ms: u64,
    ) -> Result<RoutingDecision, RoutingError> {
        let challenge = {
            let mut state = self.lock();
            state
                .challenges
                .remove(challenge_id)
                .filter(|c| c.expires_at_ms > now_ms)
                .ok_or(RoutingError::NotFound)?
        };
        let action = if answer.trim() == challenge.code {
            RouteAction::Enter
        } else {
            challenge.on_failure
        };
        self.apply(
            action,
            challenge.on_failure,
            &challenge.session_id,
            self.policy().version,
            now_ms,
        )
    }

    /// 입장 권한을 한 번만 사용한다. 허니팟 권한도 같은 형식의 결과를 준다.
    pub fn redeem_grant(
        &self,
        grant_id: &str,
        session_id: &str,
        now_ms: u64,
    ) -> Result<EntryOutcome, RoutingError> {
        let mut state = self.lock();
        let grant = state
            .grants
            .get_mut(grant_id)
            .filter(|g| g.expires_at_ms > now_ms)
            .ok_or(RoutingError::NotFound)?;
        if grant.session_id != session_id {
            return Err(RoutingError::SessionMismatch);
        }
        if grant.consumed {
            return Err(RoutingError::AlreadyUsed);
        }
        grant.consumed = true;
        let isolated = grant.isolated;
        if isolated {
            state.isolated_entries += 1;
        }
        Ok(EntryOutcome {
            receipt: EntryReceipt {
                reservation_no: reservation_no(),
            },
            isolated,
        })
    }

    /// 입장 권한의 실제 대상 (관리자·개발용 조회).
    pub fn grant_target(&self, grant_id: &str) -> Option<RouteTarget> {
        self.lock().grants.get(grant_id).map(|g| {
            if g.isolated {
                RouteTarget::Honeypot
            } else {
                RouteTarget::RealBooking
            }
        })
    }

    pub fn stats(&self) -> RoutingStats {
        let state = self.lock();
        RoutingStats {
            pending_grants: state.grants.len(),
            pending_challenges: state.challenges.len(),
            isolated_entries: state.isolated_entries,
        }
    }

    fn apply(
        &self,
        action: RouteAction,
        on_failure: RouteAction,
        session_id: &str,
        policy_version: u64,
        now_ms: u64,
    ) -> Result<RoutingDecision, RoutingError> {
        let mut decision = RoutingDecision {
            decision_id: new_id(),
            session_id: session_id.to_owned(),
            target: RouteTarget::Blocked,
            redirect_url: self.config.blocked_url.clone(),
            grant_id: None,
            challenge_id: None,
            expires_at_ms: now_ms,
            policy_version,
        };
        match action {
            RouteAction::Enter | RouteAction::Isolate => {
                let isolated = action == RouteAction::Isolate;
                let expires_at_ms = now_ms + self.config.grant_ttl_ms;
                let grant_id = new_id();
                let mut state = self.lock();
                ensure_capacity(&mut state.grants, self.config.max_pending, now_ms, |g| {
                    g.expires_at_ms
                })?;
                state.grants.insert(
                    grant_id.clone(),
                    EntryGrant {
                        session_id: session_id.to_owned(),
                        isolated,
                        expires_at_ms,
                        consumed: false,
                    },
                );
                decision.target = if isolated {
                    RouteTarget::Honeypot
                } else {
                    RouteTarget::RealBooking
                };
                decision.redirect_url = format!("{}?grant={grant_id}", self.config.booking_url);
                decision.grant_id = Some(grant_id);
                decision.expires_at_ms = expires_at_ms;
            }
            RouteAction::Challenge(kind) => {
                let expires_at_ms = now_ms + self.config.challenge_ttl_ms;
                let challenge_id = new_id();
                let mut state = self.lock();
                ensure_capacity(
                    &mut state.challenges,
                    self.config.max_pending,
                    now_ms,
                    |c| c.expires_at_ms,
                )?;
                state.challenges.insert(
                    challenge_id.clone(),
                    PendingChallenge {
                        session_id: session_id.to_owned(),
                        kind,
                        code: challenge_code(),
                        on_failure,
                        expires_at_ms,
                    },
                );
                decision.target = RouteTarget::Challenge;
                decision.redirect_url =
                    format!("{}?challenge={challenge_id}", self.config.challenge_url);
                decision.challenge_id = Some(challenge_id);
                decision.expires_at_ms = expires_at_ms;
            }
            RouteAction::Deny => {}
        }
        Ok(decision)
    }

    fn lock(&self) -> MutexGuard<'_, RoutingState> {
        // 다른 스레드가 패닉해도 상태는 항목 단위로 일관되므로 계속 사용한다.
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// 상한에 닿으면 만료된 항목을 정리하고, 그래도 가득 차 있으면 거절한다.
fn ensure_capacity<V>(
    map: &mut HashMap<String, V>,
    max_pending: usize,
    now_ms: u64,
    expires_at_ms: impl Fn(&V) -> u64,
) -> Result<(), RoutingError> {
    if map.len() >= max_pending {
        map.retain(|_, v| expires_at_ms(v) > now_ms);
    }
    if map.len() >= max_pending {
        return Err(RoutingError::Overloaded);
    }
    Ok(())
}

/// 추측할 수 없는 식별자 (UUID v4, OS 난수).
fn new_id() -> String {
    Uuid::new_v4().simple().to_string()
}

fn challenge_code() -> String {
    let n = u32::from_le_bytes(Uuid::new_v4().as_bytes()[..4].try_into().unwrap_or([0; 4]));
    format!("{:06}", n % 1_000_000)
}

fn reservation_no() -> String {
    let id = Uuid::new_v4().simple().to_string();
    format!("R-{}", id[..10].to_uppercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: u64 = 1_000_000;

    fn service() -> RoutingService {
        RoutingService::new(RoutingConfig::default(), ThresholdPolicy::default()).unwrap()
    }

    fn assessment(score: u8, tier: Tier) -> TrustAssessment {
        TrustAssessment {
            session_id: "s-1".into(),
            score,
            tier,
        }
    }

    // UT-R07: 높은 점수 → 본예매 입장 권한
    #[test]
    fn high_score_enters_real_booking() {
        let d = service()
            .decide(&assessment(90, Tier::Trusted), NOW)
            .unwrap();
        assert_eq!(d.target, RouteTarget::RealBooking);
        let grant = d.grant_id.clone().unwrap();
        assert_eq!(d.redirect_url, format!("/booking.html?grant={grant}"));
        assert_eq!(d.challenge_id, None);
        assert_eq!(d.expires_at_ms, NOW + 120_000);
    }

    // UT-R08: Stage 1 차단 규칙 → 허니팟. 응답 형식은 본예매와 같다 (D6)
    #[test]
    fn hard_block_is_isolated_with_indistinguishable_response() {
        let svc = service();
        let real = svc.decide(&assessment(90, Tier::Trusted), NOW).unwrap();
        let fake = svc.decide(&assessment(0, Tier::Block), NOW).unwrap();
        assert_eq!(fake.target, RouteTarget::Honeypot);

        let (real, fake) = (real.to_client_response(), fake.to_client_response());
        let shape = |r: &TransitionResponse| {
            (
                r.redirect_url.split('=').next().unwrap().to_owned(),
                r.grant_id.as_ref().map(String::len),
                r.challenge_id.is_some(),
            )
        };
        assert_eq!(shape(&real), shape(&fake));
    }

    // UT-R09: 낮은 점수 → 캡차, 중간 점수 → MFA
    #[test]
    fn low_and_medium_scores_get_challenges() {
        let svc = service();
        let low = svc.decide(&assessment(10, Tier::Challenge), NOW).unwrap();
        let mid = svc.decide(&assessment(30, Tier::Challenge), NOW).unwrap();
        for d in [&low, &mid] {
            assert_eq!(d.target, RouteTarget::Challenge);
            assert_eq!(d.grant_id, None);
        }
        let kind = |d: &RoutingDecision| {
            svc.challenge_prompt(d.challenge_id.as_deref().unwrap(), NOW)
                .unwrap()
                .kind
        };
        assert_eq!(kind(&low), ChallengeKind::Captcha);
        assert_eq!(kind(&mid), ChallengeKind::Mfa);
    }

    fn answer_challenge(score: u8, correct: bool) -> (RoutingService, RoutingDecision) {
        let svc = service();
        let d = svc
            .decide(&assessment(score, Tier::Challenge), NOW)
            .unwrap();
        let id = d.challenge_id.unwrap();
        let code = svc.challenge_prompt(&id, NOW).unwrap().code;
        let answer = if correct { code } else { "wrong".into() };
        let result = svc.on_challenge_result(&id, &answer, NOW + 1).unwrap();
        (svc, result)
    }

    // UT-R10: 인증 통과 → 본예매 (캡차·MFA 모두)
    #[test]
    fn passing_challenge_enters_real_booking() {
        assert_eq!(
            answer_challenge(10, true).1.target,
            RouteTarget::RealBooking
        );
        assert_eq!(
            answer_challenge(30, true).1.target,
            RouteTarget::RealBooking
        );
    }

    // UT-R11: 캡차 실패 → 허니팟(D2), MFA 실패 → 접근 제한
    #[test]
    fn failing_challenge_follows_strategy() {
        let (_, captcha_failed) = answer_challenge(10, false);
        assert_eq!(captcha_failed.target, RouteTarget::Honeypot);
        assert!(captcha_failed.grant_id.is_some());

        let (_, mfa_failed) = answer_challenge(30, false);
        assert_eq!(mfa_failed.target, RouteTarget::Blocked);
        assert_eq!(mfa_failed.redirect_url, "/blocked.html");
        assert_eq!(mfa_failed.grant_id, None);
    }

    // UT-R12: 인증은 한 번만 답할 수 있고, 만료·미존재 ID는 거절
    #[test]
    fn challenge_is_single_use_and_expires() {
        let svc = service();
        let d = svc.decide(&assessment(10, Tier::Challenge), NOW).unwrap();
        let id = d.challenge_id.unwrap();
        svc.on_challenge_result(&id, "wrong", NOW).unwrap();
        assert_eq!(
            svc.on_challenge_result(&id, "wrong", NOW),
            Err(RoutingError::NotFound)
        );

        let d = svc.decide(&assessment(10, Tier::Challenge), NOW).unwrap();
        let id = d.challenge_id.unwrap();
        let expired = NOW + 120_000;
        assert_eq!(
            svc.challenge_prompt(&id, expired),
            Err(RoutingError::NotFound)
        );
        assert_eq!(
            svc.on_challenge_result(&id, "x", expired),
            Err(RoutingError::NotFound)
        );
    }

    // UT-R13: 입장 권한 1회 사용, 다른 세션·만료·미존재 거절
    #[test]
    fn grant_redeem_paths() {
        let svc = service();
        let d = svc.decide(&assessment(90, Tier::Trusted), NOW).unwrap();
        let grant = d.grant_id.unwrap();

        assert_eq!(
            svc.redeem_grant(&grant, "other", NOW),
            Err(RoutingError::SessionMismatch)
        );
        let outcome = svc.redeem_grant(&grant, "s-1", NOW).unwrap();
        assert!(!outcome.isolated);
        assert!(outcome.receipt.reservation_no.starts_with("R-"));
        assert_eq!(
            svc.redeem_grant(&grant, "s-1", NOW),
            Err(RoutingError::AlreadyUsed)
        );
        assert_eq!(
            svc.redeem_grant("missing", "s-1", NOW),
            Err(RoutingError::NotFound)
        );

        let d = svc.decide(&assessment(90, Tier::Trusted), NOW).unwrap();
        assert_eq!(
            svc.redeem_grant(&d.grant_id.unwrap(), "s-1", NOW + 120_000),
            Err(RoutingError::NotFound)
        );
    }

    // UT-R14: 허니팟 입장도 같은 형식의 예약번호를 주고, 격리 건수만 기록
    #[test]
    fn honeypot_entry_looks_successful() {
        let svc = service();
        let d = svc.decide(&assessment(0, Tier::Block), NOW).unwrap();
        let grant = d.grant_id.unwrap();
        assert_eq!(svc.grant_target(&grant), Some(RouteTarget::Honeypot));
        let outcome = svc.redeem_grant(&grant, "s-1", NOW).unwrap();
        assert!(outcome.isolated);
        assert!(outcome.receipt.reservation_no.starts_with("R-"));
        assert_eq!(svc.stats().isolated_entries, 1);
    }

    // UT-R15: 정책 변경이 다음 판정에 즉시 반영 (Observer), 잘못된 정책은 거절
    #[test]
    fn policy_update_applies_immediately() {
        let svc = service();
        let a = assessment(60, Tier::Observe);
        assert_eq!(
            svc.decide(&a, NOW).unwrap().target,
            RouteTarget::RealBooking
        );

        assert_eq!(svc.update_policy(30, 70), Ok(2));
        let d = svc.decide(&a, NOW).unwrap();
        assert_eq!(d.target, RouteTarget::Challenge);
        assert_eq!(d.policy_version, 2);

        assert!(matches!(
            svc.update_policy(70, 30),
            Err(RoutingError::InvalidPolicy(_))
        ));
        assert_eq!(svc.policy().version, 2);
    }

    // UT-R16: 대기 상한 — 만료 항목은 정리하고, 가득 차면 Overloaded
    #[test]
    fn capacity_is_bounded() {
        let config = RoutingConfig {
            max_pending: 2,
            ..RoutingConfig::default()
        };
        let svc = RoutingService::new(config, ThresholdPolicy::default()).unwrap();
        let a = assessment(90, Tier::Trusted);
        svc.decide(&a, NOW).unwrap();
        svc.decide(&a, NOW).unwrap();
        assert_eq!(svc.decide(&a, NOW), Err(RoutingError::Overloaded));
        // 앞의 두 권한이 만료되면 다시 받는다
        svc.decide(&a, NOW + 120_000).unwrap();
        assert_eq!(svc.stats().pending_grants, 1);
    }

    // UT-R17: 잘못된 초기 정책으로는 서비스를 만들 수 없다
    #[test]
    fn new_rejects_invalid_policy() {
        let bad = ThresholdPolicy {
            version: 1,
            mfa_threshold: 0,
            booking_threshold: 50,
        };
        assert!(RoutingService::new(RoutingConfig::default(), bad).is_err());
    }

    // UT-R18: 클라이언트 응답에는 판정 결과가 없다
    #[test]
    fn client_response_hides_target() {
        let d = service().decide(&assessment(0, Tier::Block), NOW).unwrap();
        let json = serde_json::to_string(&d.to_client_response()).unwrap();
        assert!(!json.contains("honeypot") && !json.contains("target"));
    }
}
