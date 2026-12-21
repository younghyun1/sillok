//! Derive activity captions and current completion state without changing canonical history.

/// Compare the edit with the preceding explicit status. The per-item recorded-time index includes
/// the UUID tie-breaker. A CLI title-only amendment supplies no status and preserves its predecessor.
pub(super) const BEFORE: &str = "
CASE WHEN ledger_conflict=0 AND ledger_label IN ('Edited','record_amended') THEN (
    SELECT CASE WHEN prior.ledger_legacy_id IS NULL
        THEN json_extract(CAST(prior.ledger_body AS TEXT),'$.change.item.status')
        ELSE json_extract(original.event_json,'$.kind.status') END
    FROM ledger prior LEFT JOIN event original ON original.event_id=prior.ledger_legacy_id
    WHERE prior.ledger_archive_id=ledger.ledger_archive_id AND prior.ledger_item_id=ledger.ledger_item_id
      AND (prior.ledger_recorded_ms,prior.ledger_id)<(ledger.ledger_recorded_ms,ledger.ledger_id)
      AND prior.ledger_conflict=0
      AND (prior.ledger_label IN ('Created','Edited','task_recorded','objective_added')
           OR (prior.ledger_label='record_amended' AND json_extract(original.event_json,'$.kind.status') IS NOT NULL))
    ORDER BY prior.ledger_recorded_ms DESC,prior.ledger_id DESC LIMIT 1
) IS 'completed' ELSE 0 END";

/// A single creation uses the current projection and needs no JSON at all. A check-in must still
/// be the winning outcome on the same nominal slot, even if the task's next slot is already due.
pub(super) const AFTER: &str = "
CASE
WHEN ledger_conflict THEN NULL
WHEN ledger_label='Done' THEN EXISTS(
    SELECT 1 FROM outcome WHERE outcome_archive_id=ledger_archive_id AND outcome_id=ledger_id
        AND outcome_winner=1 AND outcome_closed=1)
WHEN ledger_label NOT IN ('Created','Edited','task_recorded','objective_added','record_amended') THEN NULL
WHEN ledger_id=item_version AND ledger_label<>'record_amended' THEN item_status='completed'
WHEN ledger_legacy_id IS NULL THEN json_extract(CAST(ledger_body AS TEXT),'$.change.item.status')='completed'
ELSE (SELECT json_extract(event_json,'$.kind.status') FROM event WHERE event_id=ledger_legacy_id)='completed'
END";

/// Translate legacy event kinds only when displaying them. The signed history keeps its original names.
pub(super) fn work_label(label: &str) -> Option<&'static str> {
    match label {
        "objective_added" | "task_recorded" => Some("Created"),
        "record_amended" => Some("Edited"),
        "record_retracted" => Some("Moved to Trash"),
        "record_restored" => Some("Restored"),
        "record_moved" => Some("Moved"),
        _ => None,
    }
}

/// An undo updates the summary while preserving the former transition in the timeline.
pub(super) fn caption(label: &str, before: bool, after: Option<bool>) -> (&str, bool) {
    match (label, before, after) {
        ("Done", _, Some(true)) => ("Done", true),
        ("Done", _, _) => ("Earlier check-in", false),
        (_, false, Some(true)) => ("Completed", true),
        (_, true, Some(false)) => ("Reopened", false),
        _ => match work_label(label) {
            Some(name) => (name, false),
            None => (label, false),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn translated_kinds_do_not_override_a_more_specific_transition() {
        assert_eq!(work_label("objective_added"), Some("Created"));
        assert_eq!(work_label("task_recorded"), Some("Created"));
        assert_eq!(work_label("record_moved"), Some("Moved"));
        assert_eq!(work_label("Done"), None);
        assert_eq!(caption("record_amended", false, None), ("Edited", false));
        assert_eq!(
            caption("record_amended", false, Some(true)),
            ("Completed", true)
        );
        assert_eq!(
            caption("record_amended", true, Some(false)),
            ("Reopened", false)
        );
    }
}
