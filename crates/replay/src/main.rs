//! guard-replay: 세션 파일(.json)을 재생해 학습용 특징을 JSON Lines로 출력한다.
//!
//! 사용법: guard-replay [-o features.jsonl] <세션 파일 또는 디렉터리>...
//! 디렉터리는 하위의 *.json을 모두 읽는다. 잘못된 파일은 건너뛰고 오류를 stderr에 남긴다.

use std::fs;
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use guard_replay::{feature_row, Session};

fn main() -> ExitCode {
    let mut out_path: Option<PathBuf> = None;
    let mut inputs = Vec::new();
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-o" | "--out" => match args.next() {
                Some(p) => out_path = Some(p.into()),
                None => return usage(),
            },
            "-h" | "--help" => return usage(),
            _ => inputs.push(PathBuf::from(arg)),
        }
    }
    if inputs.is_empty() {
        return usage();
    }

    let mut files = Vec::new();
    for input in &inputs {
        if let Err(err) = collect_json_files(input, &mut files) {
            eprintln!("error: {}: {err}", input.display());
            return ExitCode::FAILURE;
        }
    }
    files.sort();

    let writer: Box<dyn Write> = match &out_path {
        Some(p) => match fs::File::create(p) {
            Ok(f) => Box::new(f),
            Err(err) => {
                eprintln!("error: {}: {err}", p.display());
                return ExitCode::FAILURE;
            }
        },
        None => Box::new(io::stdout().lock()),
    };
    let mut writer = BufWriter::new(writer);

    let (mut ok, mut failed) = (0usize, 0usize);
    for file in &files {
        let parsed = fs::read_to_string(file)
            .map_err(|e| e.to_string())
            .and_then(|s| Session::from_json(&s).map_err(|e| e.to_string()));
        match parsed {
            Ok(session) => {
                let line = serde_json::to_string(&feature_row(&session)).expect("row serializes");
                if let Err(err) = writeln!(writer, "{line}") {
                    eprintln!("error: write failed: {err}");
                    return ExitCode::FAILURE;
                }
                ok += 1;
            }
            Err(err) => {
                eprintln!("skip: {}: {err}", file.display());
                failed += 1;
            }
        }
    }
    if let Err(err) = writer.flush() {
        eprintln!("error: write failed: {err}");
        return ExitCode::FAILURE;
    }
    eprintln!("replayed {ok} session(s), skipped {failed}");
    if failed > 0 {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

fn collect_json_files(path: &Path, out: &mut Vec<PathBuf>) -> io::Result<()> {
    if path.is_dir() {
        for entry in fs::read_dir(path)? {
            collect_json_files(&entry?.path(), out)?;
        }
    } else if path.extension().is_some_and(|e| e == "json") {
        out.push(path.to_path_buf());
    }
    Ok(())
}

fn usage() -> ExitCode {
    eprintln!("usage: guard-replay [-o features.jsonl] <session.json | dir>...");
    ExitCode::from(2)
}
