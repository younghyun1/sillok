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

/// A warmed invitation must stop working as soon as its membership is withdrawn.
pub(crate) async fn withdraw(
    a: &Installation,
    b: &Installation,
    guest: &sillok_link::client::User<'_>,
    stream: Uuid,
    key: sillok_core::client::Ref,
    range: sillok_wire::transfer::Range,
) -> Result<()> {
    use sillok_wire::transfer::Range;
    let archive = key.archive;
    let range = Range { after: 3, ..range };
    for _ in 0..2 {
        match guest.page(stream, range).await {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
    }
    match a
        .control(Control::Remove {
            archive,
            address: b.address,
        })
        .await
    {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match b
        .until("membership withdrawal", move |v| match v.archives() {
            Ok(lists) => Ok(lists.iter().all(|a| a.scope.archive != archive)),
            Err(e) => Err(e),
        })
        .await
    {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    if guest.page(stream, range).await.is_ok()
        || guest.admission(stream, 2).await.is_ok()
        || b.client.store.call(move |v| v.detail(key)).await.is_ok()
    {
        return Err(anyhow::anyhow!("withdrawn membership still active"));
    }
    match a.caught_up(archive, 5, 4).await {
        Ok(_) => {}
        Err(error) => return Err(error),
    }

    Ok(())
}
