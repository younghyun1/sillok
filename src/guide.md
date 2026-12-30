# Sillok

Use Sillok for substantive work unless the project opts out. Record as you go in the encrypted Work archive. Keep credentials, recovery material, approval codes and private logs out of records and chat.

## Resume before writing

If the vault or screen is locked, Sillok 2.1 can still queue `note`, `note --stdin` and `objective add` after one unlock with the updated helper. Use full parent IDs. Keep the IDs returned by queued writes and do not resubmit them. With `--json`, a queued write returns `data.queued` set to true. Defer reads, edits and completions until unlock.

Run `sillok status` from the repository unless the session hook already supplied its status. Check the context, open objectives and recent work. Use `sillok tree ID` for the hierarchy and `sillok show ID` for a record, its children and event history. For work spanning repositories, check `sillok status --all`.

Reuse a matching objective across turns, days and worktrees. Start one only for a new outcome. Single writes print the affected ID by default. Keep that ID for later commands and stop if a write fails.

```bash
obj=$(sillok objective add "Make interrupted imports resumable" --tags storage) &&
task=$(sillok note "Handle a restart during import" --parent "$obj" --status active)
```

## Keep the tree useful

- Give each record a short, distinct title that reads well in a tree. Put the reason, evidence and any remaining blocker in `--body`. Explain unfamiliar identifiers. Avoid copying a transcript or recording every command.
- Use `--parent` to attach work to the narrowest relevant objective or task. A new `note` defaults to `completed`. For planned or unfinished work use `open`, `active` or `blocked`. Update an existing task by ID when its state changes.
- Record each completed unit promptly and before ending any turn that changed files or systems. If a hook reports a missing entry, record the change. Skip updates for turns with no substantive work.
- When you revise a claim or the user points out an error, add a child note tagged `correction` explaining what changed and why. Amend or retract the inaccurate record.
- Check outstanding children before closing an objective. Leave it open while its scope is unfinished. Complete it once the outcome is verified.

```bash
sillok amend "$task" --status completed --body "Resume from the last committed row. Restart tests passed."
sillok note "Verified imports with duplicate rows" --parent "$obj" --tags tests
```

The multiline body is the JSON field `note`. On amendment or completion, `--note` and `--body` replace it. Omit both to preserve it. Use `amend ID --clear-body` to remove it. `amend ID --tags` replaces all tags.

Use `sillok move ID --parent PARENT` or `--top` to fix placement. `sillok retract ID --reason "Duplicate entry"` hides a record while retaining history. Undo with `sillok restore ID`. Never run `sillok reset --yes` unless the user explicitly asks to erase the chronicle.

For related tasks finished together, `note --stdin` accepts one JSON object per line in a single transaction. Flags supply omitted fields.

```bash
printf '%s\n' '{"text":"Checked empty input"}' '{"text":"Checked truncated input"}' | sillok note --stdin --parent "$obj" --tags tests
sillok tree "$obj"
```

Once the tree and verification results confirm the work is complete, close the objective.

```bash
sillok objective complete "$obj"
```

## Read and verify

```bash
sillok day --date 2026-09-29                 # activity that day, including edits to older records
sillok query --date 2026-09-29 --tag tests   # records created that day
sillok query --text import --open --limit 20
sillok query --body "committed row" --page-size 32
sillok objective list --all --page-size 32   # includes completed objectives
```

- For `day`, `query` and `objective list`, use `--page-size 1..128` without `--limit`. Repeat the command with the same filters and `--cursor` set to `page.next_cursor` until null.
- Use `--tz` or `SILLOK_TZ` for local dates and `--at` to backfill. Include an offset for ambiguous times. Preserve `SILLOK_SESSION` and `SILLOK_ACTOR` when supplied.
- Reads default to compact JSON. Use `--full` for work context, `--json` for the envelope (results under `data`) and `--human` for display. If a write's outcome is uncertain, inspect recent records before retrying.

## Access and sync

Read the JSON `error` on stderr. For `ambiguous_id`, use the full ID. For unfamiliar options, check `sillok --version` and the subcommand's `--help`.

- `screen_locked` requires the user to unlock the desktop. For `vault_locked`, have the owner unlock Sillok locally or use `sillok vault unlock --keychain` on an authorized, already trusted device.
- For `enrollment_required`, check the store path and `sillok vault inspect`. Distinguish a new profile (`vault create`), a legacy store (`vault upgrade`) and an interrupted upgrade (`vault resume`). Leave the password and offline recovery kit with the owner.
- When joining an existing archive, keep its destination empty until linked. Sign-in alone grants no archive history. Verify the new device fingerprint independently and accept each invitation into the matching Work or Personal slot. Check History if Today is empty.
- A successful write confirms local storage. The unlocked helper syncs queued encrypted changes automatically when connected. Git backup runs separately. Reserve `sillok sync` for legacy plaintext stores.

For a local delivery summary without device identifiers, use the following with `jq`.

```bash
printf '%s\n' '{"request":"connections"}' | sillok vault request |
  jq -e 'select(.reply == "connections") | .payload | {signed_in, online, error, archives: [.archives[] | {queued, acknowledged, applied, devices, error}]}'
```

`queued` counts pending changes. Compare `applied` with `devices` to see how many devices reached the `acknowledged` position. To verify a specific device, check for the same record there.
