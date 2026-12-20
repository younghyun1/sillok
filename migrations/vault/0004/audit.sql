-- One stable snapshot. Return the first inconsistent relationship without
-- exposing task data or inserting user-controlled values into diagnostics.
SELECT EXISTS(SELECT 1 FROM pragma_foreign_key_check)
OR EXISTS(SELECT 1 FROM archive LEFT JOIN archive_key ON archive_key_archive_id=archive_id AND archive_key_epoch=archive_epoch
    WHERE archive_key_epoch IS NULL)
OR EXISTS(SELECT 1 FROM ledger JOIN event ON ledger_legacy_id=event_id
    WHERE ledger_archive_id<>?1 OR ledger_id<>event_id OR ledger_item_id IS NOT event_record_id
    OR ledger_recorded_ms<>event_recorded_at_ms OR ledger_activity_ms<>event_occurred_at_ms OR ledger_label<>event_kind)
OR EXISTS(SELECT 1 FROM record LEFT JOIN item ON item_archive_id=?1 AND item_id=record_id
    JOIN work_context ON work_context_id=record_work_context_id
    WHERE item_id IS NULL OR item_kind<>record_kind OR item_title<>record_text
    OR item_created_ms<>record_created_at_ms OR item_updated_ms<>record_updated_at_ms
    OR item_parent_id IS NOT record_parent_record_id OR item_purpose IS NOT record_purpose OR item_note IS NOT record_note
    OR item_status<>coalesce(record_prior_status,record_status) OR item_reason IS NOT record_retraction_reason
    OR item_repository IS NOT coalesce(work_context_git_root,work_context_cwd))
OR EXISTS(SELECT 1 FROM item LEFT JOIN record ON record_id=item_id WHERE item_archive_id=?1 AND record_id IS NULL)
OR EXISTS(SELECT 1 FROM record_tag LEFT JOIN item_tag ON item_tag_archive_id=?1 AND item_tag_item_id=record_tag_record_id
    AND item_tag_name=record_tag_text WHERE item_tag_name IS NULL)
OR EXISTS(SELECT 1 FROM item_tag LEFT JOIN record_tag ON record_tag_record_id=item_tag_item_id AND record_tag_text=item_tag_name
    WHERE item_tag_archive_id=?1 AND record_tag_text IS NULL)
OR EXISTS(SELECT 1 FROM item LEFT JOIN ledger ON ledger_archive_id=item_archive_id AND ledger_id=item_version
    WHERE ledger_item_id IS NOT item_id OR (ledger_body IS NOT NULL AND ledger_label NOT IN ('Created','Edited','Moved to Trash','Restored')))
OR EXISTS(SELECT 1 FROM lineage WHERE lineage_leaf<>(
    NOT EXISTS(SELECT 1 FROM lineage AS child WHERE child.lineage_archive_id=lineage.lineage_archive_id
        AND child.lineage_parent_id=lineage.lineage_version_id AND child.lineage_subject_id=lineage.lineage_subject_id
        AND child.lineage_kind=lineage.lineage_kind)
    AND NOT EXISTS(SELECT 1 FROM observation WHERE observation_archive_id=lineage_archive_id AND observation_item_id=lineage_subject_id
        AND observation_parent_id=lineage_version_id AND lineage_kind='reminder')))
OR EXISTS(SELECT 1 FROM schedule WHERE schedule_current AND NOT schedule_active)
OR EXISTS(SELECT 1 FROM deadline JOIN schedule ON deadline_archive_id=schedule_archive_id AND deadline_revision=schedule_revision
    WHERE deadline_item_id<>schedule_item_id OR NOT schedule_enabled OR NOT schedule_active)
OR EXISTS(SELECT 1 FROM category LEFT JOIN lineage ON category_archive_id=lineage_archive_id AND category_version=lineage_version_id
    WHERE lineage_subject_id IS NOT category_id OR lineage_kind<>'category' OR NOT lineage_enabled)
OR EXISTS(SELECT 1 FROM saved_view LEFT JOIN lineage ON saved_view_archive_id=lineage_archive_id AND saved_view_version=lineage_version_id
    WHERE lineage_subject_id IS NOT saved_view_id OR lineage_kind<>'view' OR NOT lineage_enabled)
OR EXISTS(SELECT 1 FROM outbox JOIN receipt ON outbox_archive_id=receipt_archive_id AND outbox_kind=receipt_kind
    AND outbox_operation=receipt_operation)
OR EXISTS(SELECT 1 FROM receipt LEFT JOIN sealed ON sealed_archive_id=receipt_archive_id AND sealed_operation=receipt_operation
    WHERE sealed_operation IS NULL)
OR EXISTS(SELECT 1 FROM receipt JOIN destination ON destination_archive_id=receipt_archive_id AND destination_kind=receipt_kind
    WHERE receipt_position<0);
