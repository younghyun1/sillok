# Windows setup for an existing account

Use these scripts on Windows 11 x64 to replace a Sillok 1.2 Cargo installation with a local 2.0 preview and join the existing Work and Personal archives. **Reconcile Windows-only edits on a trusted device first.** Setup preserves the legacy profile and downloads encrypted history from the relay. It does not merge divergent history or copy credentials.

## Run a prepared kit

1. Close the old CLI. Keep the trusted Mac and its Sillok vault unlocked for assisted pairing. For manual approval, use another trusted owner device.
2. Double-click **Install Sillok.cmd** on the Windows desktop. Run it as the intended user. Only package registration requests elevation. Windows 11 installs this [unsigned executable package](https://learn.microsoft.com/windows/msix/package/unsigned-package) for all users. The scripts leave certificate stores and permanent execution policy unchanged.
3. Create a fresh local vault in Sillok, save the recovery key offline and leave Today empty. When resuming, unlock the same vault. Sign in to the existing account in the Windows browser.
4. Choose **MAC** to approve full owner history for this PC over an existing trusted SSH connection. Complete the fresh sign-in on the Mac. **MANUAL** displays a public recipient code for use on another trusted device. Compare the fingerprint before granting each archive. Never publish the empty local archives.
5. Keep the helper running through initial download. Check History, notification permissions and launch at login.

From a normal Windows PowerShell window in `$HOME\Sillok-Setup`, use `.\Install-Sillok.ps1 -CheckOnly` for preflight, `.\Connect-Sillok.ps1` to resume enrollment (`-Manual` or `-SignInAgain` if needed) and `.\Check-Sillok.ps1 -WaitSeconds 900` to check progress. The check compares relay receipts with the recorded minimum positions. It also checks any configured recovery events and routines.

The original executable and plaintext data directory move to `%LOCALAPPDATA%\Sillok-1.2-preserved`. Protect this directory. If any file hash or database sidecar check fails, stop and reconcile the new data. Preserve an existing 2.0 vault separately during recovery. Never overwrite it with the old profile.

## Prepare the kit

Use a private staging directory outside the checkout. Copy the six top-level PowerShell files into it. Build the [Windows preview](../../../docs/architecture/be/software-updates.md#windows-previews) with the unsigned-package publisher suffix `, OID.2.25.311729368913984317654407730594956997722=1` in the staging manifest before packing. Verify the extracted files against the build. Include the resulting `Sillok.msix`. This setup targets a personal preview. Use a signed package for distribution.

Create a private UTF-8 `Expected.json`. The [synthetic test](tests/Verify-Setup.ps1) shows the structure. Never include credentials, recovery keys or sign-in URLs.

| Field | Value |
| --- | --- |
| `windowsUser`, `macHost` | Windows profile directory name and trusted SSH alias. Assisted pairing uses OpenSSH with host checks, noninteractive authentication and fish on the Mac. |
| `origin`, `account` | Bare HTTPS origin and existing account UUID from a trusted device. |
| `databaseHash`, `legacyHash` | SHA-256 of the closed, reconciled `%LOCALAPPDATA%\sillok\sillok.db` and `%USERPROFILE%\.cargo\bin\sillok.exe`. |
| `cliHash`, `cliVersion`, `packageVersion` | SHA-256 of the new packaged CLI, its version and the four-part MSIX version. |
| `slots` | Two objects with `kind` (`work` or `personal`), archive UUID `id`, confirmed relay position `minimum` and an `owners` array. Each owner has a device UUID `id` and verified public fingerprint `fp`. |
| `recovered`, `routines` | Arrays of Work checks with `record` and `event` UUIDs, and Personal item UUIDs respectively. Use empty arrays when no checks apply. |

Use `sillok vault state` and the `connections` and `members` requests on an unlocked trusted installation to verify archive IDs, service positions and owners. Generate `SHA256SUMS` only after reviewing all inputs. Run the following in the staging directory.

```powershell
Get-ChildItem -File *.ps1, Expected.json, Sillok.msix | ForEach-Object {
    '{0}  {1}' -f (Get-FileHash -LiteralPath $_.FullName -Algorithm SHA256).Hash, $_.Name
} | Set-Content -Encoding ASCII SHA256SUMS
```

Transfer the reviewed directory to `%USERPROFILE%\Sillok-Setup` and the launcher to the desktop. Verify the files against the trusted source after transfer. A checksum file stored beside the kit cannot authenticate its own origin.

Run `pwsh -NoProfile -File tests/Verify-Setup.ps1` from this directory for isolated file and enrollment tests. Windows registration, sign-in and notification delivery require a live Windows session.
