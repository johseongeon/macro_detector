use std::net::SocketAddr;

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use ed25519_dalek::{SigningKey, VerifyingKey};
use guard_verify_api::{router, AppState, ServerOptions};
use tracing_subscriber::EnvFilter;

/// 개발 모드에서 키를 주지 않았을 때 쓰는 고정 키. 운영에서는 절대 쓰지 않는다.
const DEV_SIGNING_KEY: [u8; 32] = [7u8; 32];

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::from_default_env())
        .init();

    // GUARD_DEV_MODE=1: 테스트베드용 개발 엔드포인트(/v1/dev/*)와 CORS를 켠다.
    let dev_mode = std::env::var("GUARD_DEV_MODE").is_ok_and(|v| v == "1");

    // TODO(Phase 3): 단일 키 대신 디바이스 등록 시 발급한 키 레지스트리에서 조회.
    let verifying_key = match std::env::var("GUARD_VERIFYING_KEY") {
        Ok(key_b64) => {
            let key_bytes: [u8; 32] = URL_SAFE_NO_PAD
                .decode(key_b64.trim())?
                .try_into()
                .map_err(|_| "GUARD_VERIFYING_KEY must be 32 bytes")?;
            VerifyingKey::from_bytes(&key_bytes)?
        }
        Err(_) if dev_mode => {
            tracing::warn!("GUARD_VERIFYING_KEY not set: using the fixed development key");
            SigningKey::from_bytes(&DEV_SIGNING_KEY).verifying_key()
        }
        Err(_) => {
            return Err("GUARD_VERIFYING_KEY (base64url Ed25519 public key) is required".into())
        }
    };

    let allow_origin = std::env::var("GUARD_ALLOW_ORIGIN")
        .ok()
        .or_else(|| dev_mode.then(|| "http://localhost:5173".to_string()));
    let options = ServerOptions {
        dev_mode,
        allow_origin,
        ..ServerOptions::default()
    };

    let addr: SocketAddr = std::env::var("GUARD_LISTEN_ADDR")
        .unwrap_or_else(|_| "127.0.0.1:8080".into())
        .parse()?;
    let listener = tokio::net::TcpListener::bind(addr).await?;
    tracing::info!(%addr, dev_mode, "verify-api listening");

    axum::serve(
        listener,
        router(AppState::with_options(verifying_key, options)?),
    )
    .await?;
    Ok(())
}
