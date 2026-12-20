# Event format

The local store preserves two event representations. An existing Work event stays byte-for-byte compatible with the 1.2.0 CLI. [Native archive events](#archive-events) add tasks, schedules, membership-scoped actions and views. A separate encrypted envelope carries operations between installations.

## Work event

An original Work event occupies one JSON object. The writer serializes it once.

```json
{"event_id":"01a0f03f-0164-76b7-9651-b9d0a43f5d36","event_at":"2026-09-30T02:57:36.099Z","recorded_at":"2026-09-30T02:57:36.099Z","actor":"work","context":{"cwd":"/repo/src","git_root":"/repo","git_branch":"main","git_head":"3b2c398c...","git_remote":"https://github.com/o/r.git","session":"s-42"},"kind":{"type":"task_recorded","record_id":"01a0f03f-0163-778a-9ecb-1b15640507a2","parent_id":"01a0f03f-015e-70a1-97a8-1466a44a84dd","text":"Split reducer","tags":["rust"],"status":"completed"}}
```

`event_id`, `record_id` and `parent_id` use UUID strings. New IDs use UUIDv7. The legacy converter also derives deterministic IDs. `event_at` selects the Work day and supports backfilling. `recorded_at` orders changes and selects the old Git month. Jiff preserves the millisecond UTC format with a trailing `Z`. Optional fields are omitted except that a move to the top level writes a null `parent_id`.

## Canonical bytes

The source bytes reside in `event.event_json`. A [Work export](../../../src/storage/sqlite/events.rs) writes them as lines. An imported operation can carry unknown fields and types through an upgrade intact. Only the [legacy Git merge](git-sync.md#import-outstanding-1x-work) permits a tie-break between conflicting, unsealed legacy bytes. A different payload under a sealed operation ID is an integrity failure.

## Types

| `type` | Fields | Effect |
| --- | --- | --- |
| `objective_added` | `record_id`, `parent_id?`, `text`, `tags?`, `status` | Creates an objective |
| `task_recorded` | `record_id`, `parent_id?`, `text`, `purpose?`, `tags?`, `status` | Creates a task |
| `record_amended` | `record_id`, `text?`, `status?`, `purpose?`, `clear_purpose?`, `tags?`, `note?`, `clear_note?` | Changes given fields. `tags: []` clears |
| `record_moved` | `record_id`, `parent_id` | Re-parents. `null` is top-level |
| `record_retracted` | `record_id`, `reason` | Hides and remembers the prior status |
| `record_restored` | `record_id` | Restores with the prior status |

## Replay

[Work replay](../../../src/domain/reducer) uses the same order on every client.

1. Creation events build records. If one record id is created twice, the earliest `(recorded_at, event_id)` wins.
2. Parents that do not exist, and creation-time cycles, become top-level (replay reports a note).
3. Other events apply in `(recorded_at, event_id)` order. A move that would create a cycle or targets a missing parent is skipped.
4. Unknown types are counted and skipped.

[Ordinary writes](../../../src/storage/sqlite/writes.rs) apply the rules incrementally. [Backfilled changes](../../../src/vault/work_replay.rs) can require replay of scalar fields or a parent graph. `sillok vault doctor` checks authenticated pages and compares projections with history. The enrolled vault rejects the legacy in-place repair command.

## Evolution rules

The original compatibility contract still applies to Work event bytes.

1. New fields must be optional and must not change the meaning of existing fields. Readers ignore unknown fields.
2. New behavior gets a new `type` name. Existing types are never renamed, removed, or repurposed.
3. A change older readers must not silently skip (for example, a type that alters how existing records replay) raises the sync manifest's `min_reader_version`, so older binaries refuse the remote with `unsupported_format` instead of diverging.
4. Timestamp and id formats never change.

## Legacy data

0.9 and 0.10 stored bitcode-encoded events (in the Turso store's `events.event_payload` and in `.slk.zst` archives). `src/legacy` holds frozen copies of those types and converts them deterministically; the golden fixtures in `tests/fixtures/v0_10` pin the conversion. Conversion drops archive and day markers. Day parents become top level. `ObjectiveCompleted` becomes a completed amendment with a note. A task created as retracted or an amendment to retracted produces a separate retraction with a fixed reason and a deterministic UUIDv5.

## Archive events

[The domain event](../../../crates/core/src/task.rs) contains `id`, `archive`, `author`, `recorded`, an optional `work` stamp and a tagged `change`. Its ID is the idempotency key. Object references are archive-local. An observed base identifies the revision the writer edited. The encrypted [lineage index](../../../src/vault/lineage.rs) tracks independent properties. A saved title and a new reminder preference do not share a single last-write clock.

| Change | Meaning |
| --- | --- |
| `save`, `trash`, `restore` | Store a complete revision, hide it with a reason or explicitly restore it. Reminder reactivation requires confirmation. |
| `schedule`, `remind` | Version a recurrence or change reminder settings. The writer records observed competing reminder preferences. |
| `act` | Record an action against a stable opportunity and its revision. Corrections preserve history. |
| `group`, `ungroup` | Create or revise a category, or remove it. |
| `filter`, `forget` | Create or revise a saved view, or remove it. |
| `legacy` | Carry original Work bytes in a private archive. The shared-list policy forbids this type. |

[The Work adapter](../../../src/vault/mirror.rs) maps private GUI changes into the existing Work vocabulary. A Work stamp records the writer's occurrence time and whether a move actually occurred. A recipient does not infer a move by comparing with its own potentially concurrent parent. Decorations, cadence and saved views remain in the archive projection.

## Encrypted delivery

An [envelope](../../../crates/wire/src/envelope.rs) contains the protocol version, closed suite ID, archive and stream scope, epoch, device, operation ID and operation class. These fields are authenticated in a fixed order. The payload uses XChaCha20-Poly1305. Each envelope carries an Ed25519 signature. A [batch checkpoint](../../../crates/wire/src/checkpoint.rs) also authenticates the list of digests with Ed25519 and ML-DSA-87. An individual envelope alone does not supply that second signature.

[Download validation](../../../crates/wire/src/download.rs) binds the requested generation, starting position and captured head. Pages are bounded to 128 operations and 512 KiB with a 2 MiB exception for a single large operation. Validation counts received bytes. A page split across batches carries the necessary checkpoint proofs. The vault verifies pinned author identities and roles, both checkpoint signatures and all individual envelopes, then decrypts and compares the declared and actual classes. The local transaction advances the contiguous cursor together with the new projection. A malformed page never advances it.
