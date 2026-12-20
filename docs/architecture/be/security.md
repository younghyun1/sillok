# Sillok security model

This development preview still needs independent review. Use test data. The accounts service authenticates devices, stores encrypted changes and orders them. The devices decide whether a change can be decrypted and applied. A passkey can get a new installation as far as the device directory. Only an approved grant or a valid local restore makes an existing archive readable.

## Assets and trust

| Boundary | Protected contents | What remains observable or trusted |
| --- | --- | --- |
| Locked native installation | [SQLCipher](../../../src/vault/cipher.rs) protects the local database including the projection, author keys, session material and queued changes. | File names, sizes, sidecar headers, timestamps and activity patterns are visible. The original 1.x file, legacy Git history and explicit plaintext exports need separate protection. |
| Unlocked installation | One owner serializes writes and releases changes to authorized local callers. The OS receives only the notification presentation and action handles it needs. | The signed-in OS user, helper, UI and authorized integrations can read decrypted content. A same-user process, malicious extension, input logger, debugger or system compromise can disclose it. |
| Browser | A dedicated worker opens an authenticated [block manifest](../../../crates/browser/src/blocks.rs). IndexedDB receives the sealed root and changed blocks. Web Locks admit one writer per origin. | The executing JavaScript, WASM, browser and **host serving that code** must be trusted. A compromised origin can serve altered code on the next visit. Quota, eviction and full-profile rollback remain possible. |
| Relay | Archive contents and key grants arrive as ciphertext. Account factors and push endpoints have independent server-side protection. | The service enforces availability, account access and ordering. It sees IP addresses during connections, device public keys, opaque account and archive IDs, membership, roles, epochs, operation class, sizes, traffic timing, delivery position and revocations. |
| PostgreSQL and page caches | The [repositories](repositories.md) keep authorization and commits in PostgreSQL. Only authorized sealed delivery pages enter memory or the separately wrapped Valkey cache. | SQL metadata, quotas, audit kinds, retention and replication remain administrative data. Protect volumes, socket directories, backups and service credentials. Cache selection never grants access. |
| Git | A private stream has a separate [encrypted mirror](git-sync.md) per epoch. The manifest authenticates its parent and order. | The host sees branch movement, object sizes and access patterns. It can withhold data. Shared membership always uses the relay. |
| Notification providers | Optional APNs, FCM and Web Push signal changes without task text. | A provider can link a subscription and delivery timing. Foreground reconciliation and native OS notifications have different delivery guarantees. |

Keep the vault on a dedicated HTTPS origin, separate from a public demo and unrelated site code. The worker uses a versioned static inventory. API responses and sign-in pages are excluded from offline storage. The relay applies a same-origin content policy and disables framing. Origin isolation cannot prevent a trusted publisher from shipping malicious code.

## What each key opens

1. **Local database.** New installations generate a random 256-bit database key. The [header](../../../crates/wire/src/local.rs) binds the profile and derivation policy to independent password and recovery wrappers. The offline kit contains 256 random bits. A desktop starts calibration at 256 MiB and three Argon2id passes with one lane, capped at six passes. The portable setting uses 64 MiB and three passes. A header cannot request arbitrary work. Changing a password rewraps the same key. Recovery rotates key material. Protect older copies with their own kits.
2. **Native persistence.** The driver checks the linked SQLCipher provider and requires a compatible 4.x version from 4.22. It supplies a raw key. Sillok handles the password derivation. The [SQLCipher page design](https://www.zetetic.net/sqlcipher/design/) separates page encryption and authentication. The native owner keeps temporary storage in memory, disables memory mapping and requires full synchronization. [Migration and verification](sqlite-store.md) include structural and page authentication checks.
3. **Remembered device.** With explicit enrollment a second random key wraps the database key against that exact profile header. The OS protects the wrapping key. The file beside the database contains the sealed copy. The [desktop helper](../../../crates/helper/src/credentials.rs) uses Secret Service, Keychain or the Windows credential store. A locked or unavailable provider requires manual unlock. The [iOS key](../../../platform/ios/Sillok/DeviceKey.swift) is device-only and accessible after first unlock. [Android](../../../platform/android/app/src/main/kotlin/dev/cyh/sillok/DeviceKey.kt) uses Android Keystore AES-GCM, preferring StrongBox when supported. Hardware isolation depends on the provider and device.
4. **Device identity.** An installation generates independent signing seeds and an age hybrid recipient. Compare the [device fingerprint](../../../crates/wire/src/device.rs) or pairing code over an independent channel. A directory entry alone cannot establish the initial owner pin. Never run two restored copies of one device identity concurrently.
5. **Archive.** Every epoch has an independent 256-bit content key. An owner distributes authorized epochs in [grants](../../../crates/wire/src/grant.rs) to specific devices. A role change advances the epoch. Removing a device prevents future access after the new roster takes effect. Existing plaintext, exported backups and old epoch keys cannot be recalled.
6. **Server.** A separate 256-bit [account secret](../../../crates/relay/src/identity/secrets.rs) derives domain-separated keys for lookup digests and factor encryption. The cache wrapping key, push secrets, TLS private key and WAL archive credentials serve separate purposes. Losing the account key makes stored factors and account lookups unusable. Back it up separately from PostgreSQL. Replacing the file with a random value is not a key migration.

## Unlock, lock and sign-out

Closing a desktop window can leave the helper unlocked so it can maintain reminders, accept CLI requests and reconcile changes. **Lock vault** closes the local owner, withdraws live handles and waits for background work to release the profile before acknowledgment. A failed or timed-out acknowledgement is an uncertain outcome. Verify local state before relying on it. Desktop lock leaves an explicitly enrolled OS credential available for a later explicit unlock. Use **Forget the device key** in settings to remove that path. On mobile, [seal](../../../crates/mobile/src/gate.rs) removes the trusted wrapper and the platform clears background access.

Screen lock keeps the helper running. A locked helper continues syncing and accepts verified reminder actions and **Lock vault**. It rejects ordinary reads and edits with `screen_locked`. Windows and macOS deliver session events. On Linux, [session observation](../../../crates/helper/src/platform/session.rs) subscribes to the freedesktop and GNOME screen savers and the calling session’s [logind](https://www.freedesktop.org/software/systemd/man/latest/org.freedesktop.login1.html) `LockedHint` before reading their initial values. Local service starts after those checks. A two-second timeout aborts startup with `screen_state_timeout`. Each signal source holds its own lock until it reports an unlock. Interfaces can be unavailable, signals can be lost and session changes cannot revoke data a client already received. Use **Lock vault** to stop local access explicitly.

Browser lock terminates the worker, clears the active workspace and broadcasts the lock to cooperating open tabs. Hiding an unlocked tab starts a five-minute timer. Browsers can delay timers. Closing or navigating away drops the worker. A worker failure clears the view and requires an explicit retry. An interrupted edit may need to be re-entered. Neither local lock nor deleting a browser cache is remote session revocation.

The application uses zeroizing buffers for owned sensitive Rust data and the Argon2 scratch blocks. This does not erase copies held by OS credential providers, browser strings, form controls, crash dumps, filesystems, swap or backups. Keep device encryption and OS access controls enabled. [Diagnostics](logging.md) exclude titles, credential values, unredacted URLs and request payloads.

## Account authentication

The Rust relay acts as the WebAuthn relying party at the configured HTTPS origin. There is no external realm, token issuer or signing-key discovery. An administrator issues one-use invitations. Usernames are trimmed and lowercased, then restricted to 3 to 48 ASCII characters, beginning with a letter or digit. Remaining characters can also include `-`, `_` and `.`. The database stores a keyed lookup value.

- [Passkeys](../../../crates/relay/src/identity/passkeys.rs) use discoverable credentials, exact origin and RP ID checks and required user verification. Registration and sign-in use fresh server state. A synced passkey can be valid. This deployment does not establish physical hardware provenance by attestation.
- A [password](../../../crates/relay/src/identity/password.rs) always requires a [TOTP](../../../crates/relay/src/identity/otp.rs). Enrollment requires at least 15 characters, NFC normalization and a local common-pattern check. Inputs are bounded to 1,024 bytes before and after normalization. The account verifier uses Argon2id version 19, 32 MiB, three passes, one lane and a fresh 16-byte salt. These settings are independent of the vault password. The authenticator uses a 256-bit seed, SHA-256, six digits and 30-second intervals with one adjacent step of tolerance. The committed counter must advance even during concurrent attempts.
- [Admission](../../../crates/relay/src/identity/budget.rs) uses fixed-size governor buckets for sources, expensive attempts and account lookups. IPv6 sources share a /64. Collisions share limits. A maximum of two blocking password jobs can run at once, even when an HTTP request disconnects. A restart loses these process-local counters.
- [Settings and recovery](../../../crates/relay/src/identity/management.rs) consume purpose-specific tickets. Ten single-use codes each contain 128 random bits. Confirm the final code before committing a replacement. Recovery uses the password and one code, or two different codes when the password is unavailable. It authorizes new factors and requires fresh sign-in. It cannot release an archive key.
- The [session exchange](protocol.md) binds a one-time approval to the initiating device, callback, state and S256 proof. Native clients keep credentials inside the vault. Browser sessions use Secure, HttpOnly, SameSite=Strict host cookies. Access lasts at most 15 minutes and renewal ends 30 days after the original sign-in. Reuse of a consumed renewal credential revokes its login family. A fresh factor check is required for sensitive changes.

## Roles and disclosure

The [role policy](../../../crates/core/src/policy.rs) applies at the relay to the authenticated operation class and at each client to the decrypted mutation. The local transaction checks the effective assignment, revision, superseded action and account. A UI action becoming visible confers no authority.

| Role | Read granted data | Record an eligible outcome | Edit tasks and correct another eligible outcome | Change membership |
| --- | --- | --- | --- | --- |
| Viewer | Yes | No | No | No |
| Participant | Yes | Yes, including own valid corrections | No | No |
| Editor | Yes | Yes | Yes | No |
| Owner | Yes | Yes | Yes | Yes, subject to the last-owner rule |

**Anyone** shares one completion. **Assigned member** uses one completion restricted to that account. **Each** has a separate completion per account across that account's devices. A device invitation is distinct from a service account invitation.

| Owner choice | New device receives | Exclusions |
| --- | --- | --- |
| Full history | Authorized earlier keys and a new epoch, subject to the owner's available history | A sender cannot grant keys it never received |
| Current items | [A signed current-state baseline](../../../src/vault/replica/snapshot.rs) with visible tasks including completed ones, categories, views and the minimum anchors for collective progress | Old epoch keys, previous revision bodies, check-in history, deleted parents and private repository context |
| New items | A distinct stream beginning at epoch one | Previous items, updates to those items and their old keys |

Offline proposals denied at rejoin enter [private review](../../../src/vault/replica/isolation.rs). The device preserves their local evidence and removes them from the shared projection and future snapshots. Review before copying anything to another destination.

## Cryptographic coverage and remaining review

| Path | Implemented protection | Boundary |
| --- | --- | --- |
| Per-operation data | XChaCha20-Poly1305 with a fresh 24-byte nonce and context binding, then Ed25519 | The [versioned envelope](../../../crates/wire/src/envelope.rs) is sealed once and reused on retry. An individual signature is classical. |
| Persistent proof | Both Ed25519 and ML-DSA-87 on [batch digests](../../../crates/wire/src/checkpoint.rs), membership proofs and [update manifests](software-updates.md) | Both verifiers must pass against pinned identities. A valid signature does not establish that an update is recent. Preserve the rollback floor. |
| Key distribution | age `mlkem768x25519` with an authenticated owner pin | This is the ML-KEM-768 hybrid. Sillok does not invent a new ML-KEM-1024 recipient format. Compromise of retained recipient material can expose earlier grants. |
| Network | [TLS 1.3 policy](../../../crates/link/src/tls.rs) prefers P-384 with ML-KEM-1024, then X25519 or P-256 with ML-KEM-768 | Strict mode admits only the listed hybrids. Compatible mode explicitly permits classical key exchange. Native HTTP disables resumption and early data. The browser controls its own TLS. Ordinary certificates and passkeys can remain classical. |

[FIPS 203](https://csrc.nist.gov/pubs/fips/203/final) and [FIPS 204](https://csrc.nist.gov/pubs/fips/204/final) specify algorithms. Those standards do not certify this application. The native [durable signature provider](../../../crates/wire/src/durable.rs) uses AWS-LC. The browser uses [RustCrypto ml-dsa](https://docs.rs/crate/ml-dsa/0.1.3), whose authors report no independent audit. The [age library warning](https://github.com/str4d/rage/blob/main/age/src/lib.rs) restricts pre-1.0 versions to testing. Cross-provider verification checks interoperability only. Obtain independent review of the providers, compositions, key lifetimes, authorization, recovery, client delivery and downgrade handling before using sensitive live archives.

A relay can withhold changes, deny service or show inconsistent histories to disconnected parties. Encrypted receipts, verified ranges and pinned rosters help detect inconsistencies relative to retained state. They cannot prove global freshness after every independent witness has been lost. Keep protected backups and exercise the [restore fence](deployment.md#restoring-a-relay). Rehearse [local and account recovery](recovery.md) separately.
