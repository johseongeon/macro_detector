//! 수집한 세션 파일을 브라우저와 같은 엔진(`guard_wasm::Engine`)으로 재생해 특징을 뽑는다.
//!
//! 학습용 특징을 Python에서 따로 계산하면 클라이언트와 조금씩 어긋나기 쉽다.
//! 같은 Rust 코드로 재생하면 학습 데이터의 특징이 실제 판정 시점의 특징과 정확히 같다.
//!
//! 세션 파일 형식은 `apps/browser/bootstrap/collector-bootstrap.js`의 `exportSession()`과
//! 수집 서버(`testbed/server.py`)가 붙이는 메타데이터를 따른다.

use guard_features::{FeatureVector, FEATURE_NAMES};
use guard_scorer::{HardRule, Tier, Verdict};
use guard_wasm::Engine;
use serde::{Deserialize, Serialize};
use thiserror::Error;

pub const SESSION_FORMAT_VERSION: u32 = 1;

/// 엔진 링버퍼가 넘치지 않도록 이 간격마다 `tick()`으로 비운다.
/// 브라우저는 200ms마다 비우므로, 재생에서도 이벤트가 버려지지 않아야 결과가 같다.
const TICK_EVERY: usize = 1024;

#[derive(Debug, Error)]
pub enum ReplayError {
    #[error("invalid JSON: {0}")]
    Json(#[from] serde_json::Error),
    #[error("unsupported session format version {0}")]
    UnsupportedVersion(u32),
    #[error("unknown label {0:?} (expected \"human\" or \"macro\")")]
    BadLabel(String),
    #[error("record {index} is malformed")]
    BadRecord { index: usize },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Label {
    Human,
    Macro,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Record {
    Event {
        kind: u8,
        flags: u8,
        t_us: u64,
        x: f32,
        y: f32,
        extra: u16,
    },
    Native {
        injected: u64,
        native_moves: u64,
    },
}

#[derive(Deserialize)]
struct SessionFile {
    version: u32,
    session_id: String,
    label: String,
    #[serde(default)]
    tool: String,
    #[serde(default)]
    participant: String,
    #[serde(default)]
    truncated: bool,
    records: Vec<Vec<f64>>,
}

#[derive(Clone, Debug)]
pub struct Session {
    pub session_id: String,
    pub label: Label,
    /// 매크로 도구 이름 또는 입력 장치 메모.
    pub tool: String,
    /// 사용자 단위 데이터 분할용 가명 ID.
    pub participant: String,
    pub truncated: bool,
    pub records: Vec<Record>,
}

impl Session {
    pub fn from_json(s: &str) -> Result<Self, ReplayError> {
        let f: SessionFile = serde_json::from_str(s)?;
        if f.version != SESSION_FORMAT_VERSION {
            return Err(ReplayError::UnsupportedVersion(f.version));
        }
        let label = match f.label.as_str() {
            "human" => Label::Human,
            "macro" => Label::Macro,
            _ => return Err(ReplayError::BadLabel(f.label)),
        };
        let records = f
            .records
            .iter()
            .enumerate()
            .map(|(index, r)| parse_record(r).ok_or(ReplayError::BadRecord { index }))
            .collect::<Result<_, _>>()?;
        Ok(Self {
            session_id: f.session_id,
            label,
            tool: f.tool,
            participant: f.participant,
            truncated: f.truncated,
            records,
        })
    }
}

/// 브라우저에서 JS → WASM으로 넘어갈 때와 같은 변환을 적용한다
/// (정수 인자는 u32로 받은 뒤 잘라내고, 좌표는 f32, 시각은 u64).
fn parse_record(r: &[f64]) -> Option<Record> {
    if r.iter().any(|v| !v.is_finite()) {
        return None;
    }
    match r {
        [tag, kind, flags, t_us, x, y, extra] if *tag == 0.0 => Some(Record::Event {
            kind: *kind as u32 as u8,
            flags: *flags as u32 as u8,
            t_us: *t_us as u64,
            x: *x as f32,
            y: *y as f32,
            extra: *extra as u32 as u16,
        }),
        [tag, _t_us, injected, native_moves] if *tag == 1.0 => Some(Record::Native {
            injected: *injected as u32 as u64,
            native_moves: *native_moves as u32 as u64,
        }),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug)]
pub struct ReplayResult {
    pub features: FeatureVector,
    pub verdict: Verdict,
    pub sufficient_evidence: bool,
    pub dropped_events: u64,
}

pub fn replay(records: &[Record]) -> ReplayResult {
    let mut engine = Engine::new();
    for (i, r) in records.iter().enumerate() {
        match *r {
            Record::Event {
                kind,
                flags,
                t_us,
                x,
                y,
                extra,
            } => engine.push(kind, flags, t_us, x, y, extra),
            Record::Native {
                injected,
                native_moves,
            } => engine.record_native_report(injected, native_moves),
        }
        if i % TICK_EVERY == TICK_EVERY - 1 {
            engine.tick();
        }
    }
    let verdict = engine.tick();
    ReplayResult {
        features: *engine.features(),
        verdict,
        sufficient_evidence: engine.has_sufficient_evidence(),
        dropped_events: engine.dropped_events(),
    }
}

/// 학습 데이터 한 행 (JSON Lines로 출력).
#[derive(Debug, Serialize)]
pub struct FeatureRow {
    pub session_id: String,
    pub label: Label,
    pub tool: String,
    pub participant: String,
    pub truncated: bool,
    pub record_count: usize,
    pub dropped_events: u64,
    pub sufficient_evidence: bool,
    /// 특징 이름 → 값. 순서는 `FEATURE_NAMES`를 따른다.
    pub features: serde_json::Map<String, serde_json::Value>,
    /// 현재 클라이언트 모델 기준 판정 (모델 비교·회귀 확인용).
    pub score: u8,
    pub tier: &'static str,
    pub rule: Option<&'static str>,
}

pub fn feature_row(session: &Session) -> FeatureRow {
    let result = replay(&session.records);
    let features = FEATURE_NAMES
        .iter()
        .zip(result.features.0)
        .map(|(name, v)| (name.to_string(), serde_json::Value::from(v as f64)))
        .collect();
    FeatureRow {
        session_id: session.session_id.clone(),
        label: session.label,
        tool: session.tool.clone(),
        participant: session.participant.clone(),
        truncated: session.truncated,
        record_count: session.records.len(),
        dropped_events: result.dropped_events,
        sufficient_evidence: result.sufficient_evidence,
        features,
        score: result.verdict.score,
        tier: tier_name(result.verdict.tier),
        rule: result.verdict.hard_rule.map(rule_name),
    }
}

fn tier_name(t: Tier) -> &'static str {
    match t {
        Tier::Block => "block",
        Tier::Challenge => "challenge",
        Tier::Observe => "observe",
        Tier::Trusted => "trusted",
    }
}

fn rule_name(r: HardRule) -> &'static str {
    match r {
        HardRule::InjectedInput => "injected_input",
        HardRule::UntrustedEvents => "untrusted_events",
        HardRule::NativeMismatch => "native_mismatch",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use guard_features::idx;

    fn session_json(records: &str) -> String {
        format!(
            r#"{{"version":1,"session_id":"s1","label":"macro","tool":"pyautogui","participant":"p1","records":{records}}}"#
        )
    }

    #[test]
    fn parses_and_replays_a_session() {
        let s = Session::from_json(&session_json(
            "[[0,1,1,8000,1.5,2,0],[0,1,1,16000,4,2,0],[1,20000,3,9]]",
        ))
        .unwrap();
        assert_eq!(s.label, Label::Macro);
        assert_eq!(s.records.len(), 3);

        let row = feature_row(&s);
        assert_eq!(row.features["event_count"], 2.0);
        assert_eq!(row.features["injected_count"], 3.0);
        assert_eq!(row.tier, "challenge");
        assert_eq!(row.rule, Some("injected_input"));
        assert_eq!(row.features.len(), FEATURE_NAMES.len());
    }

    #[test]
    fn matches_engine_fed_directly() {
        let records: Vec<Record> = (0..50u64)
            .map(|i| Record::Event {
                kind: 1,
                flags: 1,
                t_us: i * 8000,
                x: (i * 3) as f32,
                y: (i % 7) as f32,
                extra: 0,
            })
            .collect();
        let mut engine = Engine::new();
        for i in 0..50u64 {
            engine.push(1, 1, i * 8000, (i * 3) as f32, (i % 7) as f32, 0);
        }
        engine.tick();
        assert_eq!(replay(&records).features, *engine.features());
    }

    #[test]
    fn long_sessions_drop_nothing() {
        let records: Vec<Record> = (0..20_000u64)
            .map(|i| Record::Event {
                kind: 1,
                flags: 1,
                t_us: i * 1000,
                x: i as f32,
                y: 0.0,
                extra: 0,
            })
            .collect();
        let r = replay(&records);
        assert_eq!(r.dropped_events, 0);
        assert_eq!(r.features.0[idx::EVENT_COUNT], 20_000.0);
        assert!(r.sufficient_evidence);
    }

    #[test]
    fn rejects_bad_input() {
        assert!(matches!(
            Session::from_json(&session_json("[[0,1,1]]")),
            Err(ReplayError::BadRecord { index: 0 })
        ));
        assert!(matches!(
            Session::from_json(&session_json("[[2,0,0,0]]")),
            Err(ReplayError::BadRecord { index: 0 })
        ));
        assert!(matches!(
            Session::from_json(r#"{"version":1,"session_id":"s","label":"bot","records":[]}"#),
            Err(ReplayError::BadLabel(_))
        ));
        assert!(matches!(
            Session::from_json(r#"{"version":9,"session_id":"s","label":"human","records":[]}"#),
            Err(ReplayError::UnsupportedVersion(9))
        ));
    }
}
