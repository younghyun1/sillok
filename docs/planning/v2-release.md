# Sillok 2.0 preview verification

The [tested development tree](https://github.com/younghyun1/sillok/tree/64d82c9d82a77bc717c69e4dbc2120b43d1e618e) reports `2.0.0-alpha.1`. Use synthetic data or an independent copy. Production deployment, signed distribution and a pilot with personal archives remain pending. The [implementation plan](sillok-2.0.md) describes the intended product. This record distinguishes completed checks from the remaining release work.

## What passed

| Area | Evidence | Boundary |
| --- | --- | --- |
| Rust workspace | Nightly 1.103.0, formatting, Clippy with all targets and features and warnings denied, 318 tests passed | Six opt-in tests were skipped by the default command. Five were run separately. The manual logging timing exercise was excluded. |
| External integrations | Two PostgreSQL tests for receipt durability and Unix-only routing, two interoperability tests with reference age and OpenSSL, one isolated Arch upgrade | Development builds on x86_64 Linux |
| Upgrade | [Original 1.2.0 fixtures](../../tests/fixtures/v1_2_0) cover a committed WAL-only edit, remote-only work, output equivalence and sidecar handling. The encrypted upgrade and rollback guards passed. | [Migration](../architecture/be/sqlite-store.md#migrating-an-earlier-installation) can leave plaintext copies on old media and in prior Git history. |
| Linux desktop | AT-SPI exercised completion, Undo, journal access, timed names, 200% zoom and masked lock. The Arch upgrade preserved a synthetic encrypted profile. | A virtual X display cannot establish Wayland session behavior or delivery on all desktop environments. |
| Windows | The unsigned x64 MSIX round-tripped 20 files byte for byte. Extracted helper and CLI checks used Wine. | Signed package installation, app identity, native notification actions and hardware credentials require Windows. |
| Android | Standalone and FCM debug builds and lint passed. Five installed tests per variant passed on Android 17, API 37, x86_64, 16 KiB pages. | The tests cover the merged manifests and native bridge. The FCM build requires matching project values and a real device for delivery. |
| Swift | Six host XCTest cases passed against regenerated UniFFI bindings. | The Linux package excludes SwiftUI, Apple notification delegates, Keychain and AlarmKit. |
| Browser | Nine unit tests and 28 applicable Playwright cases passed. The application contributed 11 Chromium and Firefox checks plus five WebKit checks. The synthetic demo contributed eight plus four respectively. | Chromium exercised account enrollment and MFA. WebKit used a compatible disposable listener. Actual Safari, Edge and installed mode still need validation. |
| Relay | Standalone Linux and Compose deployments, private TLS over Unix sockets, PostgreSQL 18 and 19, optional Valkey, client acknowledgements and replay after restart | [SSE over HTTP/2](../architecture/be/performance.md) remains the default. QUIC and WebTransport are optional. |
| Push | APNs and FCM request construction, provider-independent registration validation, opt-in Compose profiles and startup with synthetic credentials | No provider messages sent. External credentials, live delivery, cancellation and permission changes still need device evidence. |
| Server recovery | A shared two-account restore recovered an earlier Git revision, enforced the owner fence and reconciled an encrypted suffix. A separate PostgreSQL 19 run recovered both escrowed secrets. SSH host pinning, writer replacement, rollback refusal, bounded historical fetches and no-change suppression passed. | Synthetic repositories only. No production installer, deploy key, repository write or scheduled transfer is implied. |

## Repeat the core checks

Use the repository's nightly toolchain with `rust-src`. The PostgreSQL tests require unprivileged local tools, private Unix sockets and permission to create temporary clusters. The Git restore exercise also needs Git, reference age with hybrid support, `pg_dump` and `pg_restore` with Zstandard. It creates its own bare repository. Use [desktop packaging](../architecture/be/software-updates.md), [native client verification](../design/fe/mobile.md), [deployment](../architecture/be/deployment.md) and [Git restore](../architecture/be/git-backup.md) for the platform-specific setup and proof requirements.

```bash
cargo fmt --all --check
cargo clippy --locked --workspace --all-features --all-targets -- -D warnings
cargo test --locked --workspace --all-features
cargo test --locked -p sillok-lab --all-features -- --ignored
cargo test --locked -p sillok-wire --all-features -- --ignored
cargo build --locked -p sillok-backup -p sillok-lab
target/debug/sillok-lab exercise --git-backup "$PWD/target/debug/sillok-backup"
npm run test --prefix platform/web
cargo audit
npm audit --prefix platform/web
```

For the shared restore, require three different snapshot IDs for the original, changed and rotated revisions. Check `escrow_recovered`, `verified_restored_suffix` and `roles_checked`. The attempted start while repairs are pending must fail. A successful recovery requires the authorized repair and restart. For the deployment, compare the archive digest against an independent build record and confirm a successful health check before testing sign-in.

## Dependencies and security

The direct Rust dependency check reported 102 current third-party packages. A lockfile dry run found no compatible upgrades. `crypto-common` pins `generic-array` 0.14.7 and Axum pins `matchit` 0.8.4. The application uses Jiff 1.1.1. Chrono remains an optional transitive lockfile entry through `serde_with`. The browser dependency check reported no outdated packages.

The Rust audit found seven unmaintained-package notices covering `basic-toml`, `chrono`, `paste`, `ttf-parser`, `zbus_names`, `zvariant` and `zvariant_derive`. The Rust and browser audits reported no known vulnerabilities in this run. Repeat both at distribution time. Review each remaining dependency path, platform coverage and upstream maintenance status before signing. The [security review scope](../architecture/be/security.md#cryptographic-coverage-and-remaining-review) includes the cryptographic libraries, protocol composition, deployment credentials and rollback defenses.

## Before distribution

1. **Recoverability.** Repeat upgrade, backup, wrong-key rejection, isolated restore and owner reconciliation on the exact distribution candidate. Verify that offline device recovery does not depend on an available relay.
2. **Native delivery.** Exercise real macOS and Windows installations, Android 17 hardware and a signed iOS device build. Check local and strong alerts, background wake, reboot, suppressed permissions, time changes, dismissal after remote completion, locking and stale notification actions.
3. **Client usability.** Complete the [formative checks](sillok-2.0.md#verification-matrix) with the intended users, including screen reader and reduced motion workflows. Verify browser storage loss and upgrades in each supported installed browser.
4. **Operations.** Validate a chosen HTTPS origin, certificate renewal, streaming through the selected proxy and least-privilege roles. Test opt-in provider credentials, independent backup alerts, recovery pins and actual read-back before enabling an unattended schedule.
5. **Distribution trust.** Obtain independent review, resolve findings, use native platform signing and notarization, then verify the final installers and offline update signatures under separate custody. A local checksum is useful only when the comparison copy is trusted.
