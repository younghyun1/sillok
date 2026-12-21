# Sillok

Sillok is the user's chronicle of agent work: objectives, the tasks done under them, and what happened each day. Record as you go; the chronicle, not chat history, survives sessions, context compaction, and machines.

## Session start

```bash
sillok status    # open objectives and recent work for this repository, across its worktrees and clones
```

Skip the command when the session already opened with a Sillok status block; the session hook ran it. Resume the open objective that fits the task (`sillok show <id>` gives its history), or start one. Writes print only the affected id:

```bash
obj=$(sillok objective add "Ship the storage refactor" --tags rust)
```

The CLI uses the Work archive. If a command returns `vault_locked`, unlock the existing profile through Sillok or `sillok vault unlock`. For `enrollment_required`, inspect the store with `sillok vault inspect`. New installations use `vault create` and previous installations use `vault upgrade`. The owner must control the password and offline recovery kit. Never send a password or recovery material in a command argument, record, or conversation.

## While working

```bash
sillok note "Split reducer from indexing" --parent "$obj" --tags rust   # finished work
sillok note "Tracing the flaky sync test" --parent "$obj" --status active   # in flight: open, active, or blocked
sillok amend <id> --status completed --note "Root cause: clock skew"   # also --text, --tags, --purpose
sillok move <id> --parent <other>   # or --top
sillok retract <id> --reason "Recorded under the wrong objective"   # hides it; `restore <id>` undoes
sillok objective complete "$obj" --note "What shipped and what remains"
```

Several tasks at once go through stdin, one JSON object per line, all or nothing; the flags are defaults for lines that omit a field:

```bash
printf '%s\n' '{"text":"Fixed the parser"}' '{"text":"Benchmarks pending","status":"active"}' | sillok note --stdin --parent "$obj"
```

- Record each unit of work when it finishes, and before ending any turn that changed files or systems; do not batch across turns. If a hook sends the turn back asking for a record, write it, or finish when nothing substantive happened.
- Record corrections: when you revise an earlier claim or the user says you were wrong, add a note tagged `correction` under the affected objective, and fix the wrong record with `amend` or `retract`.
- Close what you open: complete an objective when its scope is done, and move `active` tasks to `completed` or `blocked`. Objectives span days; never re-create one per day.
- Keep text factual and self-contained: what changed and why, with identifiers glossed. Never record secrets, tokens, or credentials.

## Reading

```bash
sillok day [--date YYYY-MM-DD]   # every record touched that day, as a tree with per-record activity
sillok show <id>                 # record, children, full event history
sillok tree <id>                 # record and its descendants
sillok objective list            # newest open objectives everywhere; --all adds completed, --limit N
sillok query --body "details" --page-size 32   # resume with --cursor and page.next_cursor, keeping the same filters
sillok query --text sync --open --limit 20   # also --since, --from/--to, --date, --tag, --kind, --status, --context
```

Use `--body` on `note`, `objective add` or `amend` for multiline text. The JSON field is still `note`. Omit it on completion to keep it. Passing `--note` or `--body` replaces it. Use `amend ID --clear-body` to clear it. For `query`, `day` and `objective list`, `--page-size 1..128` enables cursors. Stop when `page.next_cursor` is null.

Reads print one line of compact JSON without empty fields. `--full` adds the work context (directory, Git state, session), `--json` the `{ok, command, data, warnings}` envelope, and `--human` text for people.

## Rules

- Errors are JSON on stderr, `{"error":"code","message":"..."}`, with exit code 1, or 2 for usage errors. Branch on `error`, not the message.
- An id can be shortened to a prefix of at least eight hex digits that names one record; `ambiguous_id` means use more.
- `retracted` is set only by `retract`; `note` and `amend` reject it.
- Backfill with `--at 2026-09-29T16:45:00`; naive times use `--tz` or `SILLOK_TZ`, else the system zone.
- `SILLOK_SESSION` labels events with the agent session and `SILLOK_ACTOR` names the writer; set them when the harness exposes them.
- Parallel agents are safe: commands wait for each other instead of failing.
- The unlocked helper queues sealed changes and syncs them automatically when connected. `sillok sync` is confined to the explicit older plaintext workflow. Never enroll a vault in the old Git destination.
- Never run `sillok reset --yes` unless the user explicitly asks to erase the chronicle.
- A project instruction that opts out of Sillok overrides this guide.
- Check `sillok --version` when a command or option is unknown.

`sillok guide` prints this text from the installed binary, and `sillok skill install` installs it as an agent skill.
