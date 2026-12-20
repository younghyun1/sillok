# Backup and recovery

Restoring an encrypted profile, recovering a service sign-in and repairing a PostgreSQL restore solve different problems. Keep the vault kit separate from both the backup and the account recovery codes. A relay administrator cannot replace a missing vault key.

| Situation | Action | What changes |
| --- | --- | --- |
| Known vault password | `sillok vault passwd` | Rewrap the existing data key. Keep the current offline kit. Enroll remembered access again if needed. |
| Lost vault password, intact profile and kit | `sillok vault recover --kit /offline/current.kit --kit-out /offline/next.kit` | Choose a new password, rotate the database key and offline kit, remove the remembered wrapper and clear local service credentials. |
| Lost machine, portable backup and its kit | Restore to an unused path below | The recovered installation keeps the device identity and history. Choose a new password and kit. |
| Lost service factor | Open account security on the configured relay | Use a remaining registered factor or the account recovery flow. Keep the vault and its local unlock material. |
| Interrupted 1.x upgrade | `sillok vault inspect`, then `sillok vault resume` | Revalidate the frozen source, journal and encrypted stage. See [migration](sqlite-store.md#interruption-and-rollback). |
| Service database rolled back | Follow the [relay restore procedure](deployment.md#restoring-a-relay) | Account and archive authorization must be reconciled before accepting new writes. |

## Portable native backup

Use a protected directory on a different volume. The examples assume an existing profile at the default path. Supply `--store` before `vault` for another path. Use a fresh, unused file for each backup.

1. Finish edits, then use **Lock Vault** or `sillok vault lock` if the helper is running. The backup operation takes exclusive ownership. An already locked vault can go straight to the next command.
2. Run `sillok vault backup /backups/work.sillok --kit /offline/current.kit`. Authenticate at the local prompt. [The staging path](../../../src/vault/rekey.rs) checkpoints WAL, makes a private encrypted copy, clears relay credentials, switches that copy to a self-contained journal mode and verifies the resulting image. The source keeps its original login.
3. [The portable writer](../../../src/vault/bundle.rs) uses a new SQLCipher key. The kit authenticates the wrapped key, profile, size and digest. A successful write publishes one file without replacing a previous backup. Protect the kit independently. The backup still contains the device's signing identity, archive keys, task contents and local history.
4. Run `sillok vault verify-backup /backups/work.sillok --kit /offline/current.kit`. Verification checks the frame, image and signed history in temporary storage. It neither installs a profile nor starts network sync or reminder delivery. Repeat this on the stored copy after transfer.
5. Unlock the original with `sillok vault unlock`. Record which kit belongs to each offline backup. Changing a password or kit on a live device cannot revoke a backup already made.

Without `--kit`, `sillok vault backup /backups/work.db` creates a native database plus `/backups/work.db.keys` with the existing wrapping credentials. Retain both files together. The database is sanitized and verified before publication. A cross-volume copy is reopened and checked on the destination as well. The pair is only complete once both files exist and the command has succeeded. The single-file verifier expects a portable backup.

## Restore a lost installation

1. Isolate the old installation. Do not use the restore route to add a second active copy of the same device. Enroll another device with its own identity for that purpose. If a device was stolen, review membership, revoke access and rotate affected archive keys from a trusted device.
2. Verify the backup. Choose an empty private directory and an unused kit path. Keep the backup and original kit untouched.
3. Run `sillok --store /private/recovered.db vault restore-backup /backups/work.sillok --kit /offline/current.kit --kit-out /offline/restored.kit`. The local prompt sets a new password. [Restoration](../../../src/vault/restore.rs) checks the image, clears transient state, rekeys and publishes a locked copy. The old kit still opens the backup.
4. Run `sillok --store /private/recovered.db --standalone vault doctor`, then `sillok --store /private/recovered.db --standalone day --date 2026-03-08` with a known date. Review Work, personal and shared history offline and compare the most recent edits with the backup time.
5. Only reconnect a device still authorized by its owners. Sign in again and check each archive's acknowledgments. A restore cannot recreate unreplicated edits made after the backup. Keep an offline replacement backup with the new kit.

If interrupted, retain all matching files. A `.restoring` journal binds the pending header to the backup digest. Before publication, retry with the same backup and another unused kit path. After installation, unlock to finish publishing the matching header. A `.key-change` journal similarly identifies which database survived an interrupted recovery. Never promote a header based on its filename alone.

## Plaintext export

`sillok --standalone export --events --plaintext` emits the original Work event stream to stdout. It can include paths, repository metadata and historical titles, including retracted content. It cannot restore vault identities, personal schedules, sharing policies or the encrypted outbox. Keep machine-readable exports away from service logs and shared terminals.
