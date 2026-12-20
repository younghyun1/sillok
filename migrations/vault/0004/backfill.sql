-- Older encrypted development profiles lack the derived navigation fields.
ALTER TABLE item ADD COLUMN item_scheduled INTEGER NOT NULL DEFAULT 0 CHECK(item_scheduled IN (0,1));
ALTER TABLE item ADD COLUMN item_lane INTEGER GENERATED ALWAYS AS
    (CASE WHEN item_scheduled THEN 0 WHEN item_due IS NOT NULL THEN 1 ELSE 2 END) VIRTUAL;
UPDATE item SET item_scheduled=1 WHERE (item_archive_id,item_id) IN
    (SELECT schedule_archive_id,schedule_item_id FROM schedule WHERE schedule_current=1 AND schedule_enabled=1);
ALTER TABLE destination ADD COLUMN destination_pending INTEGER NOT NULL DEFAULT 0 CHECK(destination_pending>=0);
UPDATE destination SET destination_pending=(SELECT count(*) FROM outbox WHERE outbox_archive_id=destination_archive_id AND outbox_kind=destination_kind);
ALTER TABLE ledger ADD COLUMN ledger_activity_ms INTEGER NOT NULL DEFAULT 0;
ALTER TABLE ledger ADD COLUMN ledger_label TEXT NOT NULL DEFAULT 'Work' CHECK(length(ledger_label) BETWEEN 1 AND 96);
UPDATE ledger SET ledger_activity_ms=event_occurred_at_ms,ledger_label=event_kind FROM event WHERE event_id=ledger_legacy_id;
