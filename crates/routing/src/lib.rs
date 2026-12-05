//! 신뢰 점수 기반 사이트 전환 (FDS API 서버의 2차 판정).
//!
//! 신뢰 평가 → 위험 구간 분류([`ThresholdPolicy`]) → 구간별 전략([`RoutingStrategy`])
//! → 본예매 입장 / 추가 인증 / 허니팟 격리 / 접근 제한.
//!
//! 설계 근거: 클래스 다이어그램 v2 "신뢰 점수·판정 정책", "사이트 전환·본예매 입장·허니팟",
//! 통합 결정 D2(캡차 실패 시 허니팟), D3(여러 임계값), D6(허니팟 비노출).

pub mod policy;
pub mod service;
pub mod strategy;

pub use policy::{PolicyError, RiskBand, ThresholdPolicy};
pub use service::{
    ChallengePrompt, EntryOutcome, EntryReceipt, RouteTarget, RoutingConfig, RoutingDecision,
    RoutingError, RoutingService, RoutingStats, TransitionResponse, TrustAssessment,
};
pub use strategy::{select_strategy, ChallengeKind, RouteAction, RoutingStrategy};
