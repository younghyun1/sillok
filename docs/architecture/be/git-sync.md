# Git sync

Sillok 2 has two separate Git readers. [The private mirror](../../../crates/replica/src/git) exchanges encrypted operations. [The legacy importer](../../../src/vault/previous.rs) reads one explicitly selected commit written by the 1.x CLI. The legacy `sillok/` tree and its existing plaintext history remain accessible.

For server disaster recovery use [scheduled PostgreSQL backups](git-backup.md). The 15-minute server job can use the same private repository on the same branch. It covers shared data and accounts independently of client fallback.

## Private encrypted fallback

In the desktop archive settings, select an owned personal or Work archive and open **Encrypted Git mirror**. Configure Git authentication outside the URL, then choose **Connect Git**. Valid destinations are absolute local `file:///` URLs, HTTPS without embedded credentials, or SSH URLs with an empty user or `git`. Repository shorthand, passwords, fragments and query parameters are rejected. Prefer a dedicated private remote. A Git server can still observe repository membership, commit timing, sizes and traffic.

The helper uses `main` by default. Set `SILLOK_GIT_BRANCH=private/history` in the helper’s environment before startup to select another branch for all its encrypted mirrors. Use the same branch on each device. When changing branches, first create the destination from the current tip so that all receipts still resolve. The legacy `sillok sync remote` setting applies only to 1.x.

Use **Sync Git** for a deliberate exchange. When the configured service has an eligible transport outage, the [replication clock](../../../crates/replica/src/runtime.rs) can arm automatic fallback after 60 seconds. Revocation, failed authentication, origin verification and invalid history do not authorize a transport switch. Shared lists retain encrypted work locally until the service resumes. Git does not grant membership or issue accounts. Both destinations have their own queues and receipts.

1. [The writer](../../../src/vault/replica/mirror.rs) checks archive kind, ownership, current roster and membership pin. Each epoch has an opaque `encrypted/sillok-v2-…/<commit>/` directory on the selected branch. A separate local bare Git cache sits next to the profile. It contains encrypted pages.
2. [The Git worker](../../../crates/replica/src/git/worker.rs) has a separate bounded queue of two jobs. Subprocesses use noninteractive plumbing, bounded output and a 60-second command deadline. The worker closes with the profile. No checkout is required.
3. [History traversal](../../../crates/git/src/history.rs) learns the remote object format, fetches the selected head into a private tracking reference and verifies descent from the last accepted commit. Missing acknowledged history, merges, unexpected parents and altered tree shapes stop reconciliation. At most 24 missing commits are processed per traversal.
4. Each signed mirror commit has a single blob named `page`. [The mirror format](../../../crates/wire/src/mirror.rs) wraps the signed manifest and individual sealed messages under the archive key, with a 3 MiB transfer cap. It binds the parent, offset, scope, pin and writer. Git object IDs identify history. Authentication comes from the signed, encrypted contents.
5. Verify and project each page before committing its head and receipts together. The service can later receive the original signed batches. Byte-identical events deduplicate across routes. A conflict cannot advance the accepted head. The publication commit links the previous branch tip and the new signed commit as parents. A lease checks the previous tip. Changes in another directory can be retried while competing mirror edits require reconciliation. Fetch and reconcile again after a race.

**Disconnect** removes the local destination and tracked mirror head. Remote commits, Git caches and copies on other devices can persist. Review the remote before reconnecting. A trusted device and the corresponding archive keys are needed to read the contents. A mirror does not replace a [profile backup](recovery.md).

## Import outstanding 1.x work

Use a fully fetched, trusted local repository. Review the commit and use a full SHA-1 or SHA-256 object name. The default archive directory is `sillok`. An alternative must be a normal relative Git tree path.

```bash
repo=/private/old-chronicle
commit=$(git -C "$repo" rev-parse --verify 'refs/heads/main^{commit}')
sillok vault import-git "$repo" --commit "$commit"
# Review added, identical, conflicts and replaced before applying the same commit.
sillok vault import-git "$repo" --commit "$commit" --apply
```

Lock the helper first. Both commands prompt for the local vault password and take exclusive ownership. The importer reads Git objects directly, checks the manifest's archive identity and reader version, and bounds lines to 1 MiB with a total remote budget of 1 GiB. It neither checks out files nor performs a network fetch. Missing objects must be obtained before retrying.

[Preview and apply](../../../src/vault/import.rs) stage candidate bytes in the encrypted database. Preview rolls the transaction back. Identical bytes count once. The previous lexicographic tie-break applies only to unsealed legacy events. A collision with an already sealed or native operation aborts the import. Work history and affected item projections update in the same transaction. Keep both histories until an independent verification succeeds.

## Legacy plaintext layout

```text
<dir>/manifest.json
<dir>/events/YYYY-MM.jsonl
```

Manifest format `sillok-archive` version 1 records `min_reader_version`, `archive_id` and `created_at`. Buckets use the UTC month of `recorded_at` and lines sort by `(recorded_at, event_id)`. Each line retains the original event bytes. The historical `<store>.sync.json` file has schema version 2, URL, branch, directory and optional `auto_minutes`. An older sidecar can retain a path to a compressed 0.10 artifact. Its state file is `<store>.sync.state.json`.

Only explicit `SILLOK_LEGACY_STORE=1` compatibility mode on an unenrolled store can run the old plaintext sync. That implementation merges by canonical bytes, rebuilds the projection when needed, rewrites changed months and retries up to three times on a moving remote. Its automatic status-triggered refresh is separate from the helper. The legacy status codes include `sync_remote_missing`, `sync_config_error`, `sync_git_error`, `sync_push_rejected` and `unsupported_format`. Upgrading a local vault does not encrypt this history.
