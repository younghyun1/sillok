//! Operator-only commands. Use one short-lived administration credential on an isolated restore.

use super::config;
use crate::{
    database::fence::Offline,
    error::{Error, Result},
};
use std::{io::Write, path::PathBuf};

/// The recovery command line never accepts database passwords, passphrases or session tokens.
pub async fn run(action: &str, argument: Option<String>) -> Result<()> {
    let db = match tokio::task::spawn_blocking(|| config::connection("SILLOK_RECOVERY_URL_FILE"))
        .await
    {
        Ok(Ok(value)) => value,
        Ok(Err(error)) => return Err(error),
        Err(_) => return Err(Error::Config),
    };
    let mut isolated = match Offline::open(&db).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    match (action, argument) {
        ("restore-fence", None) => {
            let count = match isolated.fence().await {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            tracing::info!(
                count,
                "Restored credentials revoked. Each stream requires owner approval"
            );
        }
        ("restore-list", None) => {
            let pending = match isolated.pending().await {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            let mut out = std::io::stdout().lock();
            for id in pending {
                match writeln!(out, "{id}") {
                    Ok(_) => {}
                    Err(error) => return Err(error.into()),
                }
            }
        }
        ("restore-challenge", Some(value)) => {
            let id = match value.parse() {
                Ok(value) => value,
                Err(_) => return Err(Error::Invalid),
            };
            let request = match isolated.challenge(id).await {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            match serde_json::to_writer(std::io::stdout().lock(), &request) {
                Ok(_) => {}
                Err(error) => return Err(error.into()),
            }
        }
        ("restore-apply", Some(path)) => {
            let through = match isolated.apply(PathBuf::from(path)).await {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            tracing::info!(through, "Verified stream and replaced generation");
        }
        _ => return Err(Error::Config),
    }
    Ok(())
}
