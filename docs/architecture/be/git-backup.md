# Encrypted server backups to Git

Use this job to recover the entire Sillok database, including shared lists. It runs independently of client sync and relay availability. The default schedule checks every 15 minutes, even while the relay is healthy. Each successful change creates one complete recovery point at `encrypted/sillok-server-v1/<commit>/` on `main` by default. An unchanged database and unchanged keys refresh the local receipt without adding a commit. Each publication links the signed snapshot as a parent and preserves the other directories.

## What survives host loss

| Material | Recovery source |
| --- | --- |
| Accounts, authentication records, membership, shared and private streams, operations, cursors, schema and audit history | A consistent [PostgreSQL custom archive](https://www.postgresql.org/docs/current/app-pgdump.html) of the dedicated `sillok` database |
| Original account secret and optional push wrapping key | Separate encrypted objects in the same revision under an independent escrow recipient |
| Signing trust and rollback detection | A trusted copy of `backup.pub` and a recorded commit ID kept outside the repository |
| Deployment | Preserve the HTTPS origin, software version, SQL scripts, OS account mapping and infrastructure configuration. Reissue TLS and provider credentials separately. |
| Device-only data, unsubmitted edits and archive decryption keys | Independent client backups, device recovery material and trusted devices |

Keep encrypted base backups and continuous WAL archiving for point-in-time recovery. Logical dumps exclude cluster-wide roles, operating system files, caches and changes made after the snapshot. A successful upload does not establish that the service can be recovered. Perform the isolated restore below before relying on this job. The backup protocol still needs independent security review.

## Prepare two offline recovery keys

Use the [reference age tools](https://github.com/FiloSottile/age/releases/tag/v1.4.0) version 1.4.0 or newer. Verify downloaded binaries against the publisher's [Sigsum proof](https://github.com/FiloSottile/age/blob/v1.4.0/SIGSUM.md). Generate these identities under separate custody on trusted offline storage. The commands show both roles for clarity.

```bash
umask 077
age-keygen -o database.identity
age-keygen -y -o database.pub database.identity
age-keygen -o escrow.identity
age-keygen -y -o escrow.pub escrow.identity
```

Give the publisher only the two `.pub` files. Verify the recipients out of band before first use. The tool accepts two distinct canonical `age1pq1` recipients. Anyone with both private identities and repository access can recover sensitive account material. A compromised publisher can read the live database and account secret and sign future snapshots. Protect it accordingly.

## Prepare the host

Use the host archive from `cargo run --locked -p sillok-pack -- relay --manual --web`. Run these Bash examples from the extracted directory on a fresh Linux installation. Set `base` to that directory and `cfg` to the deployment's private credential directory. Create a dedicated unprivileged OS user and group named `sillok-backup` with no interactive login. Use trusted system executables for Git, OpenSSH, age, `pg_dump` and `pg_restore`. Match the PostgreSQL client major version to the server. PostgreSQL 18 and 19 with Zstandard support are exercised. If age is absent, install the verified executable at `/usr/local/libexec/sillok-tools/age` with root ownership and mode 0755.

```bash
set -euo pipefail
umask 077
base="$PWD"
job=/usr/local/libexec/sillok-backup
etc=/etc/sillok-backup
state=/var/lib/sillok-backup
sudo install -D -m 0755 "$base/bin/sillok-backup" "$job"
sudo install -d -o sillok-backup -g sillok-backup -m 0700 "$etc" "$state"
sudo install -o sillok-backup -g sillok-backup -m 0400 "$cfg/account.key" "$etc/account.key"
sudo install -o sillok-backup -g sillok-backup -m 0400 /path/to/{database.pub,escrow.pub} "$etc/"
sudo -u sillok-backup ssh-keygen -q -t ed25519 -N '' -C sillok-backup -f "$etc/deploy"
```

Keep paths absolute, private and outside Git. Do not use symlinks for secrets or state. When push is configured, copy the current `SILLOK_PUSH_KEY_FILE` to `$etc/push.key` with the same ownership and permissions as the account key. Supply `--push-key "$etc/push.key"` during initialization. Update the protected copy when rotating this key. Never supply an APNs signing key or a Firebase service account here.

Verify that the existing destination is private. Add only `deploy.pub` as a [write-enabled deploy key](https://docs.github.com/en/authentication/connecting-to-github-with-ssh/managing-deploy-keys) to that repository. The key has repository-wide write access. Allow the writer to fast-forward the selected branch. Block force pushes and deletion. Review any workflows triggered by new pushes. Pin the host key in `$etc/known_hosts` using an authenticated source such as [GitHub's published keys](https://docs.github.com/en/authentication/keeping-your-account-and-data-secure/githubs-ssh-key-fingerprints). Never accept an unverified first connection. The dedicated-key path ignores the login's SSH agent and personal configuration.

## Grant database access

Start the migrated relay once and check readiness to establish the account binding. Apply `postgresql/backup.sql` once as a database administrator in `sillok`. It creates `sillok_backup` with login disabled, read grants on the dedicated public schema, defaults for future migrator tables and one connection. A complete export requires `BYPASSRLS` for the relay's forced row policies. This is a cluster-wide role attribute. On a shared cluster restrict connections before allowing login and check grants to `PUBLIC`. Never assign this role to the relay.

For [peer authentication](https://www.postgresql.org/docs/current/auth-peer.html), insert the following rules before broader matching entries in `pg_hba.conf`, preserving administration access. Adapt existing authentication policy with the database owner.

```text
local  sillok  sillok_backup       peer  map=sillok_backup_host
local  all     sillok_backup       reject
host   all     sillok_backup  all  reject
```

Add `sillok_backup_host  sillok-backup  sillok_backup` to `pg_ident.conf`. Reload after verifying both files. Then run `ALTER ROLE sillok_backup LOGIN` as administrator. Test the local login with `sudo -u sillok-backup psql -X -w -h /run/postgresql -U sillok_backup -d sillok -c 'SELECT current_user'`. For a dedicated Compose database with local SCRAM, mount its private socket for the job, set a unique password interactively with `\password sillok_backup` and pass an owner-only [password file](https://www.postgresql.org/docs/current/libpq-pgpass.html) using `--pgpass`. Keep all database passwords out of process arguments.

## Select the publication branch

Use `--branch private/history` with `init` to save the short branch name in `config.json`. The optional top-level `branch` field defaults to `main`. A command-line `--branch` overrides it for `run` and `resume`. Pass the branch explicitly to `verify` or `export` when using `--history-depth` on a custom branch. Direct recovery by pinned ID is independent of branch names. Use the same branch as the [desktop mirrors](git-sync.md) to consolidate both histories.

To move an existing installation, pause writers, verify each old tip against its receipt, and preserve each tip as a parent of a publication commit on the selected branch. Mount each tip’s original tree at `encrypted/<old-branch>/<full-tip-id>/` in that commit. Keep all other paths. Verify the migrated snapshot with the original verifier and confirm that each tip is an ancestor before retiring old refs. Resume writers with their existing state. The signed inventory field `branch` remains the stable format identifier `sillok-server-v1`.

## Initialize and verify the first publication

Use a new `config` directory. The remote must be a credential-free SSH URL, a GitHub HTTPS URL converted to SSH, or an absolute `file:///` URL for an isolated bare repository. Instead of `--remote`, `--sync-config /absolute/path/sillok.db.sync.json` reads only the URL from a version 2 legacy sidecar. It ignores the client's branch. Keep the original sidecar, logs and vault on the client. Initialization never accesses Git or PostgreSQL.

```bash
remote=ssh://git@github.com/OWNER/PRIVATE.git
as_backup=(sudo -u sillok-backup env PATH=/usr/local/libexec/sillok-tools:/usr/local/bin:/usr/bin:/bin)
"${as_backup[@]}" "$job" init --config "$etc/config" --remote "$remote" \
  --recipient "$etc/database.pub" --escrow-recipient "$etc/escrow.pub" \
  --account-key "$etc/account.key" --postgres-socket /run/postgresql --postgres-port 5432 \
  --ssh-key "$etc/deploy" --known-hosts "$etc/known_hosts"
```

Independently archive the new `$etc/config/backup.pub` before publication. Preserve that verification key for as long as any corresponding snapshot may be needed. The binary `signing.key` contains private signing and deduplication seeds. Keep it off Git. The live host never needs either offline identity.

```bash
"${as_backup[@]}" "$job" run --config "$etc/config" --state "$state"
sudo cat "$state/receipt"
```

Record `acknowledged` in an independent, access-controlled log after each new commit. Use that full object ID for `verify` below. Verify the first publication from another machine, conduct a restore drill and rerun `run`. With identical data the acknowledged ID must stay unchanged. The tool checks the original account key against the binding inside the actual dump and rejects a catalog missing required tables. A pending push survives a lost connection. A missing or unexpected remote head after a confirmed publication blocks the next job.

## Enable one scheduler

The relay never holds the Git key. The backup user runs a short-lived process and no background polling loop. The job takes an exclusive lock, applies a 14-minute deadline and performs a full consistent dump on every attempt. Only new encrypted blocks and an authenticated inventory are uploaded. Choose one scheduler after the checks above.

**Gentoo with Cronie.** Confirm `crond` is running. Install the [system crontab](https://man7.org/linux/man-pages/man5/crontab.5.html) under the exact name shown. Cronie reads the OS username from the sixth field. Never install this system entry with `crontab FILE`. Output goes to syslog under `sillok-backup`. Missed runs wait for the next quarter hour.

```bash
sudo install -o root -g root -m 0644 "$base/sillok-backup.cron" /etc/cron.d/sillok-backup
```

**Linux with systemd.** The [persistent timer](https://man7.org/linux/man-pages/man5/systemd.timer.5.html) can catch up a missed run. The unit uses `PrivateTmp`. Use a database socket outside `/tmp` and `/var/tmp` and credential paths outside home directories.

```bash
sudo install -m 0644 "$base"/sillok-backup.{service,timer} /etc/systemd/system/
sudo systemd-analyze verify /etc/systemd/system/sillok-backup.{service,timer}
sudo systemctl daemon-reload
sudo systemctl enable --now sillok-backup.timer
systemctl list-timers sillok-backup.timer
sudo journalctl -u sillok-backup.service
```

Check `last_success` in `receipt` even when no data changes. Alert on failures, persistent `pending` or a stale success time, for example after two missed intervals. Monitor repository growth against [hosting limits](https://docs.github.com/en/repositories/creating-and-managing-repositories/repository-limits). The local cache is shallow. The remote retains historical ciphertext. The job never prunes remote history. Stop scheduling by removing the Cronie entry or running `systemctl disable --now sillok-backup.timer`. Wait for any active job before changing keys or paths.

## Verify and export offline

Use a separate read-only Git credential and a trusted copy of the verification key. Verification needs no decryption identities. Run on a trusted recovery host with private temporary storage. Replace the placeholders with the independently recorded values. Use an offline `file:///` mirror when the recovery machine has no network. On an SSH host with a dedicated key, add `--ssh-key` and `--known-hosts` to `revision`.

```bash
set -euo pipefail
umask 077
job=/usr/local/libexec/sillok-backup
export PATH=/usr/local/libexec/sillok-tools:/usr/local/bin:/usr/bin:/bin
remote=ssh://git@github.com/OWNER/PRIVATE.git
commit=FULL_TRUSTED_COMMIT_ID
revision=(--remote "$remote" --commit "$commit" --verifier /trusted/backup.pub)
"$job" verify "${revision[@]}"
"$job" export "${revision[@]}" --identity /secure/database.identity \
  --escrow-identity /secure/escrow.identity --output /secure/new-export
```

The `--commit` argument accepts a trusted signed snapshot ID or the publication ID containing that snapshot. For a publication, the recovery tool checks that its embedded tree matches the referenced signed commit before verification. The default [shallow fetch](https://git-scm.com/docs/git-fetch) requests just the pinned revision. Servers that reject unadvertised object IDs may require `--history-depth 2` to retrieve the previous revision. This explicit option accepts 1 through 96 publication levels on the selected branch plus one level for the signed parent. Intervening mirror updates can require a larger depth. It can increase disk use and download volume. For older history, use a trusted local bare mirror. The exact ID and signatures remain mandatory.

Only use `/secure/new-export/verified` after successful completion. It contains plaintext `database.dump`, `account.key` and optionally `push.key`. Both private identities and the output must belong to the operator with owner-only access. Use a fresh output path each time. Protect the volume and any incomplete directories until disposal. Do not execute SQL from an untrusted source.

## Restore into a fresh, isolated cluster

Freeze traffic before cutover. Preserve the source, newer logs and owner device histories. Use a compatible relay version, the original HTTPS origin and an empty `sillok` database. Apply `postgresql/roles.sql` as administrator in the new cluster. Configure separate local authentication for the migration, runtime and temporary recovery roles. Leave all relay listeners stopped.

Run this [restore](https://www.postgresql.org/docs/current/app-pgrestore.html) as the authorized migration operator. Use only the isolated socket. These commands recreate the schema from the archive. Start with an empty database, before running any migrations.

```bash
socket=/private/restore/socket
restored=/secure/new-export/verified
pg_restore -w -h "$socket" -U sillok_migrator -d sillok --single-transaction \
  --exit-on-error --no-owner --no-privileges "$restored/database.dump"
psql -X -w -h "$socket" -U sillok_migrator -d sillok -v ON_ERROR_STOP=1 -f postgresql/grants.sql
```

Run `postgresql/recovery.sql` as administrator. Restrict local authentication and enable `ALTER ROLE sillok_recovery LOGIN` on this isolated database only. As the recovery operator, create an owner-only file holding `host=/private/restore/socket user=sillok_recovery dbname=sillok`. Use a private working directory for the following commands.

```bash
export SILLOK_DATABASE_TLS=unix
export SILLOK_RECOVERY_URL_FILE=/secure/recovery.dsn
relay=/usr/local/libexec/sillok-relay
"$relay" restore-fence
"$relay" restore-list >pending
```

1. Run the fence once. It revokes restored sessions, discards pending challenges, unused invitations, account recovery codes, push registrations and acknowledgements, then blocks startup pending owner confirmation. A resumed repair starts with `restore-list`.
2. For each pending stream, run `"$relay" restore-challenge "$stream" >challenge.json`. Transfer it securely to an authorized owner. With the helper locked, the owner runs `sillok --standalone vault repair-relay challenge.json --output repair.json` using trusted history and returns the signed repair.
3. Apply each answer with `"$relay" restore-apply /absolute/path/repair.json` and run `restore-list` again. Process all pages until the command succeeds with empty output. Resolve conflicts with an owner or a newer backup. Never clear maintenance flags by hand.
4. Audit revocations, membership and account changes since the snapshot independently before accepting traffic. Apply `postgresql/recovery-end.sql` as administrator. Install the original account key, provision TLS and any providers, and start the matching relay against the isolated database. Check login, sharing, a signed edit and acknowledgement. Reissue recovery codes and re-enroll push after reauthentication. Keep the old installation available for investigation.
5. Repeat `postgresql/backup.sql` in the fresh cluster and recheck backup permissions. If both the publisher and its receipt survived, use the existing configuration and state. Otherwise follow the handover procedure.

## Replace the publisher or rotate its signing keys

Stop the old job and retire its Git write access. Compare the signed snapshot ID under `encrypted/sillok-server-v1/` with the last independently retained receipt. Resolve any mismatch before proceeding. Keep the original verification key available. Initialize a new configuration and a fresh state directory using the recovered account secret and trusted public recipients. Preserve the new `backup.pub` independently. After verifying the recovered service, run once as the replacement backup user.

```bash
/usr/local/libexec/sillok-backup resume --config /etc/sillok-backup/config \
  --state /var/lib/sillok-backup --commit FULL_TRUSTED_CURRENT_ID --verifier /trusted/prior.pub
```

The handover verifies the existing signed tree and every ciphertext, then reseals the database and escrow under the new configuration. Publication uses a [lease on the exact previous commit](https://git-scm.com/docs/git-push). The old history remains accessible with its original pins and identities. If the response was lost, try ordinary `run` first. A failed transfer that left the old tip intact can retry `resume` with the original pin. Never delete an existing receipt to bypass a mismatch. Confirm the new revision from a separate machine before enabling the scheduler.

## Format and limits

The job streams an uncompressed custom archive through bounded buffers. PostgreSQL prefixes full writes with [a length](https://github.com/postgres/postgres/blob/REL_19_STABLE/src/bin/pg_dump/pg_backup_custom.c). An insert moves those bytes relative to unchanged rows, even without stream compression. The [reversible filter](../../../crates/backup/src/framing.rs) moves recurring 4 KiB and 128 KiB length markers into an encrypted position map. Incidental matches are reversible too. FastCDC cuts the remaining bytes before each new block is independently compressed with Zstandard and encrypted with reference age. The writer never spools the plaintext dump to disk. Export restores the original byte stream and compares a digest over the format and body before making the result available. Only the creation timestamp is excluded from change detection.

The tool accepts only ML-KEM-768 plus X25519 envelopes. Private keyed tags bind content to its purpose and recipient. Rotating a recipient makes affected blocks ineligible for reuse. The ordered manifest binds the format version, parent, timestamp, content hashes and Git object IDs under Ed25519 and ML-DSA-87 signatures. Verification checks the exact tree, parent and BLAKE3 digest of every ciphertext. The Git provider can still see timing, size, count and repeated ciphertext. Archive titles, the position map and plaintext database contents stay out of Git.

**Upgrade the recovery tool before the writer.** Sillok 2.0 reads signed inventories 1 and 2 and publishes version 2 using the `sillok-server-v1` identifier. Preserve the receipt, configuration, verifier and identities. The first run builds one full new set of database blocks, then reuses unchanged blocks. Earlier tools refuse the new format. After publication keep a compatible reader and writer even if rolling the relay back. Never reset the branch or discard the receipt to make an older binary accept it.

Each snapshot is limited to 8,192 data blocks, 2 MiB of plaintext per envelope, 1.5 GiB total sealed data and a 3 MiB manifest. Each version 2 data block contains exactly one frame representing up to 1 MiB before restoring length markers. An oversized, partial or invalid dump fails without advancing the remote. Keep a separate failure domain for longer retention. Loss or compromise of the publisher, repository or offline keys requires an explicit recovery review.
