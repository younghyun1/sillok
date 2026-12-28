#Requires -Version 5.1
[CmdletBinding()]
param([ValidateRange(0,1800)][int]$WaitSeconds = 0)
. "$PSScriptRoot\Profile.ps1"
. "$PSScriptRoot\Device.ps1"
Assert-SillokHost
if (-not (Get-SillokPackage)) { throw 'Sillok is not registered.' }

$limit = [DateTime]::UtcNow.AddSeconds($WaitSeconds)
$last = ''
do {
    $state = Invoke-SillokRequest state
    $links = Invoke-SillokRequest connections
    Assert-SillokService $links
    if ($state.account -cne $expected.account) { throw 'Unexpected account.' }
    $ready = $links.online -and -not $links.error
    $summary = foreach ($slot in $expected.slots) {
        $kind = $slot.kind
        $archive = @($state.archives | Where-Object { $_.scope.archive -ceq $slot.id })
        if ($state.$kind -cne $slot.id -or $archive.Count -ne 1 -or $archive[0].partial -or $archive[0].role -cne 'owner') {
            throw "Missing full $kind access. Resume with Connect-Sillok.ps1."
        }
        $dest = @($links.archives | Where-Object { $_.scope.archive -ceq $slot.id })
        if ($dest.Count -ne 1 -or -not $dest[0].service) { throw "No relay destination for $kind." }
        $row = $dest[0]
        if ($row.error -or $row.isolated -gt 0) { throw "Sync problem for $kind. Check Settings on Windows. Error: $($row.error). Isolated: $($row.isolated)." }
        if ($row.service.position -lt $slot.minimum -or $row.queued -gt 0 -or
            $row.acknowledged -lt $slot.minimum -or $row.devices -lt 1) { $ready = $false }
        "$kind at $($row.service.position) (minimum $($slot.minimum)), $($row.queued) queued"
    }
    $line = "Online: $($links.online) | " + ($summary -join ' | ')
    if ($line -ne $last) { Write-Host $line; $last = $line }
    if ($ready -or [DateTime]::UtcNow -ge $limit) { break }
    Start-Sleep -Seconds 4
} while ($true)
if (-not $ready) { throw 'Sync is incomplete. Leave the helper unlocked and rerun Check-Sillok.ps1 after catch-up.' }

# Verify reconciled changes without printing their contents.
foreach ($check in $expected.recovered) {
    $record = & $cli show ([guid]$check.record).ToString() | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or -not $record -or $record.events.event_id -notcontains $check.event) {
        throw 'A recovered Work change has not been verified on this device.'
    }
}
$active = 0
foreach ($routine in $expected.routines) {
    $entry = Invoke-SillokRequest detail @{archive=$state.personal;item=$routine}
    if ($entry.item.id -cne $routine -or $entry.archive -cne $state.personal) {
        throw 'A Personal routine did not match the expected archive.'
    }
    if ($entry.plan -and $entry.reminder.enabled -and -not $entry.muted) { $active++ }
}
Write-Host "Personal routines with reminders enabled: $active of $($expected.routines.Count)."
if ($active -ne $expected.routines.Count) { Write-Warning 'Review disabled schedules or reminders in Personal.' }
$info = Invoke-SillokRequest diagnostics
if ($info.muted) { Write-Warning 'Reminders are muted on Windows.' }
elseif ($info.wake) {
    $next = [DateTimeOffset]::FromUnixTimeMilliseconds($info.wake).LocalDateTime
    Write-Host "Next local reminder check: $next"
} else { Write-Warning 'No local reminder check is armed. Review your Personal routines.' }
if ($info.issues.Count) { Write-Warning 'Check the notification and sync diagnostics in Settings.' }
Write-Host 'Verified the existing Work and Personal archives, relay receipts and recovery checks.'
Write-Host 'Check Open Sillok at sign-in in Settings. Unlock every 24 hours to keep reminders running. Check Windows notification permissions for Sillok.'
