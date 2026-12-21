# Relay protocol

The [router](../../../crates/relay/src/routes/router.rs) serves version 2 at `/v2` on one [HTTPS origin](../../../crates/link/src/origin.rs). Paths below are relative to that prefix except for health probes and callbacks. The [wire crate](../../../crates/wire/src) defines the fields, canonical signing inputs, integer bounds and verification rules. Do not sign a reserialization of the HTTP body. An independent client needs cross-provider fixtures and negative tests before connecting to a live profile.

## Transport and admission

Native clients use TLS 1.3. A private root configuration replaces the default trust roots. Keep redirects disabled and match the configured authority exactly. See the [security model](security.md) for strict and compatible TLS and the [deployment guide](deployment.md) for certificate and proxy requirements.

- JSON is the default. Send JSON bodies as UTF-8 with `Content-Type: application/json`. A single UTF-8 charset parameter is allowed except at `/auth/step`. Unit replies are JSON `null`. API and sign-in responses use `Cache-Control: no-store`.
- Use a single `Authorization: Bearer <access>` for native authenticated requests. Opaque session credentials encode 32 random bytes as 43 unpadded base64url characters. Keep them out of paths, query parameters, logs and notification payloads.
- Use same-origin browser requests with `X-Sillok-Web: 2` and either the configured `Origin` or `Sec-Fetch-Site: same-origin`. Any supplied origin must match. The [extractor](../../../crates/relay/src/routes/access.rs) refuses mixed cookie and bearer channels. Only `GET /events` with same-origin fetch metadata and `Accept: text/event-stream` can omit the custom header for EventSource. Duplicate singleton control headers and duplicated values for the selected cookie are rejected. HTTP/2 may split the cookie header across lines.
- Request bodies are limited to 64 KiB by default, 512 KiB for `changes`, 2 MiB for `object` and 20 MiB for `rotate`. A roster contains at most 48 devices. These are hard ceilings, including serialized proofs. Individual structures have additional limits.
- Admission uses the direct peer address. [Rate counters](../../../crates/relay/src/service/limit.rs) have 4,096 fixed slots per request class. A collision can share capacity only within that class. Forty-eight weighted request permits cover extraction and handling. Rotation costs 24, epoch reads 16 and ordinary requests one. Publication has a separate 16-job limit. A dropped client does not release that worker's slot during a commit. The HTTP response timeout is 40 seconds. Live response bodies have their own lifetime.

### Admission budgets

The relay applies the following ceilings in one-minute windows. A reconnect can refresh all 256 archives on several devices. The separate [authentication budgets](security.md) refill gradually, and password hashing still has two worker slots. Increasing the request rate leaves concurrent work bounded.

| Budget | Requests per minute |
| --- | ---: |
| General requests per peer | 24,000 |
| Authentication routes per peer | 600 |
| Authenticated requests per account | 12,000 |
| Session exchanges per subject | 60 |
| Live feeds per device | 120 |
| WebTransport tickets per device | 120 |
| Validated QUIC connections per address | 600 |
| Push registration changes per device | 60 |

## Account and device lifecycle

The [authorization types](../../../crates/wire/src/authorization.rs) bind the client to a one-time browser approval. Unlocking a local database and proving account control are separate operations.

1. **Start.** `POST /auth/begin` with `Start`. Generate independent random state and verifier values. Send the S256 challenge and retain the verifier locally. Use `desktop` and a bound loopback port of 1024 or higher, or `mobile` or `web` and port zero. For enrollment, include the invitation digest and keep the original token for exchange. The reply is a JSON string ending in `/signin/#<state>`. The pending challenge expires after five minutes.
2. **Authenticate.** The sign-in page sends `POST /auth/step` with the exact origin, custom browser header and bare JSON media type. Its [request and reply variants](../../../crates/relay/src/identity/protocol.rs) implement enrollment, password with TOTP, passkey login, recovery and factor management. Follow the returned action with its one-use ticket. Outstanding tickets are bounded. Expired or consumed tickets require a new ceremony. The server selects the callback. Desktop uses `http://127.0.0.1:{port}/callback`, mobile uses `sillok://account/callback` and the web flow hands state and code to the same origin.
3. **Exchange.** Compare state and reject unexpected callbacks. `POST /auth/exchange` with `Exchange` containing the approval code, state, verifier, actor, installation identity, invitation when applicable and the device proof. A failed exchange can consume the challenge. Native clients receive [Session](../../../crates/wire/src/account.rs). A browser receives [WebSession](../../../crates/wire/src/web.rs) and two host-only cookies, `__Host-sillok` and `__Host-sillok-renew`, both Secure, HttpOnly, SameSite Strict and scoped to `/`.
4. **Renew.** Serialize `POST /auth/refresh` calls for each login. Native clients send `Renew` with the current renewal secret and device proof. Web clients sign the public challenge and send an empty `refresh` string. The relay supplies the secret from the protected cookie. Store the new pair before further use. Access lasts up to 15 minutes. The original sign-in sets a 30-day renewal deadline. Reuse of a consumed renewal secret terminates the login family. After an indeterminate exchange, sign in again instead of replaying a spent credential.
5. **Sign out.** `POST /auth/logout` invalidates the current login and clears browser cookies on the web channel. Explicitly lock the local profile to close its data as well.

| Request | Meaning |
| --- | --- |
| `POST /accounts/invite` | An administrator with recent proof sends an optional subject in `RequestInvite`. Return the one-use enrollment secret once. |
| `GET /devices` | Read the account's `Inventory` of installation fingerprints and delivery holds. |
| `POST /devices/contact` | Resolve an `Address` containing an account and device ID to a `Contact`. Verify the identity independently before sharing. |
| `DELETE /devices/{device}` | Revoke an installation. Review all resulting holds and rotate the affected archives before resuming delivery. |
| `GET /push` | Discover available APNs, FCM and Web Push capabilities. |
| `POST /push` | Submit the device's [registration](../../../crates/wire/src/push.rs) or JSON `null` to remove it. |

## Membership and delivery

An archive identifies the logical list. A stream identifies a delivery history. A scope binds archive, stream and key epoch. A cursor binds the restore generation UUID to the last committed position. Use the physical stream UUID for `{id}`. An epoch change and a generation change have different proofs.

| Request | Request body and result |
| --- | --- |
| `GET /streams` | Read the [directory](../../../crates/wire/src/directory.rs) of `Head` values including the scope, cursor, pin, role, history bounds, acceptance, acknowledgement and blocked status. |
| `POST /streams` | Create the private root with a signed initial roster. |
| `POST /streams/{id}/rotate` | Submit a [Rotation](../../../crates/wire/src/membership.rs) against the signed parent, including grants and the selected history policy. |
| `GET /streams/{id}/epochs/{epoch}` | Fetch the `Admission`, including the signed membership, issuer and applicable grant or baseline. Check the parent chain and owner pin before opening content. |
| `POST /invitations/accept` | Submit `Accept` with the invitation ID, scope and verified pin after reviewing the offered history. |
| `GET /streams/{id}/recovery` | Fetch the latest complete [Restoration](../../../crates/wire/src/recovery.rs). Verify the owner's authorization against retained state before accepting a new generation. |
| `POST /streams/{id}/changes` | Send `Upload` with a generation, 1 to 128 sealed changes and a signed batch checkpoint. `Accepted` contains a cursor and per-operation positions. |
| `POST /streams/{id}/object` | Use the same upload format for one large historical object. |
| `GET /streams/{id}/changes?generation={uuid}&after={n}&through={m}` | Read a `Delivery` strictly after the committed cursor. Supply an optional captured upper bound to finish a finite catch-up during ongoing writes. |
| `POST /streams/{id}/ack` | Send a durably applied `Cursor`. `ReceiptState` reports the position, device count and applied count. |

For a new member, start at the authorized cutoff. Never assume position zero or infer membership from a cache entry. Verify the [delivery](../../../crates/wire/src/transfer.rs) against the requested generation and position. Entries must be contiguous, covered by the referenced signed proofs, within the head and within 128 entries and 512 KiB. A single entry may use up to 2 MiB. Reject unused proofs and an empty page before the head. Verify issuers, scope, permitted classes and ciphertext before folding valid operations. Persist changes, projections and the new cursor together. Only then acknowledge. An upload receipt alone says nothing about another device applying the change.

Browser invitations carry no archive name. A [reversed Work and Personal assignment](../../../src/vault/replica/assignment.rs) can be corrected only by the first fully authenticated page of private, same-account owner history containing a Work stamp or a canonical 1.x operation. The browser rechecks the other slot under the writer transaction. An enrolled counterpart requires a matching empty directory head. Partial memberships, other principals, drafts, existing history and separate or shared lists block reassignment. The local kinds, default names and legacy identity change in the same transaction as the page and cursor. Memberships, keys, stream IDs and approvals stay in place. Native writers keep fixed assignments.

Keep the original sealed outbox entry until acceptance is durable. For a lost upload response, retry the same signed payload. Identical committed operations recover their positions without duplicate live updates. Do not regenerate a new operation ID to resolve ambiguous delivery. Reconcile stale membership first. A revoked proposal stays private for review. The [repository contract](repositories.md) explains how cached pages remain subject to current authorization.

### Negotiated sealed transfers

A successful authenticated `GET /streams` may advertise `Sillok-Transfer: application/vnd.sillok.transfer.v1`. The native [directory client](../../../crates/link/src/client.rs) uses this only for that round. Missing, duplicate or unknown advertisements leave the client on JSON. A client can issue a JSON request to either relay version. Upgrade all relay instances behind a common origin before forwarding this header through a load balancer.

- Send one [Upload](../../../crates/wire/src/transfer.rs) as the binary media type in `Content-Type` on `POST /streams/{id}/changes` or `POST /streams/{id}/object`. Receipts and errors remain JSON. Never probe support by retrying an ambiguous POST.
- Request one `Delivery` with a single explicit `Accept: application/vnd.sillok.transfer.v1` on `GET /streams/{id}/changes`. Other Accept values select JSON. Check the response media type before decoding. The server varies on Accept and keeps both representations private.
- The [binary codec](../../../crates/wire/src/codec.rs) uses the [Postcard wire format](https://postcard.jamesmunns.com/wire-format) with no additional frame, compression or trailing bytes. Field order, enum positions, integer widths and byte representations are fixed by [versioned fixtures](../../../crates/wire/src/codec_tests.rs). An incompatible change needs a new media type. The server keeps canonical JSON for signing inputs, stored envelopes, replay comparisons, Git and backups. The browser continues to use JSON.
- Both forms enforce count and byte ceilings. Before commit, the relay also checks that the canonical objects and their shared proof fit the repair reader. Their combined length may reach 512 KiB for a group, or 2 MiB less 512 bytes of framing reserve for a single object. A compact upload cannot make a record inaccessible to a JSON reader.

### Native reconciliation

The [vault planner](../../../src/vault/replica/schedule.rs) validates a complete directory before inferring withdrawals. An indexed query checks the service outbox and Git forwarding queue together with the current membership, checkpoint, generation and applied position. A matching archive with no outstanding receipts, errors or queued changes needs no further work. Receipt hints still refresh the affected archive. A reconnected client refreshes all receipts.

The [round](../../../crates/replica/src/rounds.rs) polls at most four independent transfers at once. Each stream retains its ordered page, acknowledgement and upload sequence. Discovery, membership changes, previous failures and recovery run in order. The writer rechecks pins at commit. A fatal error drops the outstanding request futures. A relay that already accepted a request can still commit it, so normal replay rules apply.

## Live connections

Open `GET /events` over HTTP/2. The relay [subscribes before reading membership](../../../crates/relay/src/routes/live.rs) and reserves a slot for each active feed. Up to 512 concurrent feeds share a bounded broadcast channel. SSE sends JSON in the data field and an idle comment every 40 seconds. Avoid proxy buffering. The first `ready` starts a full cursor comparison, including after reconnect. Ignore SSE event IDs for replication. A missed hint is recoverable by comparing the durable cursors.

| Notice type | Action |
| --- | --- |
| `ready` | Read heads and reconcile, retaining any new wakeups during catch-up. |
| `changed` | `data` carries a stream UUID and head cursor. Coalesce redundant hints and read the authorized range. |
| `applied` | `data` is a stream UUID. Refresh delivery state without attributing it to a named peer. |
| `reconcile` | The feed ends after lag, a roster or device change, or uncertain access. Refresh membership from the last committed state and reconnect. |
| `expired` | The lease or login ended. Renew once if eligible or sign in again. |
| `revoked` | Reserved terminal notice. Stop use of the affected credentials. A denial on reconciliation can also establish revocation. |

Optional [WebTransport](../../../crates/relay/src/routes/quic.rs) carries the same notices. Obtain a single-use 30-second JSON ticket with authenticated `POST /events/ticket`. Connect to the exact authority and `/v2/events/quic` over HTTP/3. Send only the 43 ticket bytes on the first bidirectional stream and finish the send side. The relay consumes the ticket, rechecks the session and writes newline-delimited JSON. Authentication has a 12-second timeout and each write an eight-second timeout. A blocked UDP path can return to SSE under the same TLS policy. Both transports leave uploads and catch-up on HTTPS.

## Failures and recovery

Application errors return `{"code":"…","retryable":false}`. Match the [stable codes](../../../crates/relay/src/error.rs). An intermediary, a missing route, a 408 timeout or a disconnected socket can return a different shape or no response. Never treat an unconfirmed write as certainly absent.

| HTTP | Code | Client behavior |
| --- | --- | --- |
| 400, 413, 422 | `invalid_request`, `limit`, `password_policy` | Correct the input or split a valid batch before submitting. |
| 401, 403 | `authentication`, `denied` | Check the login, role and device. Stop sending denied operations. |
| 409, 412 | `reconcile`, `stale_epoch` | Refresh heads, pins, generation and membership before resuming. |
| 429, 503 | `rate_limit`, `unavailable` | These return `retryable: true` and `Retry-After: 10`. Use bounded backoff with jitter and respect one-use credentials. |
| 500, 507 | `service_error`, `quota` | Preserve the outbox and investigate service health or storage capacity. |

The [Git fallback rule](../../../crates/wire/src/protocol.rs) requires a configured private mirror and at least 60 seconds of offline failure. Authentication, integrity, rate and compatibility errors never permit switching authority. Shared archives retain their unsent operations locally. See [Git recovery](git-sync.md) and [restoring a relay](deployment.md#restoring-a-relay).

The unversioned probes return 204 on success. Check `/health/live` for process availability, `/health/events` for the active publisher and `/health/ready` for publisher and database readiness. Verify an actual exchange, encrypted write, reconnect and cursor acknowledgement after a deployment.
