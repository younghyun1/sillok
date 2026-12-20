//! Bounded parsing of versioned Work files, archive metadata and delivery frames.
#![cfg_attr(fuzzing, no_main)]
use sillok::{domain::event::envelope::Event, legacy::codec, sync::layout::Manifest};
use sillok_wire::{protocol::Batch, transfer::Delivery};

/// An accepted input cannot silently rewrite canonical bytes or skip the cursor.
#[derive_fuzztest::fuzztest]
fn artifacts(mut data: Vec<u8>, large: bool) {
    data.truncate(65536);
    if codec::is_zstd(&data) {
        match codec::decode_archive(&data) {
            Ok(value) => assert_eq!(value.schema_version, 1),
            Err(_) => return,
        }
    }
    if let Ok(delivery) = serde_json::from_slice::<Delivery>(&data)
        && let Ok(cursor) = delivery.next(delivery.after, data.len())
    {
        assert_eq!(cursor.generation, delivery.after.generation);
        assert_eq!(
            cursor.position.checked_sub(delivery.after.position),
            Some(delivery.entries.len() as i64)
        );
        assert!(cursor.position <= delivery.head);
    }
    if let Ok(batch) = serde_json::from_slice::<Batch>(&data)
        && batch.validate(data.len(), large).is_ok()
    {
        assert!(!batch.changes.is_empty() && batch.changes.len() <= sillok_wire::PAGE_COUNT);
        if large {
            assert_eq!(batch.changes.len(), 1);
        }
    }
    if let Ok(manifest) = serde_json::from_slice::<Manifest>(&data) {
        let serialized = match serde_json::to_vec(&manifest) {
            Ok(bytes) => bytes,
            Err(_) => return,
        };
        assert!(
            matches!(serde_json::from_slice::<Manifest>(&serialized),Ok(copy) if copy==manifest)
        );
    }
    let text = match String::from_utf8(data) {
        Ok(value) => value,
        Err(_) => return,
    };
    if let Ok(event) = Event::parse(text) {
        let original = event.id();
        let key = event.order_key();
        assert!(
            matches!(Event::parse(event.raw),Ok(copy) if copy.id()==original && copy.order_key()==key)
        );
    }
}
