# Day views and trees

Sillok stores instants and dated schedule rules. The Work CLI uses `--tz`, `SILLOK_TZ`, then the system IANA zone. An unknown system zone selects UTC and adds a warning. A compact read has a `warnings` field only when needed. In `--json` mode warnings travel in the outer envelope. Human warnings go to stderr.

## Work day

1. [Jiff](../../../src/domain/zone.rs) resolves a half-open window from the selected local date to the next. The Work compatibility path chooses the earliest occurrence of the first valid clock hour, including midnight when it exists. A missing civil date fails explicitly. A timestamp in a fold requires an offset.
2. [The activity query](../../../src/storage/sqlite/events.rs) uses `event_occurred_at_ms` and then insertion sequence for ties. It reads record ID and kind directly, extracting `kind.status` only on amendments. The first occurrence of each label wins. A completed creation counts as `recorded`. A later transition to completed counts as `completed`. Other labels are `amended`, `moved`, `retracted` and `restored`.
3. [The record query](../../../src/storage/sqlite/reads.rs) reads the same window and follows visible parents by ID in a recursive common table expression. `UNION` deduplicates shared paths. Retraction stops an ascent. Context rows have no activity field. All labels, records and batches of up to 500 tag lookups share a read snapshot.
4. [The display projection](../../../src/domain/tree.rs) borrows the records and orders roots and siblings by creation time then ID. A missing parent makes a displayed root. Cycles and duplicate rows produce `invalid_datashape`. [The iterative JSON writer](../../../src/cli/output/forest.rs) retains nested `children` arrays without a recursive object graph. The terminal shows the numeric depth beyond 32 indentation levels. `--full` includes the recorded working context.

`day` shows the current visible state of records with activity in the selected interval. A later edit can therefore affect the title seen on an earlier day. `export --events` preserves the historical bytes.

### Cursor reads

The [Work cursor](../../../src/commands/paging.rs) binds a position to a read and its filters. Treat it as a continuation, never an authorization token or a snapshot across edits. A paged query or objective list selects the newest matching records by creation time and ID. A paged day selects records by latest activity time on that day and ID. Read one extra match to determine whether another page exists. In the [day projection](../../../src/storage/sqlite/activity.rs), ancestors supply context on every page that needs them. They do not consume a result slot. Only the selected records contribute activity on that page. Resolve matches, parents and activity in one read transaction. Unpaged reads retain their existing shape.

The editor's Body and the CLI's `--body` use the existing note value. A creation carrying a body writes both events in the same transaction. Existing event readers, sync peers and backups retain the previous schema. A clear is an amendment. It preserves the earlier text in history.

## Work tree

`tree <id>` selects the specified root and follows visible descendants through `record_parent_idx` in a single recursive query. The selected root can be retracted, and a hidden descendant stops its branch. The output omits the selected root's external parent and the entire activity field. A missing ID returns `record_not_found`. The local helper still limits individual responses to 8 MiB. Use narrower queries or an event export for a large history.

## `status`

The caller resolves its repository root (else the working directory), the main checkout when the root is a linked worktree, and the sanitized `origin` URL. A context belongs to the repository when it was recorded under either root, in the same directory outside Git, or in any checkout with the same remote. Remotes are compared by `remote_key` (`host/path`, omitting the scheme, login, port and `.git`), so `status` first collects every stored spelling of the current remote with a loose scan of the remote index and matches all of them, so work from other worktrees, other clones, and other machines is included. `status` lists the most recently touched records with events in those contexts, and the open objectives that were created there or are parents of that recent work. `--all` drops the filter.

## Today, timeline and reports

The CLI reads the Work archive. [The application page](../../../src/vault/page.rs) combines permitted Work, personal and shared rows under one local generation. It applies archive, category, search and saved filters before taking a page, then reads one extra row to detect continuation. [The timeline](../../../src/vault/agenda.rs) queries the selected civil day independently of that page, so completed entries remain visible. The compact view reserves space for up to 256 recent actions within 512 total entries and marks condensed days. A local save, a relay receipt and another device's acknowledgment have different meanings.

Desktop and browser clients request one-based [page numbers](../../../src/vault/numbered.rs). Counts and seeks use the same membership, scope, search and saved-view predicates as the page. A seek reads a single boundary key before the normal cursor query. Calendar pages evaluate scheduled items in bounded batches, skipping inactive slots and retaining only the requested and last boundaries. SQLite counts the remaining unscheduled items. Shrinking results clamp the request to the last available page. Cursor clients continue to use the bounded lookahead without an extra count.

The optional [outline](../../../src/vault/outline.rs) applies to All tasks and History → All items. It pages roots first. A child becomes a root when its parent is missing, retracted or outside the active filter. Each requested branch is keyed by archive and item. One window query ranks siblings by creation time and item ID and reads up to eight children per branch. A bounded traversal attaches only descendants reachable from this page, then one count query supplies the next set of disclosure controls. At most 16 open branches add 128 rows, independent of archive size. The request carries expansion state. No hierarchy cache or sync writes are needed.

**History → By day** pages through [all task activity](../../../src/vault/journal.rs) on that civil day, newest first. Each transition includes its operation ID, author and conflict flag. A backfill appears on the date of the action. Titles, category filters and the item opened from a row reflect the current record, including authorized items in Trash. Shared proposals isolated after losing access stay outside the feed. The [cursor](../../../crates/core/src/paging.rs) carries milliseconds, operation ID and archive ID so a repeated clock hour or the same ID in two archives cannot drop a row. The reader rejects an item cursor or a timestamp outside the day. **All items** retains the existing item browser.

[Item activity](../../../src/vault/history.rs) uses local arrival order, with pages of up to 128 visible labels and an optional extra label for lookahead. It reads the labels validated at ingestion through a separate [index](../../../migrations/vault/0004/activity.sql) and leaves large payloads on disk.

[Reports](../../../src/vault/report.rs) use civil boundaries in the selected zone. Schedule revisions preserve earlier history. The planned and actual day can differ. Continuations bind the local generation, and partial results stay marked until complete. [Work counts](../../../src/vault/statistics.rs) reuse one authorized unfiltered calendar window. A newly recorded backfill advances the event sequence and invalidates the window even when the event happened long ago. Text, category and item-specific filters use their own queries.

## Chore check-ins

Fold each authorized recurring schedule into one [strip](../../../crates/core/src/chores.rs) aligned with the report’s civil dates. [Slot reduction](../../../src/vault/samples.rs) uses the winner for each occurrence, including corrections. One-off entries still count in aggregate totals. A checked day includes a partial day. An early completion appears on its planned day immediately, even before it enters the due-time percentage. The aggregate and the strips answer different questions.

A gap requires an unfulfilled opportunity, no check-in and a closed local day. Upcoming times, deliberate skips, pauses and days without obligations stay distinct. Recompute at the next local midnight if a day is open. For a period goal, place credit on the slots where the person checked in. An empty week can produce a gap on the closing day only. A clipped window must never move an action to its first visible date. One or more consecutive gaps followed by a checked day count as one return. Rest, pause and skip days do not change the count.

When a person opens a square, filter the timeline by both archive and item. The square describes a planned day. The activity belongs to the day it actually happened. An early or late completion can leave the selected day without activity even though the calendar shows a check. Distinguish this from an unscheduled day or an unfinished opportunity. Opening or leaving a day never changes its mark.

Keep at most 128 strips of 366 marks across report pages. Continue accumulating totals past that bound. Mark hidden rows and never infer gaps from a truncated expansion. A change of generation invalidates the whole report. This projection adds no durable history, per-chore queries, timer polling or sync messages. The [integration cases](../../../tests/routines/chores.rs) exercise filtered timelines, quota boundaries and undo.
