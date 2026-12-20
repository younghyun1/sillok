# Continuous recovery with encrypted WAL

Use this optional path for the [socket-only PostgreSQL deployment](deployment.md). A complete recovery set includes a verified encrypted base backup, a continuous sequence of write-ahead log (WAL) segments since the start of that backup, the original account key, backup identity, WAL key and an independent record of security decisions. An external PostgreSQL provider can supply its own [continuous archiving and recovery](https://www.postgresql.org/docs/19/continuous-archiving.html). Check its retention, key custody and restore isolation separately.

## Enroll one primary

Use a dedicated, empty directory on an independently durable filesystem. Require the mount before starting Compose. Reserve a separate path for each cluster and new primary timeline. Allow only the container's `postgres` identity to traverse and write it. Keep an off-host copy with independent deletion protection. The primary has both the key and write access to the archive. Encryption cannot protect against a primary administrator deleting or replacing material. The filesystem exposes segment names, sizes and timing. Cover database data, working WAL, swap and temporary files with host storage encryption.

The [archive overlay](../../../deployment/compose.wal.yaml) runs the PostgreSQL build of [WAL-G v3.0.10](https://github.com/wal-g/wal-g/releases/tag/v3.0.10). Install the uncompressed `wal-g-pg-24.04-amd64` or `wal-g-pg-24.04-aarch64` file outside the checkout, owned by a trusted administrator with no write access for the container. Verify its release digest independently. The overlay checks the [amd64](../../../deployment/postgresql/wal-g/amd64.sha256) or [arm64](../../../deployment/postgresql/wal-g/arm64.sha256) digest before each execution. Review binary, hash and archive compatibility together on upgrades.

Run these Bash commands with `conf` and `relay` from [deployment](deployment.md#configure-a-private-installation). Enroll once. Save the random 32-byte `wal.key` in a separate protected recovery system before using it. The packager refuses to overwrite a key. Keep the extra Compose file in every subsequent primary invocation. The overlay restarts PostgreSQL. Schedule a maintenance window on an existing installation.

```bash
cargo run --locked -p sillok-pack -- configure-wal --directory "$conf"
export SILLOK_WALG=/opt/sillok/bin/wal-g
export SILLOK_WAL_DIR=/mnt/offhost/sillok/primary-1
relay+=(-f deployment/compose.wal.yaml)
"${relay[@]}" config --quiet
"${relay[@]}" run --rm -T --no-deps --user postgres --entrypoint bash postgres -ec '
  sha256sum --check "/opt/sillok/wal-g/$(dpkg --print-architecture).sha256"
  test -x /usr/local/bin/wal-g
  test -w /mnt/sillok-wal
  test "$(wc -c </run/secrets/wal_key)" = 64
  grep -qxE "[0-9a-f]{64}" /run/secrets/wal_key
  wal-g --version'
"${relay[@]}" up -d --wait postgres
primary=("${relay[@]}" exec -T --user postgres postgres bash -ec '
  export PGPASSWORD="$(cat /run/secrets/admin)"
  exec psql -X -v ON_ERROR_STOP=1 -U postgres -d sillok "$@"' --)
"${primary[@]}" -c 'SHOW archive_mode' -c 'SHOW archive_timeout' -c 'SELECT pg_switch_wal()'
```

Check the first archive before taking a [fresh base backup](deployment.md#encrypted-base-backup). The overlay uses Zstandard and WAL-G's [libsodium key file](https://wal-g.readthedocs.io/#configuration) with [XChaCha20-Poly1305 secret streams](https://github.com/wal-g/wal-g/blob/v3.0.10/internal/crypto/libsodium/writer.go). The default suffix `.zst` alone says nothing about encryption. [Overwrite protection](https://wal-g.readthedocs.io/PostgreSQL/) permits an identical retry and rejects different contents under an existing name. PostgreSQL receives success only after upload and a filesystem flush. Keep the storage dedicated because `sync -f` flushes that filesystem. Verify the actual mount's durability and propagation guarantees.

## Check continuity

```sql
SELECT system_identifier FROM pg_control_system();
SELECT archived_count, last_archived_wal, last_archived_time, failed_count,
       last_failed_wal, last_failed_time FROM pg_stat_archiver;
SELECT count(*) AS waiting, min(modification) AS oldest_ready
FROM pg_ls_archive_statusdir() WHERE name LIKE '%.ready';
```

Watch queue age, changes in failure counts, postmaster logs, free space in `pg_wal` and the archive, and the oldest recoverable base. Watch off-host receipt independently. A five-minute `archive_timeout` bounds the normal segment interval when writes occur. An idle database can have an old last archive. A failed archiver can fill the local volume. Alert immediately on failure or missing continuity. Escalate when delivery lag plus the current segment interval approaches 15 minutes. Never discard local WAL to clear an alert.

For a drill, take the base, enroll a disposable account and publish an encrypted change. Quiesce writers. Record `SELECT pg_create_restore_point('sillok_drill')` and the corresponding `pg_walfile_name`, timeline and system identifier in the protected inventory. Add a harmless later marker in the disposable database. Switch WAL and check durable receipt through that segment. Check every segment when assessing gaps. The latest archived filename alone cannot establish continuity.

## Recover to an explicit position

Follow [the isolated restore procedure](deployment.md#restoring-a-relay) through `pg_verifybackup`. Keep the recovered database stopped. Use a trusted LSN on the base backup's current timeline from a reviewed recovery inventory. The [restore overlay](../../../deployment/compose.recovery-wal.yaml) applies an [inclusive LSN target](https://www.postgresql.org/docs/19/runtime-config-wal.html#RUNTIME-CONFIG-WAL-RECOVERY-TARGET). Inspect transaction boundaries for real incidents. A log position inside a transaction is insufficient to identify committed state. Do not use this overlay to cross a timeline fork.

```bash
export SILLOK_RECOVERY_LSN="${verified_lsn:?Set the selected position}"
offline+=(-f deployment/compose.recovery-wal.yaml)
"${offline[@]}" config --quiet
"${offline[@]}" run --rm -T --no-deps --user postgres --entrypoint bash postgres -ec '
  test -s "$PGDATA/backup_manifest"
  test ! -e "$PGDATA/standby.signal"
  test ! -e "$PGDATA/recovery.signal"
  test ! -w /mnt/sillok-wal
  touch "$PGDATA/recovery.signal"'
"${offline[@]}" up -d --wait postgres
"${offline[@]}" logs postgres
```

The archive is read-only, archiving is disabled and the isolated server accepts connections only after promotion. The fetch command returns a normal miss for WAL-G status 74, including expected history probes. Other failures return 126 to stop PostgreSQL. Its diagnostic can say `command not executable`, so inspect the preceding WAL-G and checksum messages. Stop on missing required segments, authentication failure, an unexpected timeline or an unmet target. Start again from a clean restore directory after correcting the cause.

Define `admin` from the deployment guide on this recovered instance. Before creating the repair role, compare `SELECT system_identifier FROM pg_control_system()`, `SELECT pg_is_in_recovery(), pg_last_wal_replay_lsn()`, the recovery stop log, known memberships and committed changes with the inventory. Replay can end after the target record's starting LSN. Require the drill account and change to exist and the later marker to be absent. Continue through fencing, owner repair, security reconciliation and role teardown. Before reopening service, provision an independent destination and fresh base for the new timeline. Retain old keys and every required segment through the full retention period. Recovery time includes owner response and application validation.
