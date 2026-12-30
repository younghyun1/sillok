//! Typed client requests from the command line.
use super::{ctx::Ctx, vault::open};
use crate::{
    cli::{args::vault::Operation, output::outcome::Outcome},
    error::SillokError as Error,
    local::{
        api::{Reply, Request, unexpected},
        channel,
    },
};
use jiff::Timestamp;
use serde_json::json;
use sillok_core::client::Query;
use std::io::Read;

/// Use the same typed API for a local session and the standalone CLI.
pub(super) fn request(
    ctx: Ctx<'_>,
    operation: Operation,
    stdin: bool,
    direct: bool,
) -> Result<Outcome, Error> {
    if direct && matches!(operation, Operation::Diagnostics { .. }) {
        return Err(Error::Usage(
            "Diagnostics require a running, unlocked helper.".into(),
        ));
    }
    let mut owner = if direct {
        let vault = match open(&ctx.store_path, stdin) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        Some(vault)
    } else {
        None
    };
    let request = match operation {
        Operation::State => Request::State,
        Operation::Security => Request::Security,
        Operation::Diagnostics { clear: true } => Request::ClearDiagnostics,
        Operation::Diagnostics { clear: false } => Request::Log,
        Operation::Doctor => Request::Doctor,
        Operation::Today => {
            let date = match ctx.date(None) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            Request::Page(Query::today(date, ctx.zone.name().to_string()))
        }
        Operation::Archive { name, shared } => Request::Archive { name, shared },
        Operation::Request => {
            let mut bytes = zeroize::Zeroizing::new(Vec::new());
            match std::io::stdin().take(2_097_153).read_to_end(&mut bytes) {
                Ok(_) => {}
                Err(error) => return Err(error.into()),
            }
            if bytes.len() > 2_097_152 {
                return Err(sillok_core::Error::Limit.into());
            }

            match serde_json::from_slice(&bytes) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            }
        }
        _ => return Err(unexpected()),
    };
    let reply = match owner.as_mut() {
        Some(vault) => vault.handle(request, Timestamp::now()),
        None => channel::submit(&ctx.store_path, request),
    };
    let value = match reply {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let data = match value {
        Reply::Ok => json!({"valid":true}),
        other => match serde_json::to_value(other) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        },
    };
    Ok(Outcome::read("vault", data))
}
