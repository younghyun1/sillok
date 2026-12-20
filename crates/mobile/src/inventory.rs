//! Account management is on demand. The local roster supplies names, authority and epoch.
use crate::{
    error::{Fault, Result, id},
    gate::Mobile,
};
use sillok::local::network::{Control, Response};
use sillok_core::policy::Role;
use std::collections::BTreeMap;

#[derive(uniffi::Record)]
pub struct RegisteredDevice {
    pub device: String,
    pub fingerprint: String,
    pub created_ms: i64,
    pub current: bool,
}

#[derive(uniffi::Record)]
pub struct BlockedArchive {
    pub archive: String,
    pub name: String,
    pub epoch: i64,
    pub owner: bool,
    pub devices: Vec<String>,
}

#[derive(uniffi::Record)]
pub struct DeviceList {
    pub devices: Vec<RegisteredDevice>,
    pub blocked: Vec<BlockedArchive>,
}

#[uniffi::export(async_runtime = "tokio")]
impl Mobile {
    /// Never allow a remote display string to label a local archive.
    pub async fn inventory(&self) -> Result<DeviceList> {
        let response = match self.control(Control::Inventory).await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let Response::Inventory { inventory } = response else {
            return Err(Fault::Failed);
        };
        let state = match self.state().await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let devices = inventory
            .devices
            .into_iter()
            .map(|d| RegisteredDevice {
                device: d.device.to_string(),
                current: d.device == state.device,
                fingerprint: d.fingerprint,
                created_ms: d.created_ms,
            })
            .collect();
        let mut groups = BTreeMap::new();
        for hold in inventory.holds {
            groups
                .entry(hold.stream)
                .or_insert_with(Vec::new)
                .push(hold.device.to_string());
        }
        let mut blocked = Vec::new();
        for archive in state.archives {
            if let Some(devices) = groups.remove(&archive.scope.stream) {
                blocked.push(BlockedArchive {
                    archive: archive.scope.archive.to_string(),
                    epoch: archive.scope.epoch,
                    name: archive.name,
                    owner: archive.role == Role::Owner,
                    devices,
                });
            }
        }
        Ok(DeviceList { devices, blocked })
    }

    /// The writer revalidates all targets against the signed epoch before any key rotation.
    pub async fn retire(&self, entry: BlockedArchive) -> Result<()> {
        let archive = match id(&entry.archive) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if entry.devices.len() > sillok_wire::membership::DEVICE_LIMIT {
            return Err(Fault::Denied);
        }
        let devices = match entry
            .devices
            .iter()
            .map(|s| id(s))
            .collect::<Result<Vec<_>>>()
        {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let response = match self
            .control(Control::Retire {
                archive,
                epoch: entry.epoch,
                devices,
            })
            .await
        {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        match response {
            Response::Published { scope, .. } if scope.archive == archive => Ok(()),
            _ => Err(Fault::Failed),
        }
    }
}
