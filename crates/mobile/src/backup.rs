//! Mobile document pickers transfer only encrypted files. Paths are
//! short-lived app-private copies or platform-authorized document URLs.
use crate::{
    error::{Fault, Result},
    gate::Mobile,
};
use sillok::{error::SillokError, vault::profile::Vault};
use sillok_replica::store::crypto;
use sillok_wire::{box_key::Cost, local::Kit};
use std::path::Path;
use zeroize::Zeroizing;

impl Mobile {
    /// Serialize with foreground and background unlock. No vault worker or
    /// automatic sync can outlive the temporary recovery operation.
    async fn offline(
        &self,
        job: impl FnOnce(&Path) -> std::result::Result<(), SillokError> + Send + 'static,
    ) -> Result<()> {
        let active = self.host.lock().await;
        if active.is_some() {
            return Err(Fault::Conflict);
        }
        let path = self.path.clone();
        let result = crypto(move || job(&path)).await;
        drop(active);
        match result {
            Ok(()) => Ok(()),
            Err(_) => Err(Fault::Invalid {
                detail: "Check the backup file, recovery key, password and available space.".into(),
            }),
        }
    }
}

#[uniffi::export(async_runtime = "tokio")]
impl Mobile {
    /// Reauthenticate and verify the existing offline key before export.
    pub async fn backup_file(
        &self,
        destination: String,
        password: String,
        recovery: String,
    ) -> Result<()> {
        let secret = Zeroizing::new(password);
        let code = Zeroizing::new(recovery);
        self.offline(move |path| {
            let kit = match Kit::parse(&code) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            let vault = match Vault::unlock(path, &secret) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            drop(secret);
            vault.backup_file(Path::new(&destination), &kit)
        })
        .await
    }

    /// Verify every page and signed checkpoint without installing the archive.
    pub async fn verify_backup(&self, source: String, recovery: String) -> Result<()> {
        let code = Zeroizing::new(recovery);
        self.offline(move |path| {
            let kit = match Kit::parse(&code) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            let parent = match path.parent() {
                Some(value) => value,
                None => {
                    return Err(SillokError::datashape(
                        "private_path",
                        "Missing private backup directory.",
                    ));
                }
            };
            Vault::check_backup_in(Path::new(&source), &kit, parent)
        })
        .await
    }

    /// Only the empty first-run screen offers device replacement. Unlock
    /// remains a separate step after this method has returned successfully.
    pub async fn restore_backup(
        &self,
        source: String,
        recovery: String,
        password: String,
        new_kit: String,
    ) -> Result<()> {
        let secret = Zeroizing::new(password);
        let code = Zeroizing::new(recovery);
        let replacement = Zeroizing::new(new_kit);
        self.offline(move |path| {
            let kit = match Kit::parse(&code) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            let next = match Kit::parse(&replacement) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            match Vault::restore_file(
                path,
                Path::new(&source),
                &kit,
                &secret,
                &next,
                Cost::PORTABLE,
            ) {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
            Ok(())
        })
        .await
    }
}
