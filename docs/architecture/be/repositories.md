# Repositories and page caches

The relay uses typed Rust repositories. Each operation describes an application decision with its transaction boundary. A signed append locks the head, authorizes the writer, assigns consecutive positions and records the receipt atomically. A generic row update could split that invariant. Axum handlers extract the request and invoke [typed commands](../../../crates/relay/src/service/commands.rs). Each command emits its hints only after a successful commit.

| Contract | Responsibility | Allowed storage |
| --- | --- | --- |
| [Sessions](../../../crates/relay/src/repository/session.rs) and [Logins](../../../crates/relay/src/repository/auth.rs) | Resolve access, begin and consume challenges, exchange grants, rotate refresh credentials, end sessions | PostgreSQL |
| Factors | Compare authenticator versions, consume a TOTP step, replace protected credentials and spend recovery codes | PostgreSQL |
| [Directory and Memberships](../../../crates/relay/src/repository/directory.rs) | Issue invitations, list devices, make signed roster transitions, authorize admissions, recover a generation | PostgreSQL |
| [Endpoints](../../../crates/relay/src/repository/push.rs) | Store sealed subscriptions, verify consent and claim eligible provider deliveries | PostgreSQL |
| [Changes and Pages](../../../crates/relay/src/repository/changes.rs) | Commit signed uploads, authorize a range in a snapshot, fetch proofs and sealed operations in bulk, advance receipts | PostgreSQL |
| PageCache | Reuse an already encoded response under an equivalent, freshly checked grant | In-process memory, Valkey, both or neither |

The [composition root](../../../crates/relay/src/service/context.rs) owns a cheap handle to a bounded PostgreSQL pool and one cache policy. The pool stays inside the [database adapters](../../../crates/relay/src/database/postgres.rs). HTTP, push and identity code use repository methods. Static dispatch and borrowed arguments keep the interfaces independent of a runtime container. Administrative provisioning, migrations and offline restoration have separate credentials and entry points.

Native clients use [one local vault owner](../../../src/vault/profile.rs) and an encrypted SQLCipher replica. The synchronizer sends bounded jobs to that owner without holding a statement across network waits. The browser uses a worker and encrypted persistence. A relay cache does not change offline writes, mobile notification scheduling or the desktop cache policy.

## Write path

The [publication gate](../../../crates/relay/src/service/publication.rs) admits at most 16 simultaneous writes that can affect live subscribers. Admission happens after request extraction. A cryptographic operation takes one of four additional permits inside its worker. Saturation returns a retryable 429. The worker owns the transaction and notification until both finish. A client that disconnects after admission can lose the HTTP response while the database commits successfully.

Retry the original sealed batch unchanged after a lost response. A replay containing only known operations recovers their assigned positions without a second push, live hint or quota charge. A different body under an existing operation ID fails. A mixed batch signals once if it advances the head. Clients reconcile from their durable cursor after losing a channel. Server shutdown closes subscriptions, drains HTTP for up to eight seconds and allows outstanding publication workers up to five more seconds. A process crash can still prevent a hint.

Session invalidation uses the same gate. Logout and verified refresh reuse close the affected login's subscriptions. Changing authentication factors closes the account's sessions. A new stream wakes its creating device even if the stream was absent when it subscribed. Held or revoked memberships never inherit visibility from the notification.

## Read path

1. Validate the session and device. Start a repeatable-read PostgreSQL snapshot, bind the actor to row-level security and resolve the accepted membership and current stream together. Reject stale generations, future positions and requests before the granted history boundary.
2. Resolve the exact upper bound. The cache identity includes archive, physical stream, generation, membership epoch, earliest visible proof epoch, first accessible position, requested cursor, resolved head and negotiated representation. New data changes an open-ended query's key. A pinned range retains its original meaning. An empty range needs no cache.
3. Probe memory without waiting for a lock. A hit returns a shared immutable `Bytes` buffer. A direct miss loads the sizes, distinct proofs and operations in the same transaction. Encode the reply on a blocking worker after releasing the connection.
4. For Valkey, release the database connection before any cache I/O. A remote miss, malformed frame, timeout or failed authentication starts a fresh authorized snapshot. A revoked member cannot turn a miss into a read. Promote a verified hit into memory in tiered mode.
5. Keep the wire response private with `Cache-Control: no-store`. Clients independently check the cursor chain, signatures, roles and end-to-end ciphertext. Only ordinary, nonempty pages up to 512 KiB enter the caches. A larger single historical item can use the normal 2 MiB limit.

Session checks, invitations, access decisions, acknowledgements, uncommitted data and empty results bypass response caching. If PostgreSQL is unavailable the relay cannot grant access from a cache. Clients continue offline. No invalidation message is required for correctness.

## Deployment choices

Set `SILLOK_PAGE_STORE` at startup. Selecting an unsupported backend fails configuration. The relay binary built by `sillok-pack relay` includes the optional `valkey` Cargo feature. A direct Cargo build supports PostgreSQL and memory without that feature.

| Value | Use | Cost |
| --- | --- | --- |
| `postgres` | A mostly single-reader installation or an uncached comparison | Rebuild every page |
| `memory` | Default for one process | Bounded memory per process, lost on restart |
| `valkey` | Keep encrypted responses across relay restarts or use a separately managed cache | Socket round trip and authenticated encryption, extra snapshot on miss |
| `tiered` | Local hot pages backed by Valkey | Both budgets, remote fill on local miss |

`SILLOK_PAGE_MEMORY_MIB` defaults to 16 and accepts 1 through 256. Eight shards charge encoded bytes and a fixed allowance per entry. Each shard also caps entries at 256. The budget covers retained pages, not active responses, allocator overhead or database buffers. `SILLOK_PAGE_TTL_SECONDS` defaults to 120 and accepts 1 through 3600. Memory checks expiry on access without a timer. Valkey uses [SET with expiry](https://valkey.io/commands/set/) and [GETRANGE](https://valkey.io/commands/getrange/) with an extra byte to detect oversize values. The tiers have independent insertion times. TTL affects reuse and cleanup. Only current grants determine visibility.

[Valkey](../../../crates/relay/src/cache/valkey.rs) uses a dedicated ACL with `+set +getrange` restricted to `~sillok:pages:v1:*`. A keyed address maps to one of 512 slots per deployment. A collision replaces the previous response. The complete keyed tag binds the lookup to a separate XChaCha20-Poly1305 wrapping key derived for the service origin. Binary pages include their media type in the keyed tag. JSON pages retain their previous addresses across upgrades. Valkey sees the deployment prefix, slot, opaque tag, size and timing. It receives neither stream identifiers in key names nor unwrapped page metadata. Losing the cache requires no restore. Per-process admission permits at most eight cache operations. The command deadline defaults to 25 ms with `SILLOK_VALKEY_TIMEOUT_MS` in 1 through 1000. A handshake has a 250 ms deadline. A failed connection triggers a two-second cooldown and the next eligible request reconnects.

Use [the optional Compose overlay](../../../deployment/compose.valkey.yaml) for a private Unix socket, 64 MiB maximum server memory, LRU eviction, disabled snapshots, no append-only file and no TCP port. Fresh `sillok-pack configure` output includes the two credentials. For an earlier private deployment use `sillok-pack configure-valkey --directory /absolute/private/path` once. The command refuses to replace existing secrets. Mount `valkey.secret` on the relay and only `valkey.acl` on Valkey.

For a managed service, set `SILLOK_VALKEY_HOST` and optionally `SILLOK_VALKEY_PORT`, `SILLOK_VALKEY_USER` and `SILLOK_VALKEY_CA`. Set `SILLOK_VALKEY_PASSWORD_FILE` to a mounted secret. TCP requires verified TLS 1.3 with hybrid key agreement by default. An explicit `SILLOK_VALKEY_TLS=compatible` still verifies the server certificate and DNS name. The socket alternative uses `SILLOK_VALKEY_SOCKET` in place of the host. Keep the endpoint private and set a server-side memory cap. See [Valkey's deployment guidance](https://valkey.io/topics/security/).

The relay reports cumulative cache counters through [structured diagnostics](logging.md) on the five-minute cleanup tick if any count changed. A hit reuses a page. A load counts a nonempty cacheable page that reached the fill path, even in PostgreSQL mode. Writes count successful Valkey fills. Bypasses count skipped remote operations during cooldown, contention or saturation. Failures count unsuccessful remote reads and writes. No counter includes the lookup key, account or stream. These figures exclude authentication queries, empty acknowledgments and oversized single-event responses.

The live invalidation publisher still takes a single PostgreSQL lease. Shared cache access by itself does not enable multiple live relay publishers.

## Verification

`cargo test --locked -p sillok-relay --all-features` covers invalidation, byte and entry bounds, contention, altered cache objects and a membership change during a remote miss. On a Unix host with PostgreSQL tools and `valkey-server`, run `sillok-lab repositories --storage memory --samples 100` and repeat for the other three choices. Each run provisions its own database, account and HTTPS endpoint. The default measures negotiated binary pages. Add `--json-transfers` to measure the same workload over JSON. The drill replays each upload in the other encoding and compares receipts, then reads a pinned page through both codecs to check cache separation. It [holds the stream lock while dropping an upload](../../../crates/lab/src/disconnect.rs), waits for both live protocols before retry and checks the next commit for duplicate signals. The Valkey variants also start a private disposable socket, exercise an outage and require a successful authorized fallback, a bypass during cooldown and a live refill on the replacement process. Add `--channel tls` for a disposable loopback-only TLS 1.3 instance. This requires Valkey with TLS and a hybrid-capable TLS provider. Use `--storage valkey --channel untrusted` to check rejection of the wrong trust anchor. Pass `--check-expiry --samples 20` with a trusted endpoint for a short TTL drill. In tiered mode the local copy expires first. A shared hit must repopulate it, then both copies expire and the next request reloads from PostgreSQL. `sillok-lab exercise` verifies history and withdrawal on two real encrypted profiles with a warmed page.
