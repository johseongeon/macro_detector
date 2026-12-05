//! 시스템 테스트 드라이버.
//!
//! 탐지 엔진(guard-wasm `Engine`)과 FDS API 서버(guard-verify-api)를 실제 구성 그대로 띄우고
//! (서버는 실제 TCP 포트, HTTP 왕복) 스트레스 테스트와 성능 테스트를 실행한다.
//!
//! 사용법:
//!   cargo run -p guard-test-driver --release -- [all|perf|stress] [--quick] [--report <path>]
//!
//! 실패한 케이스가 있으면 종료 코드 1을 돌려준다.

mod perf;
mod stress;
mod support;

use std::fmt::Write as _;
use std::process::ExitCode;

use support::{CaseResult, Scale};

const USAGE: &str = "usage: guard-test-driver [all|perf|stress] [--quick] [--report <path.md>]";

struct Args {
    suite: String,
    scale: Scale,
    report: Option<String>,
}

fn parse_args() -> Result<Args, String> {
    let mut args = Args {
        suite: "all".into(),
        scale: Scale { quick: false },
        report: None,
    };
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "all" | "perf" | "stress" => args.suite = arg,
            "--quick" => args.scale.quick = true,
            "--report" => args.report = Some(it.next().ok_or("--report needs a path")?),
            "-h" | "--help" => return Err(USAGE.into()),
            other => return Err(format!("unknown argument: {other}\n{USAGE}")),
        }
    }
    Ok(args)
}

fn render_report(suite: &str, scale: Scale, results: &[CaseResult]) -> String {
    let passed = results.iter().filter(|r| r.passed).count();
    let mut out = String::new();
    let _ = writeln!(out, "# 시스템 테스트 결과 ({suite})\n");
    let _ = writeln!(
        out,
        "- 규모: {}\n- 빌드: {}\n- 결과: {passed}/{} 통과\n",
        if scale.quick { "quick" } else { "full" },
        if cfg!(debug_assertions) {
            "debug (성능 수치는 --release로 측정할 것)"
        } else {
            "release"
        },
        results.len()
    );
    let _ = writeln!(out, "| ID | 테스트 | 기준 | 측정값 | 결과 |");
    let _ = writeln!(out, "|---|---|---|---|---|");
    for r in results {
        let _ = writeln!(
            out,
            "| {} | {} | {} | {} | {} |",
            r.id,
            r.name,
            r.criterion,
            r.measured,
            if r.passed { "PASS" } else { "**FAIL**" }
        );
    }
    out
}

#[tokio::main(flavor = "multi_thread")]
async fn main() -> ExitCode {
    let args = match parse_args() {
        Ok(a) => a,
        Err(msg) => {
            eprintln!("{msg}");
            return ExitCode::from(2);
        }
    };

    let mut results = Vec::new();
    if matches!(args.suite.as_str(), "all" | "stress") {
        eprintln!("==> stress test");
        results.extend(stress::run(args.scale).await);
    }
    if matches!(args.suite.as_str(), "all" | "perf") {
        eprintln!("==> performance test");
        results.extend(perf::run(args.scale).await);
    }

    let report = render_report(&args.suite, args.scale, &results);
    println!("{report}");
    if let Some(path) = &args.report {
        if let Err(e) = std::fs::write(path, &report) {
            eprintln!("failed to write report {path}: {e}");
            return ExitCode::FAILURE;
        }
        eprintln!("report written: {path}");
    }

    if results.iter().all(|r| r.passed) {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
