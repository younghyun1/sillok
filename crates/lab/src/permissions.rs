//! An established WebTransport connection must observe access changes issued over SSE.
use crate::{Result, installation::Installation};
use sillok::local::network::Control;
use sillok_core::policy::Role;
use uuid::Uuid;

/// The participant has current-items access only, so cannot be made a recovery authority.
pub(crate) async fn exercise(a: &Installation, b: &Installation, archive: Uuid) -> Result<()> {
    let access = |epoch, role, transfer| Control::Access {
        epoch,
        archive,
        account: b.address.account,
        role,
        transfer,
    };
    if a.control(access(2, Role::Owner, true)).await.is_ok() {
        return Err(anyhow::anyhow!("partial-history owner accepted"));
    }
    for (epoch, role) in [(2, Role::Viewer), (3, Role::Editor)] {
        match a.control(access(epoch, role, false)).await {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        match a.caught_up(archive, epoch + 1, 4).await {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        match b.caught_up(archive, epoch + 1, 4).await {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        let observed = match b.client.store.call(move |v| v.pin(archive)).await {
            Ok(Some(p)) => p,
            Ok(None) => return Err(anyhow::anyhow!("role changed by removing member")),
            Err(error) => return Err(error.into()),
        };
        if observed.role != role {
            return Err(anyhow::anyhow!("signed role did not propagate"));
        }
    }
    if a.control(access(2, Role::Viewer, false)).await.is_ok() {
        return Err(anyhow::anyhow!("stale membership decision accepted"));
    }
    Ok(())
}
