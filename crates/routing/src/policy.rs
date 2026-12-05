//! 판정 정책: 점수 → 위험 구간 분류 (클래스 다이어그램 v2 `ThresholdPolicy`, `RiskBand`).

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// 신뢰 점수 구간.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RiskBand {
    /// `score < mfa_threshold` → 보안 캡차.
    Low,
    /// `mfa_threshold <= score < booking_threshold` → MFA.
    Medium,
    /// `score >= booking_threshold` → 본예매.
    High,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum PolicyError {
    #[error("threshold must be in 1..=100 (got {0})")]
    OutOfRange(u8),
    #[error("mfa_threshold ({mfa}) must be lower than booking_threshold ({booking})")]
    NotIncreasing { mfa: u8, booking: u8 },
}

/// 관리자가 바꿀 수 있는 판정 정책. 점수는 0~100이며 높을수록 사람이다.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThresholdPolicy {
    pub version: u64,
    pub mfa_threshold: u8,
    pub booking_threshold: u8,
}

impl Default for ThresholdPolicy {
    /// `guard_scorer::Thresholds`의 challenge(20)·observe(50) 경계와 맞춘다.
    /// 그래야 검증 API가 허용(Observe 이상)한 사용자가 본예매로 간다.
    fn default() -> Self {
        Self {
            version: 1,
            mfa_threshold: 20,
            booking_threshold: 50,
        }
    }
}

impl ThresholdPolicy {
    /// 경계값이 1~100 안에 있고 `mfa < booking`인지 확인한다.
    /// 0이면 해당 구간이 비어 모든 사용자가 다음 구간으로 넘어가므로 허용하지 않는다.
    pub fn validate(&self) -> Result<(), PolicyError> {
        for threshold in [self.mfa_threshold, self.booking_threshold] {
            if !(1..=100).contains(&threshold) {
                return Err(PolicyError::OutOfRange(threshold));
            }
        }
        if self.mfa_threshold >= self.booking_threshold {
            return Err(PolicyError::NotIncreasing {
                mfa: self.mfa_threshold,
                booking: self.booking_threshold,
            });
        }
        Ok(())
    }

    pub fn classify(&self, score: u8) -> RiskBand {
        if score < self.mfa_threshold {
            RiskBand::Low
        } else if score < self.booking_threshold {
            RiskBand::Medium
        } else {
            RiskBand::High
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn policy(mfa_threshold: u8, booking_threshold: u8) -> ThresholdPolicy {
        ThresholdPolicy {
            version: 1,
            mfa_threshold,
            booking_threshold,
        }
    }

    // UT-R01: classify의 세 분기와 경계값(경계 바로 아래/정확히 경계)
    #[test]
    fn classify_covers_every_branch_at_boundaries() {
        let p = ThresholdPolicy::default();
        assert_eq!(p.classify(0), RiskBand::Low);
        assert_eq!(p.classify(19), RiskBand::Low);
        assert_eq!(p.classify(20), RiskBand::Medium);
        assert_eq!(p.classify(49), RiskBand::Medium);
        assert_eq!(p.classify(50), RiskBand::High);
        assert_eq!(p.classify(100), RiskBand::High);
    }

    // UT-R02: validate 통과 경로
    #[test]
    fn validate_accepts_default_and_extremes() {
        assert_eq!(ThresholdPolicy::default().validate(), Ok(()));
        assert_eq!(policy(1, 100).validate(), Ok(()));
    }

    // UT-R03: validate 범위 위반 분기 (각 경계값, 0과 101)
    #[test]
    fn validate_rejects_out_of_range() {
        assert_eq!(policy(0, 50).validate(), Err(PolicyError::OutOfRange(0)));
        assert_eq!(
            policy(20, 101).validate(),
            Err(PolicyError::OutOfRange(101))
        );
    }

    // UT-R04: validate 순서 위반 분기 (같음, 역전)
    #[test]
    fn validate_rejects_non_increasing() {
        let same = policy(50, 50).validate();
        assert_eq!(
            same,
            Err(PolicyError::NotIncreasing {
                mfa: 50,
                booking: 50
            })
        );
        assert!(policy(60, 40).validate().is_err());
    }
}
