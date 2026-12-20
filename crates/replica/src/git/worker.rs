//! A distinct bounded Git lane, cancelled with its owning service or on lock.

use super::transfer;
use crate::{
    error::{Error, Result},
    queue::Message,
    store::Store,
};
use sillok::{
    local::{
        api::Reply,
        network::{Control, Response},
    },
    vault::replica::outbox::Route,
};
use sillok_git::process;
use tokio::{sync::mpsc, task::JoinHandle};
use uuid::Uuid;

enum Work {
    Automatic,
    Manual(Message),
}

/// Long-running Git processes must not block HTTPS reconciliation or reminder actions.
pub(crate) struct Lane {
    submit: mpsc::Sender<Work>,
    task: JoinHandle<()>,
}

impl Drop for Lane {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Lane {
    pub(crate) fn start(store: Store) -> Self {
        let (submit, mut jobs) = mpsc::channel(2);
        let task = tokio::spawn(async move {
            while let Some(work) = jobs.recv().await {
                match work {
                    Work::Automatic => {
                        let ids = match store.call(|v| v.mirror_ids()).await {
                            Ok(value) => value,
                            Err(error) => {
                                tracing::warn!(code = error.code(), "Cannot list private mirrors");
                                continue;
                            }
                        };
                        for id in ids {
                            if let Err(error) = sync(&store, id).await {
                                tracing::warn!(code = error.code(), "Private fallback deferred");
                            }
                        }
                    }
                    Work::Manual(message) => {
                        let reply = match command(&store, message.command).await {
                            Ok(value) => Reply::Network(value),
                            Err(error) => error.reply(),
                        };
                        (message.complete)(reply);
                    }
                }
            }
        });
        Self { submit, task }
    }

    pub(crate) fn automatic(&self) {
        if self.submit.try_send(Work::Automatic).is_err() {
            tracing::debug!("Mirror queue is busy");
        }
    }

    pub(crate) fn manual(&self, message: Message) {
        if let Err(error) = self.submit.try_send(Work::Manual(message))
            && let Work::Manual(message) = error.into_inner()
        {
            (message.complete)(Error::Busy.reply());
        }
    }
}

async fn command(store: &Store, command: Control) -> Result<Response> {
    match command {
        Control::Git { archive, remote } => {
            if let Some(url) = remote.as_deref() {
                match process::validate(url) {
                    Ok(_) => {}
                    Err(error) => return Err(error.into()),
                }
            }
            match store
                .call(move |vault| vault.configure_mirror(archive, remote.as_deref()))
                .await
            {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
        }
        Control::SyncGit { archive } => match sync(store, archive).await {
            Ok(_) => {}
            Err(error) => return Err(error),
        },
        _ => return Err(Error::Unsupported),
    }
    Ok(Response::Done)
}

async fn sync(store: &Store, id: Uuid) -> Result<()> {
    if let Err(error) = transfer::run(store, id).await {
        let code = error.code();
        match store
            .call(move |vault| vault.sync_error(id, Route::Git, Some(code)))
            .await
        {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        return Err(error);
    }
    Ok(())
}
