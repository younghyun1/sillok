# Installing the standalone Sillok relay

The host archive contains the TLS relay, an offline configuration tool, a Git backup utility, the sign-in page, PostgreSQL setup files and optional OpenRC, Cronie and systemd definitions. The full web app is included when packaged with `--web`. The target needs PostgreSQL 18 or newer and a certificate for a stable HTTPS name. Valkey and systemd are optional. This is an unsigned development build. Verify the archive's provenance before using it. Use disposable data for evaluation.

## Unpack and configure

Use the archive for the target CPU and OS. The Linux binaries are static. Run the following Bash commands from the extracted directory as the deployment operator. The tools never install services, create OS accounts, modify PostgreSQL or request a certificate. Keep settings and backups outside the application tree. On the build machine, `cargo run --locked -p sillok-pack -- relay --manual --web` creates the archive in `target/host`.

```bash
set -eu
umask 077
base="$PWD"
cfg="$HOME/.config/sillok-relay"
pgsocket=/var/run/postgresql
pgport=5432
mkdir -p "$HOME/.config"
"$base/bin/sillok-setup" --directory "$cfg" --origin https://tasks.example.org:8443 \
  --postgres-socket "$pgsocket" --postgres-port "$pgport" --assets "$base/web"
install -m 0400 /path/to/fullchain.pem "$cfg/relay-chain.pem"
install -m 0400 /path/to/private-key.pem "$cfg/relay-key.pem"
```

Replace the example origin, TLS file paths and any host-specific paths. The origin has no trailing slash. Device credentials and passkeys depend on the hostname. Use the socket directory reported by PostgreSQL, often `/tmp` on macOS. Setup refuses an existing directory. Keep the independent `account.key` with the encrypted database backup under separate access controls. Never reinitialize that key when upgrading.

The default listener is `127.0.0.1:8443`. Use `--listen 192.0.2.10:8443` for a specific interface, or `--socket /run/sillok-relay/relay.sock` for socket-only service. Specifying both enables both. Set `--valkey-socket /run/sillok-valkey/pages.sock` during setup to generate the optional cache credential and ACL. All socket directories must already exist when the services start.

## PostgreSQL

Use a dedicated database. Apply `postgresql/roles.sql` once as a database administrator. It creates restricted logins and revokes public access. Run these commands in a PostgreSQL administrator shell on the database host, with `pgsocket` and `pgport` set as above. Do not reuse an existing database called `sillok`.

```bash
psql -X -h "$pgsocket" -p "$pgport" -d postgres -v ON_ERROR_STOP=1 -c 'CREATE DATABASE sillok'
psql -X -h "$pgsocket" -p "$pgport" -d sillok -v ON_ERROR_STOP=1 -f postgresql/roles.sql
```

The generated DSNs use [peer authentication](https://www.postgresql.org/docs/current/auth-peer.html). Use different OS identities for deployment and runtime. Replace `sillok-ops` and `sillok-relay` with the actual OS users. Put the following rule in `pg_hba.conf` before any broader rule matching the same database and roles. Preserve administrator access.

```text
local  sillok  sillok_migrator,sillok_runtime  peer  map=sillok_host
```

Add the corresponding [username map](https://www.postgresql.org/docs/current/auth-username-maps.html) to `pg_ident.conf` and reload PostgreSQL. Each row grants its OS account access to one database user. If evaluating in an isolated cluster under one unprivileged OS account, both rows can use that account for the duration of the exercise. Production installations should keep them separate.

```text
sillok_host  sillok-ops    sillok_migrator
sillok_host  sillok-relay  sillok_runtime
```

As the deployment operator, migrate and grant only the required runtime permissions. These commands must succeed before startup. Only the migration command uses `migrator.dsn`.

```bash
SILLOK_DATABASE_TLS=unix SILLOK_MIGRATION_URL_FILE="$cfg/migrator.dsn" \
  "$base/bin/sillok-relay" migrate
psql -X -h "$pgsocket" -p "$pgport" -U sillok_migrator -d sillok \
  -v ON_ERROR_STOP=1 -f "$base/postgresql/grants.sql"
```

For an existing network database, supply complete, separate service DSNs in the two private files and use `SILLOK_DATABASE_TLS=strict` for every relay command and in `relay.conf`. Configure `SILLOK_DATABASE_CA` for a private root. A compatible TLS 1.3 mode is an explicit opt-in. Provision that server's authentication using its administrative tooling and restrict access by source. Supply equivalent verified connection options and a protected password file to `psql`. Never put a connection password in process arguments. Keep the long-lived publisher connection out of transaction pooling.

## Foreground operation

Use the runtime OS identity. For separate accounts, copy only `runtime.dsn`, `account.key`, the two PEM files, `relay.conf`, `foreground.env` and optionally `valkey.secret` to a directory owned by that user with mode 0700. Preserve mode 0400 on the files. Adjust paths in `foreground.env` if the runtime directory differs. The runtime needs read access to the installed `web` tree. Do not give it the migration login.

The following two files are generated shell assignments. Inspect them before sourcing and keep them writable only by the operator. Use a clean shell free of inherited service variables. Run `bootstrap` once, before the first account exists. The enrollment token goes to a new private file. Store it securely and remove it after initial enrollment.

```bash
umask 077
set -a
. "$cfg/relay.conf"
. "$cfg/foreground.env"
set +a
(set -C && "$base/bin/sillok-relay" bootstrap >"$cfg/first-enrollment")
"$base/bin/sillok-relay" serve
```

On subsequent starts omit `bootstrap`. The relay writes structured JSON diagnostics to stderr for a supervisor to collect. A normal interrupt or SIGTERM stops admission and drains requests and accepted writes. Only one publisher can own a database at a time.

## Optional Gentoo OpenRC service

Use this in place of the systemd installation. Create a dedicated `sillok-relay` system user and group with no interactive login. Apply the PostgreSQL mapping above. Generate `relay.conf` with `--assets /usr/local/share/sillok/web` and the intended listen options, for example `--socket /run/sillok-relay/relay.sock`. Use the active PostgreSQL socket directory. Confirm that `/usr/bin/logger` reaches system logging. The supplied [OpenRC supervisor](https://github.com/OpenRC/openrc/blob/master/supervise-daemon-guide.md) runs the relay in the foreground and creates its private runtime directory.

Run these first-install commands from the extracted archive. Keep `cfg` and `base` set as above. Use a clean shell. Inspect the generated `openrc.conf` before installing it. OpenRC reads it as root, so only trusted shell assignments belong here.

```bash
sudo install -D -m 0755 "$base/bin/sillok-relay" /usr/local/libexec/sillok-relay
sudo install -d -m 0755 /usr/local/share/sillok
sudo cp -R "$base/web" /usr/local/share/sillok/web
sudo chmod -R a+rX /usr/local/share/sillok/web
sudo install -d -o root -g sillok-relay -m 0750 /etc/sillok
sudo install -o root -g sillok-relay -m 0440 "$cfg"/{account.key,runtime.dsn,relay-chain.pem,relay-key.pem} /etc/sillok/
sed 's/^SILLOK_/export SILLOK_/' "$cfg/relay.conf" >"$cfg/openrc.conf"
cat "$cfg/openrc.conf"
```

After review, install the root-owned service files. Run the bootstrap command only for a new deployment with no enrollment token. The redirection creates an operator-owned token outside the service logs. PostgreSQL must be ready before bootstrap.

```bash
sudo install -o root -g root -m 0600 "$cfg/openrc.conf" /etc/conf.d/sillok-relay
sudo install -o root -g root -m 0755 "$base/sillok-relay.openrc" /etc/init.d/sillok-relay
(set -C && sudo -u sillok-relay env SILLOK_DATABASE_TLS=unix \
  SILLOK_DATABASE_URL_FILE=/etc/sillok/runtime.dsn \
  /usr/local/libexec/sillok-relay bootstrap >"$cfg/first-enrollment")
sudo rc-service sillok-relay start
sudo rc-service sillok-relay status
```

Confirm readiness and enrollment before adding `sudo rc-update add sillok-relay default`. For a socket-only deployment, run the local health check under the service identity. A proxy needs explicit directory traversal and socket access under a dedicated group. Keep the socket directory writable only by the relay. For tiered caching add a protected `SILLOK_VALKEY_PASSWORD_FILE` export to the root-owned configuration. Keep migration credentials and Git access out of this service.

## Optional mobile and browser push

The base service has no push worker. Configure only the providers in use. For a new installation, `sillok-setup --prepare-push` with the existing setup arguments also creates a private `push.secret` for endpoint encryption. For an existing installation, provision a new independent 32-byte CSPRNG secret encoded as unpadded base64url if one does not already exist. Preserve that key across upgrades. Reusing `account.key` is rejected. Never place provider credentials in the web assets, source tree or logs.

| Provider | Private file | Additional settings |
| --- | --- | --- |
| Apple | `apns.p8`, the APNs signing key | `SILLOK_APNS_TEAM`, `SILLOK_APNS_KEY_ID`, `SILLOK_APNS_TOPIC` matching the signed bundle ID, and `SILLOK_APNS_ENVIRONMENT` set to `sandbox` or `production` |
| Android FCM | `firebase.json`, the messaging service account for the app's Firebase project | Use the FCM build with matching public app settings and installation ID registration. Standalone has no Firebase SDK. |
| Browser | `vapid.pem`, a P-256 PKCS#8 private key | `SILLOK_VAPID_CONTACT` with a `mailto:` or HTTPS contact URI |

**OpenRC.** Install `push.secret` and the selected provider files under `/etc/sillok` as root with group `sillok-relay` and mode 0440. In the root-owned `/etc/conf.d/sillok-relay` export `SILLOK_PUSH_KEY_FILE=/etc/sillok/push.secret` and only the selected paths from `SILLOK_APNS_KEY_FILE=/etc/sillok/apns.p8`, `SILLOK_FCM_ACCOUNT_FILE=/etc/sillok/firebase.json` and `SILLOK_VAPID_KEY_FILE=/etc/sillok/vapid.pem`. Export their additional settings from the table. For foreground deployment set the same variables with paths readable by that account.

**Systemd.** Install the same secret files as root with mode 0400. Put the non-secret settings in `/etc/sillok/relay.conf`. Install `sillok-relay-push.conf` and the selected `sillok-relay-apns.conf`, `sillok-relay-fcm.conf` or `sillok-relay-webpush.conf` files under `/etc/systemd/system/sillok-relay.service.d/`. Reload the unit before restarting.

Keep `SILLOK_PUSH_TLS=strict` unless the operator explicitly accepts classical TLS 1.3 for outbound provider requests with `compatible`. The provider and OAuth endpoints must support the selected policy. Check the startup log for the intended providers. Enroll a test device with explicit consent. Foreground synchronization and native reminders continue without a successful wake. The backup job can escrow `push.secret` separately. Reprovision external provider credentials during recovery.

## Scheduled Git backups

Use the separate `bin/sillok-backup` tool and [backup and recovery guide](git-backup.md) for either supervisor. The archive includes a 15-minute Cronie entry, systemd timer, service unit and `postgresql/backup.sql`. Verify a complete restore before enabling one scheduler. Retain separate physical database backups and the original account secret.

## Optional systemd service

Install the binary at `/usr/local/libexec/sillok-relay` and the matching web directory at `/usr/local/share/sillok/web`. Set `SILLOK_ASSETS` in `relay.conf` to that installed directory. Use a dedicated local system user named `sillok-relay` so PostgreSQL can resolve the peer. The supplied unit can use this existing identity. Keep private files root-owned. The unit uses [systemd credentials](https://www.freedesktop.org/software/systemd/man/latest/systemd.exec.html#Credentials) to expose only the serving credentials.

```bash
sudo install -D -m 0755 "$base/bin/sillok-relay" /usr/local/libexec/sillok-relay
sudo install -d -m 0755 /usr/local/share/sillok
sudo cp -R "$base/web" /usr/local/share/sillok/web
sudo chmod -R a+rX /usr/local/share/sillok/web
sudo install -d -m 0700 /etc/sillok
sudo install -m 0400 "$cfg"/{account.key,runtime.dsn,relay-chain.pem,relay-key.pem,relay.conf} /etc/sillok/
sudo install -m 0644 "$base/sillok-relay.service" /etc/systemd/system/
sudo systemd-analyze verify /etc/systemd/system/sillok-relay.service
sudo systemctl daemon-reload
sudo systemctl enable --now sillok-relay
```

These are first-install commands. The runtime directory `/run/sillok-relay` is private. A proxy using a different user needs a dedicated group, matching group ownership of the socket, and a service override setting `RuntimeDirectoryMode=0750` and `Group=` to that group. Never grant write access to the socket directory. Bootstrap separately with the runtime identity as above or a one-shot service using the same runtime credential.

## Optional Valkey

Keep PostgreSQL as the authority. The in-process cache is the default. Set `SILLOK_PAGE_STORE=postgres` to bypass the page cache. A dedicated Valkey instance supports `valkey` or `tiered`. The generated `valkey.acl` contains a password hash and grants only the page key range and required commands. Give the Valkey user the ACL and the relay its separate `valkey.secret`.

Use `valkey.conf.example` as a template. Create a dedicated runtime directory for Valkey with owner write access and group traversal. Give the relay group access to its socket. Set the ACL and socket paths to match the installation. Start `valkey-server /path/to/valkey.conf` under the Valkey user. With systemd, install the relay secret as `/etc/sillok/valkey.secret` and copy `sillok-relay-valkey.conf` to `/etc/systemd/system/sillok-relay.service.d/valkey.conf`. Add the Valkey socket group via `SupplementaryGroups=` if needed. Reload the unit before starting. The service still works when the cache process is unavailable.

## Check the installation

Use a TLS 1.3 client supporting hybrid key exchange. The health endpoint returns 204. For socket-only ingress, include `--unix-socket /path/to/relay.sock`. Use a CA bundle with `--cacert` when appropriate. Preserve the canonical HTTPS hostname.

```bash
curl --fail --noproxy '*' --tlsv1.3 --http2 --output /dev/null \
  --write-out '%{response_code} h%{http_version}\n' https://tasks.example.org:8443/health/ready
```

Set `SILLOK_SERVICE_SOCKET` and optionally `SILLOK_SERVICE_CA` before launching a co-located helper. Relaunch after locking the vault to change routes. Browsers need the canonical HTTPS origin, including for native sign-in. Use direct TLS or a TLS passthrough proxy to the Unix socket, with HTTP/2 and streaming enabled. Socket clients share one source budget. Never trust forwarded IP headers. Serve WebTransport only through the configured UDP listener.

Use the one-time enrollment token, set up a passkey or password and authenticator, save the recovery material and verify synchronization between two disposable profiles. Check offline edits, reconnect and revocation before any pilot.

## Upgrade and removal

Verify a restorable encrypted PostgreSQL backup and the independent account key before changing versions. Retain the old bundle. Stop the publisher, install the new binary and matching assets in a fresh location, migrate and reapply the matching grants. Update `SILLOK_ASSETS`, restart and verify readiness and a signed edit. Skip setup, role creation and bootstrap. A rollback after a schema change may require restoring a matching database backup and reconciling device state. Never point an older binary at an incompatible schema.

After a web upgrade, keep the previous content-hashed assets available for open tabs. The offline worker waits for its previous clients to close. To bypass a cached entry page while online, visit `/?update=latest` on the same HTTPS origin. The app removes the query before the next offline reload. Allow the new worker to finish installing and close all tabs and installed app windows before testing an offline restart. Preserve site data, which holds the browser's keys and any unsynced edits.

Check [browser vault compatibility](sqlite-store.md) before reverting the web client. Releases with the original 32 MiB vault limit cannot open a version 2 vault or its export. Keep a compatible client available for recovery.

For removal, suspend the backup scheduler, stop and disable the service, remove its supervisor configuration and retire the executable and web tree. Preserve the database, account key, device recovery material and backups unless separately authorized to destroy them.
