//! Revoke two keys at the account service. Verify the authorization gap between
//! disabling a device and distributing fresh keys to survivors.
use crate::{Result, installation::Installation, server::Lab};
use sillok::local::{
    api::Request,
    network::{Control, Response},
};
use sillok::vault::replica::outbox::Route;
use sillok_core::{
    client::Mutation,
    policy::{History, Role},
    task::{Change, Item},
};
use sillok_wire::{authorization::Renew, device::Device, directory::Address};
use uuid::Uuid;

/// A signed-in installation with no lists can still be found and removed.
pub(super) async fn exercise(
    lab: &Lab,
    a: &Installation,
    b: &Installation,
    archive: Uuid,
) -> Result<()> {
    let owner = lab.relay.user(&a.access);
    let unrelated = lab.relay.user(&b.access);
    let mut ids = Vec::new();
    let mut epoch = 5;
    for i in 0..2 {
        let device = match Device::generate(Uuid::now_v7()) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let session = match a.factor.sign_in(lab, a.address.account, &device, i).await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let inv = match owner.inventory().await {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if !inv.devices.iter().any(|row| row.device == device.id)
            || inv.devices.iter().any(|row| row.device == b.address.device)
        {
            return Err(anyhow::anyhow!("account device visibility"));
        }
        let fingerprint = match device.identity().fingerprint() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        match a
            .control(Control::Invite {
                archive,
                address: Address {
                    account: session.account,
                    device: device.id,
                },
                fingerprint,
                role: Role::Owner,
                history: History::Full,
            })
            .await
        {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        epoch += 1;
        match a.caught_up(archive, epoch, 4).await {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        if unrelated.revoke(device.id).await.is_ok() {
            return Err(anyhow::anyhow!("cross-account revocation"));
        }
        ids.push((device, session));
    }

    let mut retired = Vec::new();
    for (device, session) in ids {
        if retired.is_empty() {
            match crate::disconnect::replay(lab, &device, &session).await {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
        }
        let renewal = match Renew::create(&device, &session.refresh) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        match a.control(Control::Revoke { device: device.id }).await {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        if lab.relay.user(&session).heads().await.is_ok() || lab.relay.renew(&renewal).await.is_ok()
        {
            return Err(anyhow::anyhow!("disabled device kept a working session"));
        }
        retired.push(device.id);
    }
    let outsider = match unrelated.inventory().await {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if !outsider.holds.is_empty() {
        return Err(anyhow::anyhow!("foreign hold metadata"));
    }
    let response = match a.control(Control::Inventory).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let Response::Inventory { inventory } = response else {
        return Err(anyhow::anyhow!("missing directory"));
    };
    if inventory.devices.len() != 1
        || inventory.holds.len() != 2
        || inventory.holds.iter().any(|h| !retired.contains(&h.device))
    {
        return Err(anyhow::anyhow!("incomplete revocation list"));
    }
    let wait = a
        .until("key retirement", move |v| {
            let state = match v.connections() {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            Ok(state.archives.iter().any(|d| {
                d.scope.archive == archive && d.error.as_deref() == Some("remove_revoked_devices")
            }))
        })
        .await;
    match wait {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let item = Box::new(Item {
        id: Uuid::now_v7(),
        title: "Offline during revocation".into(),
        ..Default::default()
    });
    let mutations = vec![Mutation {
        id: Uuid::now_v7(),
        change: Change::Save { item, base: None },
    }];
    match a.client.request(Request::Save { archive, mutations }).await {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    let staged = a
        .client
        .store
        .call(move |v| {
            let values = match v.outgoing(archive, Route::Service) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            let Some(values) = values else {
                return Err(sillok_core::Error::Conflict.into());
            };
            let signer = match v.worker_device() {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            values.seal(&signer)
        })
        .await;
    let upload = match staged {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if owner.upload(&upload).await.is_ok() {
        return Err(anyhow::anyhow!("upload accepted under retired keys"));
    }
    if a.control(Control::Retire {
        archive,
        epoch,
        devices: vec![a.address.device],
    })
    .await
    .is_ok()
    {
        return Err(anyhow::anyhow!("owner removed its own recovery key"));
    }
    match a
        .control(Control::Retire {
            archive,
            epoch,
            devices: retired,
        })
        .await
    {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match a.caught_up(archive, epoch + 1, 5).await {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let inv = match owner.inventory().await {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if !inv.holds.is_empty() {
        return Err(anyhow::anyhow!("hold survived membership rotation"));
    }
    Ok(())
}
