//! 위험 구간별 처리 전략 (아키텍처 문서의 Strategy 패턴 `RoutingStrategy`).
//!
//! | 상황                         | 전략              | 1차 조치    | 인증 실패 시 |
//! |------------------------------|-------------------|-------------|--------------|
//! | Stage 1 차단 규칙(`Tier::Block`) | `HoneypotStrategy` | 허니팟 격리 | —            |
//! | `RiskBand::Low`              | `CaptchaStrategy` | 보안 캡차   | 허니팟 격리 (D2) |
//! | `RiskBand::Medium`           | `MfaStrategy`     | MFA         | 접근 제한    |
//! | `RiskBand::High`             | `BookingStrategy` | 본예매 입장 | —            |

use guard_scorer::Tier;
use serde::{Deserialize, Serialize};

use crate::policy::RiskBand;

/// 추가 인증 종류.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChallengeKind {
    Captcha,
    Mfa,
}

/// 전략이 내리는 조치.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RouteAction {
    /// 본예매 입장 권한 발급.
    Enter,
    /// 추가 인증 요구.
    Challenge(ChallengeKind),
    /// 허니팟 격리. 사용자에게는 본예매와 같은 응답을 준다 (D6).
    Isolate,
    /// 접근 제한.
    Deny,
}

pub trait RoutingStrategy: Sync {
    /// 평가 직후의 조치.
    fn on_assessment(&self) -> RouteAction;
    /// 추가 인증에 실패했을 때의 조치. 추가 인증을 요구하지 않는 전략은 호출되지 않는다.
    fn on_challenge_failed(&self) -> RouteAction;
}

pub struct BookingStrategy;
pub struct MfaStrategy;
pub struct CaptchaStrategy;
pub struct HoneypotStrategy;

impl RoutingStrategy for BookingStrategy {
    fn on_assessment(&self) -> RouteAction {
        RouteAction::Enter
    }
    fn on_challenge_failed(&self) -> RouteAction {
        RouteAction::Deny
    }
}

impl RoutingStrategy for MfaStrategy {
    fn on_assessment(&self) -> RouteAction {
        RouteAction::Challenge(ChallengeKind::Mfa)
    }
    // 중간 구간은 정상 사용자일 가능성이 있어 격리하지 않고 접근만 제한한다.
    fn on_challenge_failed(&self) -> RouteAction {
        RouteAction::Deny
    }
}

impl RoutingStrategy for CaptchaStrategy {
    fn on_assessment(&self) -> RouteAction {
        RouteAction::Challenge(ChallengeKind::Captcha)
    }
    // D2: 신뢰 점수가 낮고 캡차까지 실패하면 허니팟.
    fn on_challenge_failed(&self) -> RouteAction {
        RouteAction::Isolate
    }
}

impl RoutingStrategy for HoneypotStrategy {
    fn on_assessment(&self) -> RouteAction {
        RouteAction::Isolate
    }
    fn on_challenge_failed(&self) -> RouteAction {
        RouteAction::Isolate
    }
}

/// 전략 선택. 결정적 차단 규칙(`Tier::Block`)은 점수 구간보다 우선한다.
/// 학습 모델 점수만으로는 `Tier::Block`이 나오지 않으므로(guard_scorer 원칙),
/// 모델 점수만 낮은 사용자는 허니팟으로 바로 가지 않고 캡차 기회를 받는다.
pub fn select_strategy(tier: Tier, band: RiskBand) -> &'static dyn RoutingStrategy {
    if tier == Tier::Block {
        return &HoneypotStrategy;
    }
    match band {
        RiskBand::High => &BookingStrategy,
        RiskBand::Medium => &MfaStrategy,
        RiskBand::Low => &CaptchaStrategy,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // UT-R05: 전략 선택의 모든 분기 (Block 우선 + 구간 3개)
    #[test]
    fn select_strategy_covers_every_branch() {
        let cases = [
            (Tier::Block, RiskBand::High, RouteAction::Isolate),
            (Tier::Trusted, RiskBand::High, RouteAction::Enter),
            (
                Tier::Observe,
                RiskBand::Medium,
                RouteAction::Challenge(ChallengeKind::Mfa),
            ),
            (
                Tier::Challenge,
                RiskBand::Low,
                RouteAction::Challenge(ChallengeKind::Captcha),
            ),
        ];
        for (tier, band, expected) in cases {
            assert_eq!(
                select_strategy(tier, band).on_assessment(),
                expected,
                "{tier:?}/{band:?}"
            );
        }
    }

    // UT-R06: 인증 실패 시 조치 — 캡차 실패만 허니팟, MFA 실패는 접근 제한
    #[test]
    fn challenge_failure_actions() {
        assert_eq!(CaptchaStrategy.on_challenge_failed(), RouteAction::Isolate);
        assert_eq!(MfaStrategy.on_challenge_failed(), RouteAction::Deny);
        assert_eq!(BookingStrategy.on_challenge_failed(), RouteAction::Deny);
        assert_eq!(HoneypotStrategy.on_challenge_failed(), RouteAction::Isolate);
    }
}
