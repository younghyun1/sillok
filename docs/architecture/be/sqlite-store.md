# Local storage and upgrades

## Profile ownership

The [native build script](../../../build.rs) compiles the published SQLCipher 4.22 amalgamation with the [upstream codec and initialization flags](https://github.com/sqlcipher/sqlcipher/blob/master/README.md). Cargo registry installs and workspace builds take the same path. The driver supplies SQLite bindings without linking another SQLite library. The two [SQLCipher key APIs](https://www.zetetic.net/sqlcipher/sqlcipher-api/) receive the borrowed main connection and an explicitly sized, zeroized buffer. Apple uses CommonCrypto. Linux, Windows and Android use [vendored OpenSSL](https://docs.rs/openssl/latest/openssl/#vendored) by default. Static linkage keeps SQLCipher on OpenSSL even when a system AWS-LC installation adds a different libcrypto.so to the search path during a standalone Cargo install. Rebuild and redistribute these binaries for OpenSSL security updates. Browser storage follows the separate encrypted worker design.

A native profile has a SQLCipher database, a separate `.keys` header and a file lease. [Path selection](../../../src/storage/path.rs) uses `--store`, `SILLOK_STORE` or `sillok/sillok.db` below the platform's local data directory. This keeps the 1.2.0 location. A vault marker takes precedence over format detection. Inspect the path with `sillok vault inspect` before creating or upgrading it.

The [native owner](../../../src/vault/profile.rs) opens one database per unlocked profile. The desktop, reminders and ordinary CLI calls share the helper. An explicit `--standalone` command obtains the same lease, performs one operation and closes. Lock the helper first. Competing writers cannot open a second owner. Local requests use bounded [frames](../../../src/local/frame.rs) of up to 2 MiB in and 8 MiB out. Existing Work commands borrow the connection. They retain CLI output compatibility and operate only on Work.

[The native connection](../../../src/vault/cipher.rs) requires SQLCipher 4.22 or a later compatible 4.x provider and a random 32-byte database key. An authenticated header protects that key separately under a password-derived key and an offline recovery key. A remembered device has a separate `.trusted` wrapper bound to the header. Reading that wrapper requires an operating-system credential. A header from another profile fails the identity check.

The connection uses foreign keys, WAL with `synchronous=FULL`, a ten-second busy timeout, in-memory temporary tables, a 3 MiB page cache suggestion, 32 cached statements, secure deletion and disabled memory mapping. An ordinary read reuses the existing database pages and prepared statements. An edit commits the event, projections and outbound work together. The UI can report a durable local save before the relay receives anything. Acknowledgments have separate meaning. See [repositories](repositories.md) for service-side caching.

The [live WAL policy](../../../src/vault/cipher.rs) starts a passive checkpoint at 3,072 pages, about 12 MiB of page data. The [journal size limit](https://www.sqlite.org/pragma.html#pragma_journal_size_limit) trims a reusable file above 13 MiB on reset. A transaction or a delayed checkpoint can temporarily leave a larger file. The [checkpoint interval](https://sqlite.org/wal.html#checkpointing) trades disk space and close time for fewer foreground flushes. Full synchronization still applies to every commit. Backup, recovery and conversion retain their explicit checkpoint requirements. Never remove sidecars from an open or uncleanly closed profile.

## Layout

[Vault format 4](../../../src/vault/schema.rs) contains the Work tables of [store version 3](../../../src/storage/sqlite/schema.rs) alongside [archive-scoped tables](../../../migrations/vault/0004). Store version, Work event version, wire protocol version and additive index revision evolve independently.

| Local state | Purpose |
| --- | --- |
| `store_meta`, `work_context`, `event` | The original archive identity, deduplicated context, exact canonical Work events and their sequence. |
| `record`, `record_tag` | The Work projection. Retraction remembers prior status. Work creation and edit events can be replayed independently. |
| `profile`, `archive`, `archive_key`, `member`, `signer` | One device identity, separate Work, personal and shared namespaces, epoch keys and trusted authors. |
| `ledger`, `journal`, `item`, `item_tag`, `category`, `item_category`, `saved_view` | The unified history and current application views. References include the archive ID. Legacy events keep their original bytes. |
| `schedule`, `preference`, `deadline`, `delivery`, `outcome`, `briefing` | Revision history, per-device policy, next actionable time, registration handles and outcomes. |
| `destination`, `credential`, `sealed`, `outbox`, `receipt`, `membership`, `mirror_head` | Replication, durable retries, grant boundaries and independently tracked destinations. |
| `search_term`, `search_delta`, `search_budget` | Disposable trigram shortlist plus pending writes. The literal predicate always checks candidates. On budget exhaustion the full literal path remains available. |

[Additive upgrades](../../../src/vault/accelerators.rs) install missing derived columns, indexes and triggers transactionally. The [search index](../../../src/vault/search_index.rs) flushes pending rows in batches of 32. Native postings have a 124 MiB page budget on disk. The browser uses a smaller search index. Its [in-memory SQLite image](../../../src/vault/volatile.rs) grows on demand to a maximum of 512 MiB. The browser also needs enough working memory and storage quota for that image, encrypted records and transaction overhead.

The [web vault](../../../crates/browser/src/blocks.rs) seals 16 KiB blocks independently. Existing vaults and exports up to 32 MiB retain the original encrypted JSON manifest. A larger image switches to [manifest version 2](../../../crates/browser/src/snapshot.rs), a little-endian byte length and one 32-byte digest for each block. The header and revision authenticate the format. Unchanged blocks keep their original encryption context. Opening a larger image requires an updated client.

The worker sends at most 32 encrypted records at a time to [IndexedDB](../../../platform/web/src/worker/database.ts). One strict transaction checks the base revision, writes all changes and replaces the root. A failed write keeps the previous root and its complete block set. Sync acknowledges a cursor only after the transaction commits. Recovery and import rewrite every block and clear service credentials before publication. Browser exports are independent of native SQLCipher files.

## Migrating an earlier installation

1. Stop old clients and automatic sync. Preserve an independent copy of the old database together with its SQLite journal files and sync metadata while the old client is closed. Check for unpushed Git history. Do not point an earlier client at the converted path.
2. Run `sillok vault inspect`. It opens a supported legacy source read-only, including committed WAL data. It reports detected format, counts where available, old remote presence, interrupted work and estimated free space. A missing database is eligible for `create`. Existing empty or foreign files are rejected. A missing main file with a leftover journal requires investigation.
3. Use `sillok vault upgrade --kit-out /private/offline/work.kit` with a new file on protected offline storage. The CLI checks [reserved names](../../../src/vault/locations.rs) before emitting the kit. It repeats enrollment checks under the owner and migration leases. The password prompt and the kit are local. The upgrade makes no network request.
4. [Conversion](../../../src/vault/conversion.rs) acquires an exclusive source snapshot and drains the WAL before switching files. The 1.2.0 schema copies directly. The older compressed 0.9/0.10 format uses the [legacy decoder](event-format.md#legacy-data). Conversion preserves readable history without requiring a manual plaintext export.
5. The [copy loop](../../../src/vault/transfer.rs) checkpoints primary keys at transaction boundaries, targeting 4,096 rows or 4 MiB per batch. A final row can cross the byte threshold. The authenticated `.upgrade` journal binds the staged profile to the frozen source and sync settings. The stage has a `.stage-<profile>` suffix.
6. [Cutover](../../../src/vault/cutover.rs) verifies the encrypted file, original projection, source stamp and identity. It verifies a separate encrypted enrollment copy and links the original to `.legacy` before switching the main path and publishing `.keys`. This requires a local filesystem supporting the relevant atomic operations and hard links. The profile finishes locked.
7. Run `sillok --standalone vault doctor` and compare representative `day`, `tree` and `query` results. Review the archive and queued work before connecting. [The previous release fixtures](../../../tests/fixtures/v1_2_0) include committed WAL data, UTF-8 and byte-exact CLI comparisons.

**Plaintext remains after upgrade.** The rollback file, old sync metadata, other copies, Git history and explicit plaintext exports keep their earlier protection. The encrypted `.enrollment` and `.enrollment.keys` pair is a separate copy. Protect old media and its backups. A later password change cannot update an offline copy. The old remote is inert in the vault. Import outstanding commits explicitly using [the Git guide](git-sync.md).

## Interruption and rollback

Use `sillok vault resume` with the enrollment password after an interruption. The journal and source are checked again. A changed original, conflicting backup or unrelated key file must be reconciled before continuing. `sillok vault cancel-upgrade` only cancels an eligible pre-switch operation. It preserves canceled material for inspection. Do not rename, delete or recombine stage files manually.

Before any new generation has committed, `sillok vault rollback --plaintext /private/review/prior.db` can restore the verified original to a separate unused path. Old sync files are restored with `.disabled` suffixes. The encrypted installation stays in place. Once new changes exist, use forward recovery and preserve both histories and the outbox. See [backup and recovery](recovery.md).

## Compatibility mode

Ordinary pre-enrollment Work reads can preview a supported 1.x store. Plaintext writes and the original Git workflow require the explicit `SILLOK_LEGACY_STORE=1` compatibility switch on a legacy path. Keep it out of persistent shell configuration. An enrolled profile rejects legacy reset, import, migration, Git sync and in-place repair commands. A plaintext Work export requires both `--standalone` and `export --plaintext`.
