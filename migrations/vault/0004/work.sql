-- Work replays follow canonical time even across independent deliveries.
CREATE INDEX event_move_idx ON event(event_recorded_at_ms,event_id) WHERE event_kind='record_moved';
CREATE INDEX event_parent_idx ON event(unhex(json_extract(event_json,'$.kind.parent_id'),'-'))
    WHERE event_kind IN ('record_moved','objective_added','task_recorded') AND json_extract(event_json,'$.kind.parent_id') IS NOT NULL;
CREATE INDEX ledger_edit_idx ON ledger(ledger_archive_id,ledger_item_id,ledger_recorded_ms,ledger_id)
    WHERE ledger_label IN ('Created','Edited') AND ledger_body IS NOT NULL;
UPDATE store_meta SET store_meta_value='5' WHERE store_meta_key='vault_revision';
