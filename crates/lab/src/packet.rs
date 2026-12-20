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
        self.batch(user, live, 1).await
    }

    /// One authenticated batch may change many items. Timestamp the hint independently of POST completion.
    pub async fn batch(
        &mut self,
        user: &User<'_>,
        live: &mut Live,
        count: usize,
    ) -> Result<(u64, u64)> {
        let scope = self.scope;
        let (events, request) = match self.prepare(count) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let send = Instant::now();
        let observe = async {
            let outcome = match tokio::time::timeout(Duration::from_secs(15), live.receive()).await
            {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            let notice = match outcome {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            Result::<_>::Ok((notice, send.elapsed().as_micros() as u64))
        };
        let submit = async {
            let receipt = match user.upload(&request).await {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            Result::<_>::Ok(receipt)
        };
        let (result, (notice, hint)) = match tokio::try_join!(submit, observe) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if !matches!(notice,Notice::Changed(h) if h.stream==scope.stream&&h.head==result.cursor) {
            return Err(anyhow::anyhow!("unexpected live notification"));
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
        if page.entries.len() != count || next != result.cursor {
            return Err(anyhow::anyhow!("incomplete page"));
        }
        let [proof] = page.proofs.as_slice() else {
            return Err(anyhow::anyhow!("incomplete delivery"));
        };
        let identity = self.signer.identity();
        match proof.verify(&identity, scope) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        for (row, event) in page.entries.iter().zip(events) {
            let opened =
                match row
                    .object
                    .open(&identity, self.account, scope, Role::Owner, &self.key)
                {
                    Ok(value) => value,
                    Err(error) => return Err(error.into()),
                };
            if opened != event {
                return Err(anyhow::anyhow!("round-trip mismatch"));
            }
        }
        let verified = send.elapsed().as_micros() as u64;
        let state = match user.acknowledge(scope.stream, next).await {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if state.applied != 1 || state.position != next.position {
            return Err(anyhow::anyhow!("missing application receipt"));
        }
        self.cursor = next;
        Ok((hint, verified))
    }

    /// Seal before observing the network. Browser and native clients use the same wire payload.
    pub fn prepare(&self, count: usize) -> Result<(Vec<Event>, Upload)> {
        if !(1..=128).contains(&count) {
            return Err(anyhow::anyhow!("invalid probe batch size"));
        }
        let scope = self.scope;
        let mut events = Vec::with_capacity(count);
        let mut changes = Vec::with_capacity(count);
        for _ in 0..count {
            let event = Event {
                id: Uuid::now_v7(),
                archive: scope.archive,
                author: self.account,
                work: None,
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
            events.push(event);
            changes.push(object);
        }
        let batch = Batch {
            generation: self.cursor.generation,
            changes,
        };
        let checkpoint = match Checkpoint::create(&self.signer, scope, &batch.changes) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let request = Upload { batch, checkpoint };
        Ok((events, request))
    }
}
