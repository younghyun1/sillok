# Running the relay

Local vaults and private Git mirrors run without a service. Sharing and live invalidation use one [Rust relay](../../../crates/relay), a dedicated PostgreSQL database, one stable HTTPS origin and a separate account key. The browser app is optional. Native sign-in still uses the first-party page under `/signin/`. Public registration is disabled.

## Choose a deployment

For a standalone host, follow the [manual installation guide](manual-deployment.md). The archive includes its own setup executable, sign-in assets, SQL and supervisor configuration. Run `sillok-relay serve` in the foreground or use the supplied OpenRC or systemd service. Both deployment methods support a [Unix socket](#same-host-connections), in-process caching, optional Valkey and an external PostgreSQL instance. Preserve the existing account key and database when moving between them.

## Configure a private installation

The following Bash examples use the development image. Replace the host, paths and tag. Run them from a checked-out revision on a Linux host. Use a fresh directory whose parent exists outside version control. The packager creates independent secrets inside a mode 0700 directory. Compose mounts individual files for processes with different UIDs. They are mode 0444, so preserve the private directory and never share a copy of it as an image context.

```bash
set -euo pipefail
umask 077
conf=/srv/private/sillok
origin=https://tasks.example.org
export SILLOK_TAG=2.0.0
cargo run --locked -p sillok-pack -- configure --directory "$conf" --origin "$origin"
```

Use the exact HTTPS origin seen by clients, including a nondefault port, without a path or trailing slash. Provision its private key and full certificate chain at `$conf/relay-key.pem` and `$conf/relay-chain.pem`. The container user must be able to read the mounted files. Keep TLS credentials and `account.key` separately backed up. Stable account lookup and factor decryption depend on the key and origin. Startup rejects a different account binding. Running `configure` again cannot recover an existing key.

The toolchain requires the selected Rust nightly, rust-src, a musl C toolchain for the host architecture and Node with npm. Use `CC_x86_64_unknown_linux_musl=x86_64-linux-musl-gcc` if cross-compiler discovery requires it. Install the wasm32-unknown-unknown target and the wasm-bindgen CLI version matching `Cargo.lock` for `--web`. Set `WASM_BINDGEN` to its absolute path when it is outside PATH. Omitting `--web` still stages the sign-in pages. The [image](../../../deployment/Containerfile) has no shell or package manager.

```bash
npm ci --prefix platform/web
cargo run --locked -p sillok-pack -- relay --web
relay=(docker compose --env-file "$conf/compose.env" -f deployment/compose.yaml -f deployment/compose.postgres.yaml)
"${relay[@]}" config --quiet
"${relay[@]}" build relay
"${relay[@]}" up -d --wait postgres
"${relay[@]}" run --rm -T migrate
"${relay[@]}" exec -T --user postgres postgres bash -ec '
  export PGPASSWORD="$(cat /run/secrets/migration_password)"
  exec psql -X -v ON_ERROR_STOP=1 -U sillok_migrator -d sillok -f /opt/sillok/grants.sql'
(set -o noclobber && "${relay[@]}" run --rm -T bootstrap >"$conf/first-enrollment")
"${relay[@]}" up -d --no-build relay
```

Supply `first-enrollment` to the initial administrator through a protected channel. Do not put it in a URL, shell argument or log. Start account enrollment from the application. The one-time administrator invitation lasts one hour. A new administrator token can only be issued before the first account exists. Ordinary account invitations last 24 hours. Archive membership needs a separate owner grant.

The [PostgreSQL overlay](../../../deployment/compose.postgres.yaml) starts a pinned PostgreSQL 19 server with checksums, SCRAM authentication and no network interface. Only the private socket volume is shared with clients. The named data volume is persistent. Never remove it during an upgrade. The base setup uses a bounded process-local page cache. For an independent socket-only cache, append `-f deployment/compose.valkey.yaml` to the array before running Compose. See [backend selection, memory limits and failure behavior](repositories.md). Start Valkey with the database or let the relay dependency start it. No cached data is required for recovery.

## Serving web assets

The packager optimizes the WASM development build, strips symbol and producer sections, and creates Brotli and gzip variants of hashed JS, CSS and WASM. Deploy the complete directory atomically. The relay uses [ServeDir negotiation](https://docs.rs/tower-http/latest/tower_http/services/struct.ServeDir.html#method.precompressed_br) to select a file. If a static host serves these files, serve the canonical URL with its original MIME type, `Vary: Accept-Encoding` and the appropriate `Content-Encoding`. Retain an identity representation. Only content-hashed assets under `/assets/` get a long immutable lifetime. Keep `/signin/`, API responses and URLs containing a query out of shared caches.

The offline manifest uses canonical URLs. Changes to the entry document, icons, install manifest, bundled code or service worker produce a fresh cache. Each worker completes its installation before activation and waits for older clients to close. A failed installation leaves the previous working version available. The standalone example has its own build output. Keep it on a separate origin from personal data.

## Network and service operation

- **Ingress** defaults to `127.0.0.1:8443` on TCP and UDP. Set `SILLOK_BIND` and `SILLOK_PORT` before all Compose commands for a different binding. Use direct TLS or pass through the encrypted connection to preserve server-side group enforcement. Retain the original authority. The relay checks the canonical host and browser origin and rate-limits the actual peer. A proxy that changes the source address shares that limit across users. Public access needs a deliberate firewall and routing decision.
- **Transport** uses TLS 1.3. `SILLOK_TLS=strict` requires a supported hybrid exchange. `compatible` also allows classical groups. There is no automatic downgrade from strict. Check the real client and server handshake. Test the independent `SILLOK_DATABASE_TLS` policy on external PostgreSQL. The socket overlay accepts only Unix hosts. Network DSNs must use a certificate-matching name and a trusted chain. Use `SILLOK_DATABASE_CA` for a private trust bundle. It replaces the public trust roots on that connection.
- **Live updates** use SSE over HTTP/2 by default. Preserve streaming on `GET /v2/events`. Disable response buffering and compression delays and allow long-lived streams on any terminating proxy. WebTransport also needs UDP on the TLS port. Ordinary uploads and catch-up always use HTTPS. Test a real sign-in and edit from two clients.
- **Health** returns 204 at `/health/live` for a responding process, `/health/events` for a ready publisher and `/health/ready` for publisher and database readiness. Check all three with a TLS client capable of the configured mode. Check [structured diagnostics](logging.md) for cache failure, credential cleanup and slow request counters. A working liveness route alone cannot prove sync works.
- **Upgrades** require a verified backup. Stop the relay, leave PostgreSQL running, stage and build the replacement, run `migrate`, reapply the grants and restart the relay. Keep the enrollment step out of upgrades. Check health, authentication, an encrypted edit and reconnect. Only one publisher owns the PostgreSQL advisory lock. Losing its session stops the service. Avoid transaction-pooling proxies for that connection.

## Same-host connections

The CLI and desktop already use a private Unix socket to talk to their helper on Linux and macOS. Windows uses a named pipe. The PostgreSQL and Valkey overlays use their own sockets. Relay ingress is independently selectable.

| Relay process | TCP and UDP | Unix socket |
| --- | --- | --- |
| `SILLOK_LISTEN=127.0.0.1:8443` | Loopback | None |
| Set `SILLOK_LISTEN` and `SILLOK_LISTEN_SOCKET=/run/sillok-relay/relay.sock` | Configured address | Enabled |
| Set `SILLOK_LISTEN_SOCKET` and omit `SILLOK_LISTEN` or set it to `off` | Disabled | Enabled |

The relay requires at least one listener. Use an absolute path inside a dedicated directory owned by the service user. Reserve the socket and its adjacent `.lock` file. Mode 0700 keeps the socket owner-only. Mode 0750 allows a trusted local proxy or helper in the same group to connect to a 0660 socket. Keep the runtime directory out of writable shared trees, avoid symlinks and ensure the socket inherits the intended group. The relay refuses a second owner. On restart it checks its lock and recorded device and inode before reclaiming a stale socket. Directory permissions matter on platforms with different [socket permission semantics](https://man7.org/linux/man-pages/man7/unix.7.html).

Set `SILLOK_SERVICE_SOCKET` on the process that **starts the helper** to its local path. Set `SILLOK_SERVICE_CA` to a PEM file for a private CA. Lock the vault and restart the helper after changing either. The service address remains the canonical HTTPS origin, including the port. The [native connector](https://docs.rs/reqwest/latest/reqwest/struct.ClientBuilder.html#method.unix_socket) carries verified TLS over the socket. HTTP/2 requests and SSE stay on it even when QUIC was previously selected. An unavailable socket cannot silently select a TCP or UDP connection. The local path is absent from synchronized data. Existing encrypted Git mirrors are independent.

Browser sign-in and browser clients still require the canonical HTTPS address. For a socket-only service, route that name to a TLS passthrough proxy with this socket as its upstream. Desktop sign-in uses a temporary loopback callback. All traffic entering the socket shares a source rate limit. The application ignores forwarded IP headers. Use a direct listener for per-IP enforcement, and keep the optional WebTransport UDP port only on the network listener.

For Compose, create an owner-only directory on the host with the configured uid and gid, and export its absolute path as `SILLOK_SOCKET_DIR`. Append `-f deployment/compose.socket.yaml` for both endpoints. Append `-f deployment/compose.socket-only.yaml` **after** that overlay to remove the published ports and disable the network listeners. Use the same files in the same order for every command. Check the merged configuration before starting.

```bash
curl --fail --noproxy '*' --http2 --tlsv1.3 --unix-socket "$SILLOK_SOCKET_DIR/relay.sock" \
  --cacert /path/to/ca.pem --output /dev/null --write-out '%{response_code} h%{http_version}\n' \
  https://tasks.example.org/health/ready
```

Expect `204 h2` with a client that supports the configured key exchanges. A socket-only deployment can still reach external providers if enabled separately.

## External PostgreSQL and systemd

For a manual host see [PostgreSQL and systemd setup](manual-deployment.md#postgresql). Use the [base Compose file](../../../deployment/compose.yaml) without the database overlay, or stage the executable and assets for the [systemd unit](../../../deployment/sillok-relay.service) and adapt [relay.conf](../../../deployment/relay.conf.example). For the latter, protect each host credential and have systemd load the runtime DSN, account key, TLS key and chain. Run migration and bootstrap separately.

1. Provision a dedicated `sillok` database on PostgreSQL 18 or newer with an up-to-date [supported minor](https://www.postgresql.org/support/versioning/). Execute [roles.sql](../../../deployment/postgresql/roles.sql) once as the database administrator. Configure independent login credentials. Keep administrator access away from the application.
2. Place complete PostgreSQL connection strings in the separate files `migrator.dsn` and `runtime.dsn`. External endpoints replace the generated socket DSNs. Do not expose credentials through process arguments. A private CA file must also be mounted in every service using that connection.
3. Run `sillok-relay migrate` with `SILLOK_MIGRATION_URL_FILE`. Apply [grants.sql](../../../deployment/postgresql/grants.sql) as `sillok_migrator`. Configure `SILLOK_DATABASE_URL_FILE` for `bootstrap` and `serve` only. The service rejects an administrator, an unprotected stream table, a pending recovery or a pre-18 database.
4. For an external relay build, include `--features quic,valkey` if required. Keep the application assets and image on the same revision. Check the unit with `systemd-analyze verify` on its destination before activation.

## Optional push providers

[Standalone deployment](manual-deployment.md#optional-mobile-and-browser-push) covers OpenRC and systemd. For Compose append only the desired overlays to the same `relay` array used for deployment. `configure` generates a separate `push.secret`. Store the selected provider files in the same protected credential directory and grant read access to the relay container UID. The overlays mount the files only into the serving container. Administrators can combine all three. A deployment without overlays sends no background signals.

| Overlay | Files alongside `push.secret` | Operator settings |
| --- | --- | --- |
| [APNs](../../../deployment/compose.apns.yaml) | `apns.p8` | Export `SILLOK_APNS_TEAM`, `SILLOK_APNS_KEY_ID`, `SILLOK_APNS_TOPIC` and `SILLOK_APNS_ENVIRONMENT` matching the signed app. |
| [FCM](../../../deployment/compose.fcm.yaml) | `firebase.json` | Use a restricted service account from the same project as the [Android client](../../design/fe/mobile.md#mobile-wake-signals). |
| [Web Push](../../../deployment/compose.webpush.yaml) | `vapid.pem` | Export `SILLOK_VAPID_CONTACT` as a `mailto:` or HTTPS URI. |

For example, to enable Android wake signals on an already provisioned relay, prepare the Firebase file and update the service with the same project, image and database options. Preserve the overlay on subsequent starts.

```bash
relay+=(-f deployment/compose.fcm.yaml)
"${relay[@]}" config --quiet
"${relay[@]}" up -d --no-deps --no-build relay
```

`SILLOK_PUSH_TLS` defaults to `strict`. Test OAuth and provider compatibility before relying on delivery. Check the startup log for the selected provider flags, then verify registration, opt-out and delivery with a consented test account on each target device. Provider acceptance alone does not establish notification delivery.

## Scheduled Git snapshots

The [server backup job](git-backup.md) can use the existing private logs repository under `encrypted/sillok-server-v1/` on `main` by default. It includes shared streams, accounts and authentication state. The relay receives no Git credentials. Run the host job every 15 minutes with Cronie or systemd. Keep the base backup and WAL procedures below for point-in-time recovery.

For the Compose database, place the socket in a dedicated host directory by appending the [backup overlay](../../../deployment/compose.backup.yaml) after `compose.postgres.yaml`. Do this before the first `up`. On an existing installation, plan a restart of PostgreSQL and all three clients, preserve the existing data volume and reuse the exact Compose project and overlays. The mount changes how clients find the socket. It exposes no TCP port. Keep the socket under a parent traversable only by administrators and the backup user. The container may change the mode and owner of the child mount.

```bash
export SILLOK_PG_SOCKET_DIR=/var/lib/sillok-sockets/pg
sudo install -d -o root -g sillok-backup -m 0750 /var/lib/sillok-sockets
sudo install -d -m 0700 "$SILLOK_PG_SOCKET_DIR"
relay+=(-f deployment/compose.backup.yaml)
"${relay[@]}" config --quiet
```

Use the `relay` command array above including this overlay for normal provisioning. After the first healthy start, apply `deployment/postgresql/backup.sql` once using the database administrator. The Compose server accepts only local SCRAM logins. Set a unique password interactively and enable `sillok_backup` after the grants are in place. Use the matching host PostgreSQL 19 tools and pass `--postgres-socket "$SILLOK_PG_SOCKET_DIR" --pgpass /etc/sillok-backup/pgpass` to the backup utility. Use a separate copy of `account.key` owned by the backup user. Keep Docker access and administrator credentials out of the job.

## Encrypted base backup

Back up PostgreSQL and protect the separate account key, DNS, database credentials and TLS material. Keep decryption identities offline. A client [vault backup](recovery.md) restores different material. Preserve the independent operator audit trail required to review changes to accounts, memberships and factors after a restore.

This example uses [pg_basebackup](https://www.postgresql.org/docs/current/app-pgbasebackup.html) in the single-tablespace Compose installation and [age](https://github.com/FiloSottile/age) with an independently verified recipient file. Use a separate encrypted backup volume. The account key and age identity do not belong next to the ciphertext. Authenticate the backup source and its inventory independently. Anyone with the public recipient can create a new encrypted file.

```bash
set -euo pipefail
umask 077
backup=/backups/sillok/unique-snapshot.tar.age
recipient=/etc/sillok/backup-recipients
test ! -e "$backup"
(set -o noclobber
 "${relay[@]}" exec -T --user postgres postgres bash -ec '
   export PGPASSWORD="$(cat /run/secrets/admin)"
   exec pg_basebackup -U postgres -w --format=tar -X fetch --manifest-checksums=SHA256 --pgdata=-' |
   age -R "$recipient" >"$backup.partial")
ln "$backup.partial" "$backup"
rm "$backup.partial"
```

A failed pipeline leaves a partial file. The `fetch` mode needs enough WAL retained throughout the copy. For continuous recovery, configure [encrypted WAL archiving](wal-archive.md) before taking the backup and monitor archive lag, continuity, space and failed checkpoints. A periodic base backup by itself cannot satisfy a 15-minute loss target. Measure time through owner reconciliation, including unresponsive owners, when assessing a two-hour restoration objective.

## Restoring a relay

**Restore to an isolated cluster.** Keep the source intact. Freeze traffic and preserve newer WAL, account security changes and owner device histories before cutover. Never run the fence on a live primary. The following Bash commands use the same image tag, deployment credential directory and trusted snapshot as above. Use a fresh directory per drill. The [standalone recovery project](../../../deployment/compose.recovery.yaml) contains only PostgreSQL and the network-disabled utility. It has independent data and socket volumes. It requires Compose with [`!override` support](https://docs.docker.com/reference/compose-file/merge/).

```bash
set -euo pipefail
umask 077
unset COMPOSE_PROJECT_NAME SILLOK_RECOVERY_PROJECT SILLOK_RECOVERY_SECRETS
temporary=/srv/private/sillok-restore-new
identity=/offline/backup-identity
cargo run --locked -p sillok-pack -- configure-recovery --directory "$temporary"
offline=(docker compose --env-file "$conf/compose.env" --env-file "$temporary/recovery.env" -f deployment/compose.recovery.yaml)
"${offline[@]}" --profile admin config --quiet
age -d -i "$identity" "$backup" |
  "${offline[@]}" run --rm -T --no-deps --user postgres --entrypoint bash postgres -ec '
    umask 077
    test ! -e "$PGDATA"
    mkdir -p "$(dirname "$PGDATA")"
    mkdir "$PGDATA"
    tar --no-same-owner -xf - -C "$PGDATA"
    pg_verifybackup "$PGDATA"'
```

Stop if either command fails. [pg_verifybackup](https://www.postgresql.org/docs/current/app-pgverifybackup.html) checks the manifest and required WAL. A successful result still needs a startup and application drill. If applying later archived WAL, [select and recover to a verified point](wal-archive.md#recover-to-an-explicit-position) on the isolated cluster before fencing. Check the selected recovery point, time and database identity. Never allow two primaries to publish.

```bash
"${offline[@]}" up -d --wait postgres
admin=("${offline[@]}" exec -T --user postgres postgres bash -ec '
  export PGPASSWORD="$(cat /run/secrets/admin)"
  exec psql -X -v ON_ERROR_STOP=1 -U postgres -d sillok "$@"' --)
"${admin[@]}" -f /opt/sillok/recovery.sql -f /opt/sillok/recovery-password.sql
"${offline[@]}" run --rm -T recovery restore-fence
"${offline[@]}" run --rm -T recovery restore-list >"$temporary/pending"
```

[The temporary role](../../../deployment/postgresql/recovery.sql) needs [row security bypass](https://www.postgresql.org/docs/current/ddl-rowsecurity.html) to account for every archive. On the isolated cluster it can verify the prefix, append encrypted suffixes, change generations and invalidate restored access. It cannot read password, passkey or OTP records. The Compose password expires in 24 hours. For external PostgreSQL provision the role on a dedicated restore, set its password with `\password sillok_recovery`, enable login temporarily and point `SILLOK_RECOVERY_URL_FILE` to that DSN. The utility rejects normal application and administrator credentials.

1. **Fence once.** It revokes live sessions, deletes restored account recovery codes, unused invitations, pending challenges, push endpoints and acknowledgements. It records one pending repair per stream. A blocked restore resumes with `restore-list`. Never clear the maintenance flag manually. The first page holds up to 256 IDs.
2. **Obtain an owner proof.** For each ID run `"${offline[@]}" run --rm -T recovery restore-challenge "$stream" >"$temporary/$stream.json"`. Transfer the challenge on an authenticated channel. An authorized owner with a trusted local history runs `sillok --standalone vault repair-relay CHALLENGE --output REPAIR` offline while the helper is locked. The device checks the scope, roster, generation, original prefix and acknowledged tail. The administrator receives only the signed repair and encrypted suffix.
3. **Apply.** Place the reply in a protected directory under an absolute path readable by the utility UID. Mount only that file with `"${offline[@]}" run --rm -T -v "$reply:/repair:ro" recovery restore-apply /repair`. Check exit status. Mismatched keys, incompatible membership, a missing prefix or tampering require investigation. Keep pending data offline and locate a newer valid backup or trusted owner. Rerun `restore-list` until its successful output is empty.
4. **Reconcile security.** A snapshot may restore a revoked device, removed passkey, prior password or an older account status. Verify these against independent post-backup evidence, disable uncertain accounts and reconcile discarded revocations before network access. Expire the prior OTP replay window. Users must authenticate again and choose **Replace recovery codes**. A lost factor may require recovery from a later trusted backup. Restoring the archive alone does not repair a lost account key.
5. **Retire the role.** Run `"${admin[@]}" -f /opt/sillok/recovery-end.sql` after the last command exits. Confirm the role is absent. Stop the isolated postmaster with `"${offline[@]}" down`, preserving its named volume. Retire the temporary credentials. Use the same role teardown for an abandoned drill.
6. **Cut over deliberately.** Confirm the original publisher is stopped and the repaired cluster has the intended identity. Attach the normal deployment to the verified recovered data volume or promote the external database. Check the account key and health, then reauthenticate a small group and compare recovered cursors, membership boundaries, new writes and notifications. Retain the original and verified backup through acceptance.

The disposable `sillok-lab exercise` path forks a physical backup without touching an installed server. It checks database permissions, blocked startup, rejection of a participant and corrupt repair, successful owner repair, replay rejection, code invalidation and the different resumed histories of an owner and a later joiner.
