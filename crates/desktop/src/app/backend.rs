//! Helper discovery and credential hand-off. No blocking work runs inside the UI thread.

use super::{
    events::Message,
    gate::{Gate, Stage},
    jobs::{Job, Payload, Work},
    model::App,
};
use iced::Task;
use sillok::{
    error::SillokError as Error,
    local::{
        api::{Request, unexpected},
        channel,
        startup::{self, Start},
    },
    vault::{inspection::Inspection, migration, profile::Vault},
};
use sillok_wire::{box_key::Cost, local::Kit};
use std::{path::Path, sync::Arc};

impl App {
    /// A wait uses its own thread so closing the renderer never blocks executor shutdown.
    pub fn run(&self, job: Job, work: Work) -> Task<Message> {
        let epoch = self.epoch;
        let path = Arc::clone(&self.path);
        Task::perform(
            async move {
                let result = if matches!(job, Job::Watch) {
                    wait(path, work).await
                } else {
                    match tokio::task::spawn_blocking(move || execute(&path, work)).await {
                        Ok(value) => value,
                        Err(_) => Err(Error::operation(
                            "worker",
                            "Local worker stopped. Reopen the profile.",
                        )),
                    }
                };
                Message::Received { epoch, job, result }
            },
            std::convert::identity,
        )
    }

    /// Never retain a copy of the submitted password in the view state.
    pub fn submit_gate(&mut self, device: bool) -> Task<Message> {
        if self.busy {
            return Task::none();
        }
        self.error = None;
        match self.gate.ready(device) {
            Err(error) => return self.fail(error),
            Ok(false) => return iced::widget::operation::focus("proof"),
            Ok(true) => {}
        }
        self.busy = true;
        let mut gate = std::mem::take(&mut self.gate);
        self.gate.stage = gate.source;
        self.gate.source = gate.source;
        self.gate.report = gate.report.take();
        self.run(Job::Unlock, Work::Unlock(Box::new(gate), device))
    }
}

/// Wait until the vault generation changes or the helper closes the connection.
async fn wait(path: Arc<Path>, work: Work) -> Result<Payload, Error> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    match std::thread::Builder::new()
        .name("sillok-notify".into())
        .stack_size(1024 * 1024)
        .spawn(move || {
            drop(tx.send(execute(&path, work)));
        }) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    match rx.await {
        Ok(value) => value,
        Err(_) => Err(unexpected()),
    }
}

/// The owner of a profile is always a separate process.
fn execute(path: &Path, work: Work) -> Result<Payload, Error> {
    match work {
        Work::Inspect => {
            let report = match Inspection::read(path) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            if report.version != Some(4) || report.interrupted {
                return Ok(Payload::Found(report));
            }
            match channel::call(path, &Request::State) {
                Ok(reply) => Ok(Payload::Reply(reply)),
                Err(error) if error.code() == "vault_locked" => Ok(Payload::Found(report)),
                Err(error) => Err(error),
            }
        }
        Work::Unlock(mut gate, device) => {
            match unlock(path, &mut gate, device) {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
            drop(gate);
            let state = match channel::call(path, &Request::State) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            Ok(Payload::Reply(state))
        }
        Work::Call(request) => {
            let reply = match channel::call(path, &request) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            if let sillok::local::api::Reply::Network(sillok::local::network::Response::Browser {
                url,
            }) = &reply
            {
                if !matches!(&*request, Request::Network(c) if matches!(**c,sillok::local::network::Control::Connect{..}))
                    || !url.starts_with("https://")
                {
                    return Err(unexpected());
                }
                if webbrowser::open(url).is_err() {
                    return Err(Error::operation(
                        "browser",
                        "Cannot open the browser. Check your default browser and try again.",
                    ));
                }
            }
            Ok(Payload::Reply(reply))
        }
    }
}

/// Commit enrollment only after the user verified an independent recovery secret.
fn unlock(path: &Path, gate: &mut Gate, device: bool) -> Result<(), Error> {
    match gate.source {
        Stage::Unlock => {}
        Stage::Resume => match migration::resume(path, &gate.password) {
            Ok(_) => {}
            Err(error) => return Err(error),
        },
        Stage::Create | Stage::Upgrade | Stage::Recover => {
            let raw = match &gate.kit {
                Some(value) => value,
                None => return Err(unexpected()),
            };
            let kit = match Kit::parse(raw) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            if gate.source == Stage::Recover {
                let old = match Kit::parse(&gate.old_kit) {
                    Ok(value) => value,
                    Err(error) => return Err(error.into()),
                };
                match Vault::recover(path, &old, &gate.password, &kit) {
                    Ok(_) => {}
                    Err(error) => return Err(error),
                }
            } else {
                let cost = match Cost::DESKTOP.calibrate() {
                    Ok(value) => value,
                    Err(error) => return Err(error.into()),
                };
                match migration::enroll(
                    path,
                    &gate.password,
                    &kit,
                    gate.source == Stage::Upgrade,
                    cost,
                ) {
                    Ok(_) => {}
                    Err(error) => return Err(error),
                }
            }
        }
        _ => return Err(unexpected()),
    }
    let start = Start {
        password: std::mem::take(&mut *gate.password),
        use_keychain: device,
        remember: gate.remember && !device,
    };
    startup::launch(path, &start)
}
