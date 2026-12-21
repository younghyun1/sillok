# Development measurements

These are machine-specific observations on 20 December 2026, with debug assertions enabled. They guide configuration and regression checks. They cannot establish shipping performance on other machines. Favor response time while keeping memory growth bounded. Never trade away full synchronization, authorization, validation or cryptographic strength for a faster result.

## Environment and method

CachyOS Linux 7.3.9, Ryzen 7 9800X3D, eight logical CPUs online, about 60 GiB RAM, zram swap, NVMe and Btrfs. The CPU governor reported `powersave` and `balance_performance`. The desktop ran with Tiny Skia on an isolated 1560 × 1030 Xvfb display and private session bus. The test machine also handled ordinary development work. No battery discharge reading was available. A virtual display cannot establish physical frame presentation, compositor cost or energy use.

Use the [lab](../../../crates/lab/src/main.rs) with a local PostgreSQL installation, a non-root account and a writable disk-backed directory. The [native probes](../../../crates/lab/src/process_ui.rs) require the binaries from the same build together. On Linux, the [cold executable check](../../../crates/lab/src/process_cold.rs) also uses `fincore` from util-linux. Run process tests in an unlocked graphical session with its bus. Do not point any command at real user data.

```sh
export CARGO_TARGET_DIR="$PWD/target/dev-measure"
export CARGO_PROFILE_DEV_OPT_LEVEL=1
# Reproduce the portable CPU baseline of the original measurements.
export CARGO_ENCODED_RUSTFLAGS="" HOST_CFLAGS="" HOST_CXXFLAGS=""
cargo build --locked -p sillok -p sillok-lab -p sillok-helper -p sillok-desktop --no-default-features --features sillok-helper/default,sillok-desktop/software,sillok-desktop/jemalloc,sillok-desktop/probe
lab="$CARGO_TARGET_DIR/debug/sillok-lab"
mkdir -p target/bench
"$lab" local --events 12500 --parent "$PWD/target/bench" --samples 100 --opens 30 --interactions 1800
"$lab" process --desktop --parent "$PWD/target/bench" --launches 100 --cold-images 30 --turns 1000 --idle 300
```

This run used Rust nightly 1.103.0 (`1e69bab43`) with `rust-src`. [Nearest-rank quantiles](../../../crates/lab/src/metrics.rs) use raw microseconds, with p95 from 20 or more samples and p99 from 100 or more. The tables use milliseconds unless labeled otherwise. `local` removes its private fixture and plaintext rollback copy on completion. Reserve several GiB of working space for the largest workload. Stop other CPU or disk-intensive work for controlled comparisons.

## Encrypted local store

The [fixture](../../../crates/lab/src/local.rs) imports a plaintext store, opens its encrypted replacement, creates 50 archives, 1,000 schedules and a queued backlog, then measures repeated queries and writes. The table reports p95 for 100 reads, 30 trusted reopens including Today, and 1,800 edits of one item in the smaller profiles or 1,000 edits at one million events. The year figure includes all pages. Migration is one elapsed observation per size, excluding fixture construction. It uses a portable lab password cost.

| Original events | Migration, seconds | Reopen + Today | Today | Day history | Unicode search | Rare search | Year | Durable edit |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 12,500 | 1.985 | 4.702 | 2.792 | 0.232 | 0.527 | 0.374 | 74.029 | 7.000 |
| 100,000 | 14.964 | 4.828 | 2.823 | 0.237 | 0.541 | 0.659 | 74.194 | 7.532 |
| 1,000,000 | 155.003 | 4.760 | 2.868 | 0.237 | 0.551 | 0.852 | 75.905 | 7.854 |

The one-million-event database measured 3,418,468,352 bytes after the run. The largest observed durable write there was 26.603 ms. The 100,000-event run included a 36.806 ms write. The lab process after conversion used 83,740 KiB private memory at one million events, compared with 24,164 KiB at 12,500. The import process retains allocator and fixture state. Use a fresh helper process to measure normal idle cost.

A [checkpoint comparison](sqlite-store.md#profile-ownership) kept `synchronous=FULL`. The same 12,500-event workload with 1,800 edits yielded p95 11.545 ms at 1,000 pages, 7.615 and 7.796 ms at 2,048 pages, and 7.000 ms at 3,072 pages. At 100,000 events, changing from 1,000 to 3,072 pages reduced write p95 from 11.485 to 7.532 ms. Post-edit Today p95 was 3.289 and 3.296 ms. The WAL just before close grew from 5,412 to 13,312 KiB. Closing can cost more after a long burst. A 500-edit syscall trace on the same filesystem showed ordinary `fsync` calls taking about 5 ms each.

## CLI and window

The [paired CLI trial](../../../crates/lab/src/process_cli.rs) alternates the executable that goes first on matched 12,500-event profiles. Add `--previous /absolute/path/to/v1.2.0/sillok --samples 100` to `process` to run the comparison. Use identical compiler and profile settings in separate build directories. The lab checks the preceding executable's version before seeding anything. Below are p95 values for two runs of 100 invocations per command per executable.

| Request | 1.2.0 plaintext | 2.0 helper already unlocked |
| --- | ---: | ---: |
| `status --all` | 1.658 / 1.654 | 1.659 / 1.604 |
| `day --date 2026-12-19` | 14.464 / 14.704 | 8.367 / 8.651 |
| `query --tag rare --limit 32` | 1.970 / 1.776 | 1.769 / 1.751 |
| `note` | 27.400 / 30.277 | 10.191 / 10.488 |

Unlocking has a separate cost. With the lab's 64 MiB, three-pass Argon2id profile, three standalone `status` invocations per run had medians of 56.030 and 60.579 ms. Desktop setup starts at 256 MiB, three passes and calibrates to as many as six. A separate 30-sample standalone run with six passes on this machine had p95 of about 526 ms. Expensive derivation belongs at unlock, away from ordinary actions.

The [desktop probe](../../../crates/desktop/src/app/probe.rs) emits its first marker when it has a session, settings and actual Today rows, with no pending load, mutation or error. The parent measures spawn through receipt of that marker. Then a separate window makes 1,000 programmatic transitions over five panes. These measure submission of new views. Input hardware, display scanout and animation frame pacing have separate costs.

| Original events | Warm launch p50 / p95, 100 | Executable cold p50 / p95, 30 | Navigation p95 / p99 | Helper / desktop private KiB after 300 s |
| ---: | ---: | ---: | ---: | ---: |
| 12,500 | 63.161 / 70.748 | 73.516 / 86.223 | 16.110 / 16.161 | 27,560 / 35,460 |
| 100,000 | 61.755 / 78.991 | 68.938 / 74.659 | 16.219 / 16.285 | 27,692 / 35,792 |
| 1,000,000 | 61.701 / 78.739 | 69.135 / 75.669 | 16.165 / 16.211 | 27,952 / 35,576 |

For each executable-cold start the probe requests [eviction](https://man7.org/linux/man-pages/man2/posix_fadvise.2.html) of a private copy and checks [residency](https://man7.org/linux/man-pages/man1/fincore.1.html) before and after. All 30 trials at each scale went from zero pages to 7,511. The warm and executable-cold intervals overlap. Compare the distributions and sample counts before interpreting small differences. The helper stays unlocked. Fonts, shared libraries, disk controller caches and the database can stay warm. A machine boot and a user password unlock are different scenarios.

The 12,500 and one-million-event traces each reported 996 hits and five misses with 506 KiB peak view-cache use. In both runs the helper consumed no additional sampled process CPU ticks during the five idle minutes. The desktop used no additional ticks in the first run and one tick in the latter. Both processes had zero proportional swap in each run. [Linux memory counters](../../../crates/lab/src/resources.rs) separate private clean and dirty RSS, anonymous pages and proportional swap. A swapped process can look small without returning all of its memory. Voluntary switch totals can decrease when threads exit. Use Tokio resume counters for transport comparisons.

## Native client comparison

The following comparisons use the repository's host CPU settings and debug assertions. They compare the [original desktop build](https://github.com/younghyun1/sillok/commit/b8e46afaf1f3b90f096b1a8e4dbf5fdd3f7f1502) with the [updated client and relay](https://github.com/younghyun1/sillok/commit/7f61c25eec4c6649a3d4cfcec34fd4b5eda59bce). The preceding portable figures describe a different build. Use a fresh shell and separate target directories for the two revisions. Keep the nightly toolchain, disk and background load the same.

```sh
export CARGO_TARGET_DIR="$PWD/target/native-measure"
export CARGO_PROFILE_DEV_OPT_LEVEL=1 CARGO_PROFILE_TEST_OPT_LEVEL=1
export CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0 CARGO_INCREMENTAL=0
cargo build --locked -p sillok-lab
lab="$CARGO_TARGET_DIR/debug/sillok-lab"
mkdir -p "$CARGO_TARGET_DIR/fixtures"
"$lab" local --events 12500 --parent "$CARGO_TARGET_DIR/fixtures" --samples 100 --opens 12 --interactions 500
cargo test --locked -p sillok --lib local::frame_cost::authenticated_calls -- --ignored --exact --nocapture
cargo test --locked -p sillok --test sharing replica::schedule::directory_cost_per_hint -- --ignored --exact --nocapture
cargo test --locked -p sillok-lab overlap::independent_archives_finish_while_the_first_is_locked -- --ignored --exact
```

### Reporting and local writes

Two pairs ran in opposite order with 12,500 original events, 50 archives, 1,000 schedules and 12,563 queued operations. Each annual query traversed every page. Durability, the encrypted store and the number of requested records stayed fixed.

| Operation | Original median A / B, ms | Current median A / B, ms | Original p95 A / B, ms | Current p95 A / B, ms |
| --- | ---: | ---: | ---: | ---: |
| Today | 1.996 / 1.935 | 1.916 / 1.905 | 2.099 / 2.024 | 2.264 / 2.012 |
| Full year | 67.310 / 66.763 | 24.338 / 24.308 | 67.766 / 67.115 | 27.254 / 24.508 |
| Durable edit | 5.743 / 5.700 | 5.774 / 5.697 | 6.741 / 6.416 | 6.713 / 6.217 |

[Calendar expansion](../../../crates/core/src/schedule/clock.rs) retains one unambiguous offset interval per rule, stopping at the earlier local boundary of a transition. Folds, gaps and skipped days still go through Jiff. Moved occurrences use the same resolver. [Reports](../../../src/vault/samples.rs) borrow the slot and winning action, leaving full action tokens to the agenda. In a separate alternating comparison, the calendar change alone produced 30.5 to 31.0 ms annual medians, and borrowing brought them to 24.1 to 24.2 ms. Today and durable writes showed no consistent tail improvement.

### Authenticated local sockets

The [Unix socket probe](../../../src/local/frame_cost.rs) repeats fresh handshakes and single-use encrypted request and reply frames on a socket pair. It excludes process launch, socket creation, SQL and display work. Use the same probe source on the baseline. Each variant ran six times in alternating order. Each run discarded 50 warm-ups per operation and timed 10,000 profile stamps and 500 full-year report replies. Values are medians of the six corresponding run statistics.

| Framing | Stamp p50 / p95, µs | Year reply p50 / p95, µs | Small transcript sends / receives |
| --- | ---: | ---: | ---: |
| Original | 8.992 / 12.113 | 324.509 / 379.623 | 9 / 9 |
| Coalesced writes | 8.607 / 10.335 | 314.405 / 371.538 | 5 / 7 |
| Coalesced writes and bounded reads | 7.975 / 9.874 | 308.443 / 371.052 | 5 / 5 |

Linux `strace -f -c` counted `sendto` and `recvfrom` on the [short complete transcript](../../../src/local/frame_tests.rs) separately from timing. Short reads can require additional calls. The 512-byte read buffer handles both header and body for common commands. A larger message copies at most 508 bytes of ciphertext into one size-checked allocation. The reader wipes the mutable payload slice on success and on error. Bootstrap pipes consume exactly one frame. JSON and the authenticated local protocol remain compatible across helper upgrades.

### Reconciliation

The [directory probe](../../../tests/replica/schedule.rs) alternates both approaches against one unlocked SQLCipher database, with one changed head in every iteration. It times 100 comparisons per size after two warm-ups, excluding writer handoff, cryptography and network traffic. The original path models the separate per-archive pin, forwarding, outbox and error queries.

| Archives | Per-archive median A / B, µs | Batched median A / B, µs |
| ---: | ---: | ---: |
| 1 | 11.662 / 9.388 | 5.661 / 4.629 |
| 16 | 489.245 / 485.277 | 17.403 / 17.593 |
| 64 | 2,035.016 / 2,022.442 | 67.648 / 69.101 |

The [replica](../../../crates/replica/src/rounds.rs) overlaps up to four independent transfers on the borrowed session. Membership changes and recovery impose ordering barriers. The [PostgreSQL test](../../../crates/lab/src/overlap.rs) queues an edit in each of nine archives and locks the first stream. The other eight must receive durable upload receipts while that lock remains held. After release, all nine local cursors and remote acknowledgements must agree at position one.

## Relay and page caches

The [repository drill](../../../crates/lab/src/repositories.rs) uses an authenticated connection to a disposable PostgreSQL-backed HTTPS relay. Valkey runs over a private Unix socket. Run `"$lab" repositories --storage memory --samples 100` for each policy. Repeat with `--json-transfers` on the current client. The baseline always uses JSON. The second pass reversed the trial order. Each cell gives the two run statistics in milliseconds for warm 128-event pages.

| [Page store](repositories.md) | Original JSON p50 A / B | Current JSON p50 A / B | Negotiated binary p50 A / B | Negotiated binary p95 A / B |
| --- | ---: | ---: | ---: | ---: |
| `postgres` | 3.021 / 2.930 | 2.904 / 2.936 | 2.113 / 2.172 | 2.284 / 2.391 |
| `memory` | 1.250 / 1.280 | 1.244 / 1.394 | 0.892 / 0.841 | 1.094 / 1.104 |
| `valkey` | 1.874 / 1.857 | 1.852 / 1.995 | 1.167 / 1.206 | 1.337 / 1.368 |
| `tiered` | 1.309 / 1.204 | 1.287 / 1.239 | 0.825 / 0.895 | 0.941 / 1.041 |

The [negotiated encoding](protocol.md#negotiated-sealed-transfers) reduced a 128-event page from about 168,100 to 87,400 bytes and its upload from about 163,600 to 87,100 bytes. A one-event page fell from about 7,830 to 5,413 bytes. For small pages, authorization and scheduling can dominate latency. One-event p95 varied in both directions. Canonical signature inputs, storage records, Git synchronization and browser requests retain their original formats.

Each run performed one cold and 100 warm reads for 1, 32 and 128 events. PostgreSQL alone loaded all 303 pages. The other policies each loaded three pages and served 300 hits, with authorization checked on every request. All 24 trials passed, including lost-response replay and logout. Eight additional runs at `--samples 400` covered 9,600 warm reads across both current encodings and all four stores without throttling. The [verification drills](repositories.md#verification) deliberately interrupt Valkey after timed reads to check authorized fallback and refill. A preliminary Valkey trial had returned HTTP 429 before the [request budgets](protocol.md) were separated. The response did not identify the exhausted counter. These local runs cannot establish production capacity or a wide-area latency guarantee.

The [Linux alarm drill](../../../crates/lab/src/alarms.rs) paired the original helper with the current relay, the current helper with the original relay and both current binaries. Each pairing ran three actions over each of SSE, SSE over a Unix socket and WebTransport. All 27 actions produced matching histories, kept lock-screen content private and reached the same acknowledged position on both devices. To repeat, place each helper beside the matching lab executable for the desired relay revision. Run `sillok-lab alarms --samples 3`, then repeat separately with `--socket` and `--quic`. Each run uses its own notification buses and synthetic profiles.

## Live connections and notifications

Keep [SSE over HTTP/2](protocol.md#live-connections) as the default. Two runs reversed client order. Each included 100 observations per protocol. On Linux the [impaired path](../../../crates/lab/src/path.rs) uses a network namespace and netem on its loopback device with 50 ms one-way delay, 1% random drop per direction and seed 1709. The native tests negotiated `secp384r1MLKEM1024` and rejected a classical-only peer.

| p95, runs in both orders | HTTP/2 SSE | Quinn and WebTransport |
| --- | ---: | ---: |
| Loopback reconnect | 1.609 / 1.865 | 3.931 / 3.185 |
| Loopback upload to verified event | 4.119 / 4.471 | 4.920 / 4.392 |
| Impaired upload to hint | 203.975 / 202.526 | 104.733 / 104.670 |
| Impaired upload to verified event | 334.450 / 432.672 | 511.844 / 509.234 |
| Impaired reconnect | 503.351 / 709.915 | 1,868.367 / 1,803.783 |

QUIC delivered the small invalidation sooner on the impaired path. The verified event and reconnect took longer. In 300 idle seconds on loopback, the native SSE test processes ended at 3,028–3,044 KiB private memory with eight Tokio worker resumes each. WebTransport ended at 42,004–45,104 KiB with 40–43 resumes. These are whole test clients. Worker resumes exclude kernel activity and other threads. A Chromium pair observed zero application fetches at idle on both paths. No battery conclusion follows from those counters.

[Two helpers on private Linux notification buses](../../../crates/lab/src/alarms.rs) measured a simulated Done action through the peer's close request at 100 ms RTT with no added drops. All 100 histories matched per transport. For SSE, p95 was 328.801 ms and p99 was 558.810 ms. For QUIC they were 325.415 and 336.768 ms. Snooze deadline to local submission p95 was 3.025 and 1.531 ms respectively. A private bus measures request delivery. Real display, audio, permissions, a sleeping device and a suspended phone need their own trials.

```sh
"$lab" measure --samples 100 --idle 300
"$lab" measure --samples 100 --idle 300 --reverse
"$lab" measure --samples 100 --idle 0 --rtt-ms 100 --loss-per-mille 10
"$lab" measure --samples 100 --idle 0 --rtt-ms 100 --loss-per-mille 10 --reverse
"$lab" alarms --samples 100 --rtt-ms 100
"$lab" alarms --samples 100 --rtt-ms 100 --quic
"$lab" blocked
"$lab" handoff
```

## Browser

The [offline reload test](../../../platform/web/tests/offline.ts) waits until the saved item accepts an action. The reload number includes automated password entry. The second timer starts at Unlock. The service worker reported 1,654,418 bytes of cached static responses by encoded content length, including 1,331,303 bytes for WASM. These sizes exclude personal IndexedDB data.

| Engine, 30 reloads | Reload median | Reload p95 | Unlock p95 |
| --- | ---: | ---: | ---: |
| Chromium | 249 | 259 | 185 |
| Firefox | 332 | 349 | 220 |
| WebKit | 282 | 284 | 202 |

Use `SILLOK_SAMPLES=30` for the [Playwright scenario](../../../platform/web/tests/vault.spec.ts) after staging web assets. WebKit used the compatible local test endpoint. Chromium and Firefox used the strict relay. The test exercises a browser engine and a small saved profile on Linux. Repeat on physical mobile devices, installed browsers and the actual deployment origin.

### Opening a large archive

The [paired import test](../../../platform/web/tests/archive.spec.ts) runs a disposable PostgreSQL relay, a native sender and a browser. Build `sillok-lab` and stage the web and sign-in bundles in `platform/web/dist` first. Run this from the repository root with the Playwright browsers installed. Optionally set `SILLOK_PREVIOUS_WEB` to the absolute directory of the previous web release. With that setting the test signs in on the older build and accepts both pending invitations after upgrading the same vault. Set `SILLOK_REVERSED=1` with an older release that supports the single approval field to accept the invitations in reversed slots before upgrading. The test requires the old client to pause at zero, then verifies that the same browser identity can apply every change. The current fixture migrates a nested 1.x history and adds recent 2.0 edits. It checks the first and last pages in List, including after encrypted export and restore.

```sh
export SILLOK_ARCHIVE_LAB="$PWD/target/debug/sillok-lab"
export SILLOK_ARCHIVE_ROWS=14737
cd platform/web
npm run browser
```

With a 14,737-item Work fixture, the old signed-in profile retained its device identity. Chromium, Firefox and WebKit each stored a roughly 149 MiB SQLite image as encrypted blocks and acknowledged the final cursor. The checks cover early page numbers, a direct jump to the single-item last page, reopening, encrypted export and restoration into a clean profile. The three engines ran concurrently on a Linux workstation with a loopback TLS listener and compatible transport enabled for testing. These single runs exclude fixture generation from the sync time.

| Browser | Accept Work through final receipt | Unlock through visible History control | Encrypted export |
| --- | ---: | ---: | ---: |
| Chromium | 32.84 s | 3.34 s | 199.8 MiB |
| Firefox | 39.98 s | 3.92 s | 199.8 MiB |
| WebKit | 38.04 s | 3.87 s | 199.8 MiB |

The timing test blocks service workers to select the starting build deterministically. The offline reload test above checks the worker separately. For a regression check, compare measurements at the same row count and concurrency. Browser storage quota, hardware and relay distance affect the result.
