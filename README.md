<img src="assets/brand/sillok-128.png" width="76" height="76" alt="">

# Sillok

Sillok combines a daily task list, recurring reminders and a work journal. Today opens beside a timeline of planned and actual activity. Keep Personal, Work and shared lists in separate archives, then use categories and saved views to read them together. The name comes from the Joseon *sillok*, chronicles that recorded what happened, when and why.

[**Sillok 2.0.0**](https://github.com/younghyun1/sillok/releases/tag/v2.0.0) is a source release. Start with a copy of your data. The [security and recovery paths](docs/architecture/be/security.md) still need independent review. Desktop targets Linux, macOS and Windows. Android 17, iOS and the browser are available as previews. See the [verification record](docs/planning/v2-release.md) for platform coverage, signing and remaining checks. Before upgrading from 1.2.0, [read the migration notes](#upgrading-from-120).

## Start a small routine

Press Ctrl+Shift+N or Cmd+Shift+N on desktop, or choose **Add chore** in Insights. Name one small action and when it fits, such as “Read a page after breakfast”. Pick the days and times, review the next week and choose whether reminders should ring. In Today, use Done for one occurrence or Skip to leave that time out.

Ordinary reminders show the task title and request the system notification sound. **Always hide details** keeps a reminder generic. Notes stay in the vault. OS notification history can retain titles, so check system preview settings on shared devices. Focus modes, channel settings and volume still apply. Strong alarms remain optional. An open, visible web tab can chime when the browser allows audio.

Open **Insights → Chore check-ins** to see which days went by without a check-in. Choose a row to see every day in the range. A cross marks a gap, a half circle means partial and a hollow circle means there is still time today. Rest days, pauses and skips stay separate. **Last gap** opens the actual timeline for review. **Open today** lets you resume without filling in yesterday.

![Sillok showing two weeks of check-ins for five chores, with gaps marked by crosses](docs/design/fe/check-ins-linux.png)

[Try six weeks of example check-ins](docs/design/fe/README.md#try-the-calendar-with-example-data) without waiting for your own history to accumulate. See the [calendar for one chore](docs/design/fe/chore-linux.png) or [the four-week view on a phone](docs/design/fe/chore-web-phone.png).

## Start at login and unlock once a day

On Linux, macOS and packaged Windows, the default profile requests **Open Sillok at sign-in** once. You can turn it off in Settings or in the system login items. Approve any required system prompt. Custom profiles do not register.

Leave **Stay unlocked for 24 hours** on when entering your local vault password on a personal device. Reopening, signing back into the OS or restarting continues the same window. Anyone using that OS account can access the vault during the window. Turn the option off on a shared device. **Lock Vault** ends the session immediately. Old device keys require one new password unlock after upgrading.

When the window ends, desktop sync and reminders pause until you unlock. A running desktop helper returns you to the password screen, even if you closed the window. Android restores eligible background work at boot. iOS checks access when the system wakes the app. The browser uses the same 24-hour default on a trusted profile and also offers shorter durations. Mobile and browser prompts appear in the app.

## Try the desktop

Use a checkout of the `v2.0.0` tag or extract the [source archive](https://github.com/younghyun1/sillok/releases/download/v2.0.0/sillok-2.0.0-source.tar.gz). [Rust nightly](rust-toolchain.toml) and `rust-src` are required. Install a native C/C++ toolchain, CMake, Perl, Make and your platform's development libraries. Linux needs pkg-config. The macOS application uses Xcode. Windows packaging uses the Windows SDK.

### Build for this machine

Run these commands from the workspace root. Keep the CLI, desktop, helper and updater together in `target/release/`.

```sh
cargo build --release
./target/release/sillok-desktop
```

The [release profile](Cargo.toml) uses optimization level 3, full Rust LTO, one codegen unit per crate and stripped symbols. [Local desktop builds](.cargo/config.toml) tune Rust and the rebuilt standard library for the build CPU. The desktop includes both renderers and the helper includes QUIC support. Use `cargo build --release -p sillok` for the CLI alone.

### Package a portable preview

```bash
cargo run --locked -p sillok-pack -- desktop
```

The [packager](crates/pack/src/desktop.rs) stages development files below `target/desktop`. On Arch Linux and CachyOS, `--pacman 1` produces an [unsigned preview package](docs/architecture/be/software-updates.md#arch-linux-and-cachyos-previews). The [Windows package](docs/architecture/be/software-updates.md#windows-previews) supports native SDK packaging and x64 cross-staging with `--windows-gnu`. The default renderer uses Tiny Skia. Append `--gpu` to include wgpu. On Linux, use a new private path to explore the desktop without opening the default profile.

```bash
umask 077
export PATH="$PWD/target/desktop/linux/bin:$PATH"
trial=$(mktemp -d)
export SILLOK_STORE="$trial/tasks.db"
sillok vault inspect
sillok-desktop
```

Create the vault, choose a password of at least 15 characters and record the recovery key offline. Temporary directories are for trials only. Press Ctrl+N or Cmd+N to add an item. Choose **Chore** to preview a schedule. Use Space on the focused row to finish it, or choose Done, Snooze or Skip for a specific time. Ctrl+Z or Cmd+Z undoes the latest eligible action during the eight-second confirmation.

Closing the window can leave the unlocked helper running for notifications, local commands and sync. **Lock vault** stops it. Without a connection to other devices, local actions still work and another device may still alert. Use reminders as a convenience. OS permissions, sleep and power settings affect delivery.

## Start from the terminal

Install the command and its matching background helper side by side. The CLI resolves the helper relative to its own executable. Keep both on the same version.

```sh
cargo install --locked sillok@2.0.0 sillok-helper@2.0.0
```

With a fresh store path, `vault create` is the alternative to desktop enrollment. Replace the kit path with a new file on protected offline storage. Keep credentials out of command arguments. Store the database and its `.keys` file together, with the recovery kit separate.

```bash
sillok vault create --kit-out /private/offline/trial.kit
sillok vault unlock
sillok vault security
sillok vault today
```

Use `sillok vault unlock --remember` to save a 24-hour session in the OS credential store. If the helper stops during that window, `sillok vault unlock --keychain` resumes the remaining time. A plain `sillok vault unlock` starts a password-only session and removes any previous saved unlock. Use `sillok vault lock` to end access early.

With the helper stopped, `sillok --standalone day` opens the vault for a single command. Use `sillok vault inspect` for local metadata without unlocking. See [profile ownership](docs/architecture/be/sqlite-store.md) and [backup and recovery](docs/architecture/be/recovery.md).

## Work from the CLI

Starting with 2.1, new profiles accept encrypted submissions while locked. For an existing profile, unlock once with the updated helper. Use `sillok note`, `sillok note --stdin` or `sillok objective add` as usual, including while the screen is locked. Compact output prints the reserved IDs and reports queueing on stderr. JSON output includes `data.queued: true`. A queued objective's full ID works as a parent immediately. Prefix lookup, reads, edits and completion require unlock.

Local applications can submit `save` through `sillok vault request` or Rust's `local::channel::submit`. Supply only new items with fresh item and mutation IDs and a null base. A locked submission returns `{"reply":"queued"}`. Unlock checks archive access and parent references, applies each batch atomically and schedules normal sync. Failed batches stay encrypted for retry. Check helper diagnostics after unlock.

The device-local inbox beside the store holds up to 1,024 submissions or 64 MiB. Queued data is outside archive backups and sync until applied. Protect the profile directory. Processes with write access can submit records and can replace the public recipient or remove files. File sizes and timing remain visible.

Ordinary journal commands use Work. A note defaults to completed. Use `--status open` for a task still to do. Objectives can span days. A day includes every record touched on that local date with its ancestors and activity. An immutable event records each edit. Moving a record to Trash preserves its history.

```bash
obj=$(sillok objective add "Prepare the exhibition" --tags studio)
task=$(sillok note "Confirm gallery times" --parent "$obj" --status open --body "Ask about Saturday access")
sillok query --open --text gallery
sillok amend "$task" --status completed --note "Confirmed for Saturday"
sillok objective complete "$obj" --note "Ready to open"
sillok tree "$obj"
sillok day
```

**Body** holds the text previously labelled Notes. Existing text appears there automatically. Use `--body` on creation or amendment, `amend ID --clear-body` to remove it, and `query --body TEXT` to search it. Completing a record keeps its body unless you pass `--note` or `--body`, which replaces it.

Use `--page-size 32` on `query`, `objective list` or `day` for a bounded read. Supply the same filters and `--cursor` with the returned `page.next_cursor` to get the next page. A null cursor ends the list. Without these switches, the commands keep their previous output.

| Command | Result |
| --- | --- |
| `status`, `status --all` | Open objectives and recent work in the current repository or across repositories |
| `objective list`, `note --stdin` | List objectives or record a batch of JSON lines |
| `move`, `amend`, `retract`, `restore` | Change a parent, edit a record, hide it with a reason or restore it |
| `show`, `tree`, `day --date YYYY-MM-DD`, `query` | Inspect a record, descendants, a local day or matching records |
| `vault state`, `vault today` | List enrolled archives or view the combined local agenda |
| `vault diagnostics`, `vault doctor` | Inspect [redacted diagnostics](docs/architecture/be/logging.md) or check the database and replay |
| `vault backup`, `vault verify-backup`, `vault restore-backup` | Make, check or restore a backup. A portable backup requires the corresponding kit |
| `guide`, `skill status`, `skill install` | Read the workflow or manage [optional local integrations](docs/architecture/be/agent-skill.md). Review which applications receive Work context before enabling hooks |

Use `sillok <command> --help` for flags. Record IDs accept a unique prefix of at least eight hex digits. Work writes print the affected ID. Reads emit compact JSON. `--full` includes work context, `--json` includes the response envelope and `--human` selects readable output. Command failures use stderr and exit code 1. Usage errors use 2.

Set the path with `--store` or `SILLOK_STORE`. The default is `sillok/sillok.db` below the platform's local data directory. Set a named time zone with `--tz` or `SILLOK_TZ`. `--at` accepts RFC 3339 or a local date and time. `SILLOK_ACTOR` and `SILLOK_SESSION` supply Work metadata. `SILLOK_OUTPUT` selects the default format. `SILLOK_SKILL_AUTOUPDATE=0` disables integration refresh.

## Upgrading from 1.2.0

1. Close older clients and stop their sync jobs. Preserve an independent offline copy of the database, SQLite journal files and sync metadata. Upgrade a copy on a private local volume.
2. Point `SILLOK_STORE` at that copy. Run `sillok vault inspect` and review the source and space estimate. Do not use `vault create` on an existing database.
3. Run `sillok vault upgrade --kit-out /private/offline/upgrade.kit` with a fresh kit path. The conversion imports Work directly and starts a separate Personal archive. It finishes locked. `sillok vault resume` continues an interrupted conversion.
4. Run `sillok --standalone vault doctor` and compare representative days, trees and searches before enabling sync. Use `sillok vault unlock` to continue. Keep 1.x binaries away from the converted profile.

**The original rollback file and older Git history remain plaintext.** Read the [upgrade and rollback procedure](docs/architecture/be/sqlite-store.md#migrating-an-earlier-installation), including 0.9 and 0.10 support, and the [pinned Git import procedure](docs/architecture/be/git-sync.md#import-outstanding-1x-work). An enrolled profile rejects legacy import, reset, repair and plaintext sync. Work export requires both `--standalone` and `export --plaintext`. An export is sensitive and omits other archives.

## Sync and service choices

No server is needed for local use. The optional [self-hosted Rust relay](docs/architecture/be/deployment.md) supports invitation-only accounts, passkeys, passwords with a second factor, device enrollment and shared lists. The owner chooses the history offered to a new member. Login and local vault unlock use different credentials.

For [manual installation](docs/architecture/be/manual-deployment.md), run `cargo run --locked -p sillok-pack -- relay --manual --web` on the build machine. The archive in `target/host` includes `bin/sillok-relay`, the offline `bin/sillok-setup` and `bin/sillok-backup` tools, PostgreSQL scripts, the web app and optional OpenRC, systemd and Valkey configuration. The server can run directly from the extracted bundle without Docker or Cargo.

A co-located helper can use [a Unix socket](docs/architecture/be/deployment.md#same-host-connections) for all native sync. Set `SILLOK_LISTEN_SOCKET` on the relay and `SILLOK_SERVICE_SOCKET` before starting the helper. Omit `SILLOK_LISTEN` to disable the network listener. The helper keeps the HTTPS identity and uses SSE over HTTP/2.

PostgreSQL stores durable service state and authorizes reads. `SILLOK_PAGE_STORE` selects how the relay reuses encrypted sync pages. Use `memory` for the default bounded in-process cache, `postgres` for uncached reads, `valkey` for an external cache or `tiered` for both caches. See [repository boundaries and settings](docs/architecture/be/repositories.md). The service uses SSE over HTTP/2 for live hints by default. QUIC and WebTransport are optional. All clients resume from committed cursors. See the [relay protocol](docs/architecture/be/protocol.md).

A private archive can use an [encrypted Git mirror](docs/architecture/be/git-sync.md). Shared writes wait in the outbox during a service outage. The old `sillok sync` command belongs to the earlier plaintext format.

[Scheduled server backups](docs/architecture/be/git-backup.md) can reuse your private repository under `encrypted/sillok-server-v1/` on `main` by default. The 15-minute job covers the whole Sillok database, including accounts and shared archives, with independent key escrow. It runs under Cronie or systemd. Retain separate device recovery kits and PostgreSQL point-in-time backups.

## Development

```bash
cargo fmt --all --check
cargo clippy --locked --workspace --all-targets --all-features -- -D warnings
cargo test --locked --workspace --features sillok-helper/quic,sillok-relay/quic,sillok-mobile/quic
```

The [development packager](crates/pack) also stages Android, iOS, WASM, and self-hosted service files. The [native client guide](docs/design/fe/mobile.md) covers Android instrumentation, host Swift tests and Xcode setup. The [verification lab](crates/lab) uses disposable profiles and databases. See [development measurements and commands](docs/architecture/be/performance.md) for local, transport and cache results. See the [interface guide and screenshots](docs/design/fe/README.md), [event contract](docs/architecture/be/event-format.md), [day views](docs/architecture/be/day-views.md), [technical notes](docs/architecture/be), [implementation plan](docs/planning/sillok-2.0.md) and [changelog](CHANGELOG.md). The Rust modules and local IPC are internal workspace interfaces.
