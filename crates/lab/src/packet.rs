//! Time a real encrypted write, live hint, authenticated download and durable protocol receipt.

use crate::Result;
use jiff::Timestamp;
use sillok_core::{
    policy::{Role, Scope},
    task::{Change, Event, Item},
};
use sillok_link::{client::User, live::Live};
use sillok_wire::{
    box_key::Key,
    checkpoint::Checkpoint,
    device::Device,
    envelope::Envelope,
    protocol::{Batch, Cursor},
    transfer::{Notice, Range, Upload},
};
use std::time::{Duration, Instant};
use uuid::Uuid;

pub struct Producer {
    pub signer: Device,
    pub account: Uuid,
    pub scope: Scope,
    pub key: Key,
    pub cursor: Cursor,
}

/// Transport latency excludes sealing but includes database commit and the live multiplexing delay.
impl Producer {
    pub async fn round(&mut self, user: &User<'_>, live: &mut Live) -> Result<(u64, u64)> {
        let scope = self.scope;
        let event = Event {
            id: Uuid::now_v7(),
            archive: scope.archive,
            author: self.account,
            recorded: Timestamp::now(),
            change: Change::Save {
                base: None,
                item: Box::new(Item {
                    id: Uuid::now_v7(),
                    title: "synthetic row".into(),
                    ..Default::default()
                }),
            },
        };
        let object = match Envelope::seal(&event, &self.signer, &self.key, scope) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let batch = Batch {
            generation: self.cursor.generation,
            changes: vec![object],
        };
        let checkpoint = match Checkpoint::create(&self.signer, scope, &batch.changes) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let request = Upload { batch, checkpoint };
        let send = Instant::now();
        let result = match user.upload(&request).await {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let event_notice = match tokio::time::timeout(Duration::from_secs(12), live.receive()).await
        {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let notice = match event_notice {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let hint = send.elapsed().as_micros() as u64;
        if !matches!(notice,Notice::Changed(h) if h.stream==scope.stream&&h.head==result.cursor) {
            return Err("unexpected live notification".into());
        }
        let range = Range {
            generation: self.cursor.generation,
            after: self.cursor.position,
            through: Some(result.cursor.position),
        };
        let page = match user.page(scope.stream, range).await {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let bytes = match serde_json::to_vec(&page) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let next = match page.next(self.cursor, bytes.len()) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let ([proof], [row]) = (page.proofs.as_slice(), page.entries.as_slice()) else {
            return Err("incomplete delivery".into());
        };
        let identity = self.signer.identity();
        match proof.verify(&identity, scope) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        let opened = match row
            .object
            .open(&identity, self.account, scope, Role::Owner, &self.key)
        {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if opened != event || next != result.cursor {
            return Err("round-trip mismatch".into());
        }
        let verified = send.elapsed().as_micros() as u64;
        let state = match user.acknowledge(scope.stream, next).await {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if state.applied != 1 || state.position != next.position {
            return Err("missing application receipt".into());
        }
        self.cursor = next;
        Ok((hint, verified))
    }
}
