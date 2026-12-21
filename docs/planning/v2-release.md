# Sillok 2.0.0 source verification

The [2.0.0 tag](https://github.com/younghyun1/sillok/tree/v2.0.0) contains the clients, local helper, relay, deployment tools and source tests. Read the [changelog](../../CHANGELOG.md) and use a separate profile or an independent copy before upgrading. Verification used development builds and disposable profiles. Signed installers, an independent security review and the full [usability study](sillok-2.0.md#verification-matrix) remain open.

## Published files

The [source archive](https://github.com/younghyun1/sillok/releases/download/v2.0.0/sillok-2.0.0-source.tar.gz) expands to the 1,051 tracked files at [0c71cf2](https://github.com/younghyun1/sillok/commit/0c71cf2594b4ac26a98d3c048e82b05c18d5ab99). Two independent archive runs produced SHA-256 `bc184228fe0940551b531730a438749777f13a29b37b751a789524946f67319d`. The [checksum file](https://github.com/younghyun1/sillok/releases/download/v2.0.0/SHA256SUMS) covers this archive only. GitHub also generates its own archives. A checksum comparison requires a trusted reference.

A fresh public download matched the local source archive byte for byte. All eight crate downloads matched the local package digests and the same Git commit. An isolated installation of [sillok](https://crates.io/crates/sillok/2.0.0) and [sillok-helper](https://crates.io/crates/sillok-helper/2.0.0) created, locked and reopened a vault. The installed CLI upgraded the original 1.2.0 test data, including the committed WAL-only entry. All 12 events and the day, query and tree outputs matched the original bytes.

The extracted tree passed the 352 default workspace tests with an empty target directory and Cargo network access disabled after dependencies had been cached. Its desktop passed the Linux accessibility checks. A disposable profile written by 2.0.0-alpha.1 opened with the new helper, returned byte-identical query output and retained a second encrypted entry after a lock and reopen.

## What passed

| Area | Evidence | Boundary |
| --- | --- | --- |
| Rust workspace | Nightly 1.103.0, formatting, Clippy with all targets and features and warnings denied, 352 tests passed in the default run. All nine opt-in tests passed separately. | Development checks on Linux. Active measurements covered authenticated local calls, sync hints and log batches. |
| External integrations | Three PostgreSQL tests for receipt durability, archive concurrency and Unix-only routing, two interoperability tests with reference age and OpenSSL and one isolated Arch upgrade | Development builds on x86_64 Linux |
| Standalone packages | Verified all eight Cargo packages from outside the checkout without workspace build settings. The standalone CLI and helper created an encrypted vault, wrote and retrieved an entry, locked it, rejected a locked query and reopened it. | Native Linux tools and development profile. The desktop still requires a source checkout. |
| Upgrade | [Original 1.2.0 fixtures](../../tests/fixtures/v1_2_0) cover a committed WAL-only edit, remote-only work, output equivalence and sidecar handling. The encrypted upgrade and rollback guards passed. | [Migration](../architecture/be/sqlite-store.md#migrating-an-earlier-installation) can leave plaintext copies on old media and in prior Git history. |
| [Chore check-ins](../design/fe/README.md#chore-check-ins) | Tests cover partial days, early actions, undo, a weekly quota, deliberate skips and days without obligations. On Linux, a late check-in changed the selected routine from 16 gaps to 15. The browser checks cover opening dates and navigating back, including a narrow viewport. | Disposable schedules. This exercise establishes behavior, not a change in anyone's habits. |
| Linux desktop | AT-SPI exercised completion, Undo, journal access, timed names, 200% zoom and masked lock. The Arch upgrade preserved a synthetic encrypted profile. | A virtual X display cannot establish Wayland session behavior or delivery on all desktop environments. |
| Windows | The unsigned x64 MSIX round-tripped 20 files byte for byte. The extracted CLI and helper passed a vault round trip in Wine. Two Win32 privacy tests passed there, including session lock with a full inbox. | Signed package installation, app identity, native notification actions and hardware credentials require Windows. |
| Android | Standalone and FCM debug builds and lint passed. Six installed tests per variant passed on Android 17, API 37, x86_64, 16 KiB pages. | The tests cover the merged manifests and native bridge. The FCM build requires matching project values and a real device for delivery. |
| Swift | Seven host XCTest cases passed against regenerated UniFFI bindings. | The Linux package excludes SwiftUI, Apple notification delegates, Keychain and AlarmKit. |
| Browser | Eleven unit tests and 34 applicable Playwright cases passed. The application contributed six Chromium, five Firefox and five WebKit checks. The synthetic demo contributed six for each engine. | Chromium exercised account enrollment and MFA. WebKit used a compatible disposable listener. Actual Safari, Edge and installed mode still need validation. |
| Relay | Private TLS over Unix sockets, client acknowledgements, authenticated SSE and WebTransport, fallback under blocked UDP, QUIC port rebinding and replay after restart. Previous deployment checks covered standalone Linux, Compose, PostgreSQL 18 and 19 and optional Valkey. | [SSE over HTTP/2](../architecture/be/performance.md) remains the default. QUIC and WebTransport are optional. |
| Linux reminders | Two helpers completed 24 private notification drills over HTTP/2 SSE, SSE over a Unix socket and QUIC. A local snooze kept the peer alert active. Done closed it. Both histories agreed after every trial. | Private D-Bus notification hosts on loopback. This does not measure a phone network or the system notification center. |
| Push | APNs and FCM request construction, provider-independent registration validation, opt-in Compose profiles and startup with synthetic credentials | No provider messages sent. External credentials, live delivery, cancellation and permission changes still need device evidence. |
| Server recovery | A shared two-account restore recovered an earlier Git revision, enforced the owner fence and reconciled an encrypted suffix. A separate PostgreSQL 19 run recovered both escrowed secrets. SSH host pinning, writer replacement, rollback refusal, bounded historical fetches and no-change suppression passed. | The new reader also verified a scheduled snapshot from the previous writer in an isolated PostgreSQL 19 cluster. Recheck a new writer after installation. |

## Repeat the core checks

Use the repository's nightly toolchain with `rust-src`. The commands below assume x86_64 Arch Linux with its packaging tools, an isolated X11 display with AT-SPI and the browser dependencies already installed. The PostgreSQL tests require unprivileged local tools, private Unix sockets and permission to create temporary clusters. The Git restore exercise also needs Git, reference age with hybrid support, `pg_dump` and `pg_restore` with Zstandard. It creates its own bare repository. Use [desktop packaging](../architecture/be/software-updates.md), [native client verification](../design/fe/mobile.md), [deployment](../architecture/be/deployment.md) and [Git restore](../architecture/be/git-backup.md) for the platform-specific setup and proof requirements.

```bash
cargo fmt --all --check
cargo clippy --locked --workspace --all-features --all-targets -- -D warnings
cargo test --locked --workspace --all-features
cargo build --locked -p sillok -p sillok-desktop -p sillok-helper -p sillok-update -p sillok-pack -p sillok-backup -p sillok-lab -p sillok-relay --all-features
target/debug/sillok-pack desktop --layout-only
cargo test --locked --workspace --all-features -- --ignored
target/debug/sillok-lab access
target/debug/sillok-lab exercise --git-backup "$PWD/target/debug/sillok-backup"
target/debug/sillok-lab blocked
target/debug/sillok-lab handoff
npm run test --prefix platform/web
cargo audit
npm audit --prefix platform/web
```

For the shared restore, require three different snapshot IDs for the original, changed and rotated revisions. Check `escrow_recovered`, `verified_restored_suffix` and `roles_checked`. The attempted start while repairs are pending must fail. A successful recovery requires the authorized repair and restart. For the deployment, compare the archive digest against an independent build record and confirm a successful health check before testing sign-in.

## Dependencies and security

The direct Rust dependency check reported 106 current third-party packages. A lockfile dry run found no compatible upgrades. `crypto-common` pins `generic-array` 0.14.7 and Axum pins `matchit` 0.8.4. The application uses Jiff 1.1.1. Chrono remains an optional transitive lockfile entry through `serde_with`. The browser dependency check reported no outdated packages.

The Rust audit found seven unmaintained-package notices covering `basic-toml`, `chrono`, `paste`, `ttf-parser`, `zbus_names`, `zvariant` and `zvariant_derive`. The Rust and browser audits reported no known vulnerabilities in this run. Repeat both at distribution time. Review each remaining dependency path, platform coverage and upstream maintenance status before signing. The [security review scope](../architecture/be/security.md#cryptographic-coverage-and-remaining-review) includes the cryptographic libraries, protocol composition, deployment credentials and rollback defenses.

## Before signed distribution

1. **Recoverability**. Repeat upgrade, backup, wrong-key rejection, isolated restore and owner reconciliation on the exact distribution candidate. Verify that offline device recovery does not depend on an available relay.
2. **Native delivery**. Exercise real macOS and Windows installations, Android 17 hardware and a signed iOS device build. Check local and strong alerts, background wake, reboot, suppressed permissions, time changes, dismissal after remote completion, locking and stale notification actions.
3. **Client usability**. Complete the [formative checks](sillok-2.0.md#verification-matrix) with the intended users, including screen reader and reduced motion workflows. Verify browser storage loss and upgrades in each supported installed browser.
4. **Operations**. Validate a chosen HTTPS origin, certificate renewal, streaming through the selected proxy and least-privilege roles. Test opt-in provider credentials, independent backup alerts, recovery pins and actual read-back before enabling an unattended schedule.
5. **Distribution trust**. Obtain independent review, resolve findings, use native platform signing and notarization, then verify the final installers and offline update signatures under separate custody. A local checksum is useful only when the comparison copy is trusted.
