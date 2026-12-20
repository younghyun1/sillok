# Structured diagnostics

Sillok uses [one native tracing subscriber](../../../crates/logging/src/lib.rs). Each line is a complete JSON object. `timestamp` is the UTC time at capture, `component` names the process, `level` and `target` identify the call site, and `thread_id` is a process-local integer. Only the current first-party span name and ID are emitted. Event fields are top-level JSON values. A database audit entry or durable operation receipt must survive restart. The diagnostic stream is lossy and cannot substitute for either.

| Process | Destination | Queue | Lifetime |
| --- | --- | ---: | --- |
| Relay `serve` | stdout | 256 | Through graceful server shutdown |
| Relay administration | stderr | 0 | Synchronous. Bootstrap secrets and restore data use stdout exclusively. |
| Desktop | stderr | 64 | Through the application event loop |
| Helper | Private memory | 64 | Unlocked helper process. Inherited stdout is reserved for readiness. |
| Android and iOS core | Private memory | 32 | Native process. Sealing discards history. |
| CLI | stderr | 0 | Lazy initialization. No logging thread. |
| Disposable verification lab | stderr | 0 | Synchronous. Synthetic fixture errors can include their cause chains. |

## Configuration

Use `SILLOK_LOG=sillok=info,warn` for normal operation, `SILLOK_LOG=sillok_relay::routes::observe=debug,warn` for request timings in development and `SILLOK_LOG=off` to avoid starting a writer. The lab defaults to `warn`. The filter accepts comma-separated target prefixes and levels. Empty, invalid or over-2,048-byte directives select defaults. There is no expression matching over field values. Production builds cap generated events at info. The Compose relay passes the filter through and limits local logs to three 10 MB files. On systemd set the variable in the service environment file.

The relay measures time until a response is ready. This excludes the lifetime of an open SSE stream. A server error or at least 500 ms of handler work yields a warning. Other requests log at debug. The method is a fixed enumeration, the route is the Axum template or `fallback`, and durations are integer microseconds. A server error can include a stable category, public code and retryability. Raw driver errors stay out of the response and diagnostic stream.

## Privacy

Use a static event message and typed, bounded fields. [The field visitor](../../../crates/logging/src/fields.rs) checks its allowlist before invoking a formatter. Only first-party targets supply fields. For dependency events the subscriber keeps call-site metadata and discards even the message. A field name cannot make arbitrary text safe. Review every new call site, especially `message`, `kind`, `code` and `route`. Never interpolate task content, identifiers, credentials, tokens, keys, paths, request or response data, raw URLs, SQL or exception text. The separately selected lab component permits error chains only on its own targets. Run it on disposable fixtures.

After unlocking, open Settings and choose **Show helper diagnostics** on desktop, or **Show events** on mobile. Desktop command equivalents are below.

```console
sillok vault diagnostics
sillok --json vault diagnostics
sillok vault diagnostics --clear
```

Helper diagnostics use the same authenticated local channel as task operations. They are unavailable in standalone mode. The native ring holds at most 32 recent lines, parsed only on explicit request. Clearing advances a generation fence, so older queued messages cannot repopulate it. This also clears the helper's reminder issues. Counters cover the lifetime of the writer. A cleared ring does not remove existing logs in an operator's terminal or container runtime.

## Bounds and failure behavior

Each active writer parks on a bounded channel. Producers borrow preallocated packets, capture at most 12 fields and 512 bytes of text, and submit without waiting for storage. A soft reserve leaves the last eighth of the pool for warnings and errors. A burst is encoded in FIFO order into at most 32 KiB, with at most 32 events per batch. Each complete line is limited to 4 KiB including its newline. There is no periodic wakeup or waiting for a batch to fill. A short command encodes inline to avoid thread setup and teardown.

- `accepted` counts captured records admitted for processing. `written` and `batches` count successful submissions. A snapshot can race a producer or consumer.
- `dropped_full` covers overload and reserved headroom. `dropped_size` covers oversized or invalid events. A record that exceeds a limit never produces truncated JSON.
- `write_failures` counts failed sink submissions. `failed` counts records whose delivery could not be confirmed. A failed partial OS write can leave a partial line in the destination. The writer never replays a possibly published prefix. When pressure subsides it can include a cumulative loss warning in the next successful batch.
- Shutdown closes admission by dropping the last strong sender. Producers already holding a slot can finish. The owning process waits up to 500 ms for drain, then abandons a stalled writer. Process termination, power loss or a blocked sink can lose diagnostics. Vault commits and notification cancellation do not await this flush.

## Verification

`cargo test --locked -p sillok-logging` exercises typed fields, nested spans, dependency filtering, a formatter that detects accidental disclosure, saturation, history fences, bounded shutdown and write failure. Run `cargo test --locked -p sillok-logging --lib -- --ignored --nocapture` for the manual timing comparison. It emits 64 bursts of 192 events with direct JSON encoding, a background writer and a simulated slow sink. The process lab additionally unlocks a synthetic profile, exercises the populated GUI and verifies that the CLI can read and clear diagnostics without corrupting its stdout protocol.
