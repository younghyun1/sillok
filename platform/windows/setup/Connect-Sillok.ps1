#Requires -Version 5.1
[CmdletBinding()]
param([switch]$Manual, [switch]$SignInAgain)
. "$PSScriptRoot\Profile.ps1"
. "$PSScriptRoot\Device.ps1"
Assert-SillokHost
if (-not (Get-SillokPackage)) { throw 'Run Install-Sillok.ps1 first.' }

$links = Invoke-SillokRequest connections
if ($links.origin -and $links.origin -cne $origin) { throw 'This profile is associated with another service.' }
if (-not $links.signed_in -or $SignInAgain) { Start-SillokLogin }
$state = Invoke-SillokRequest state
$links = Invoke-SillokRequest connections
Assert-SillokService $links
if ($state.account -cne $expected.account -or $links.fingerprint -cnotmatch '^[a-f0-9]{64}$') {
    throw 'The account or device fingerprint does not match the expected format. Do not create a second account.'
}
$device = @{device=$state.device; fp=$links.fingerprint}
$recipient = "sillok2/device/$($state.account)/$($state.device)/$($device.fp)"
$macState = $null
$mode = if ($Manual) { 'manual' } else { 'ask' }
[void](Invoke-SillokRequest network @{action='sync'})
Start-Sleep -Seconds 2

foreach ($slot in $expected.slots) {
    $kind = $slot.kind
    $state = Invoke-SillokRequest state
    if ($state.$kind -ceq $slot.id) {
        Write-Host "Already joined $kind."
        continue
    }
    $destination = @($state.archives | Where-Object { $_.scope.archive -ceq $state.$kind -and $_.kind -ceq $kind })
    $links = Invoke-SillokRequest connections
    if ($destination.Count -ne 1 -or $destination[0].generation -ne 0 -or
        @($links.archives | Where-Object { $_.scope.archive -ceq $state.$kind }).Count -gt 0) {
        throw "Your local $kind archive is not empty or is already connected. No replacement attempted."
    }
    $grant = Get-SillokOffer $slot $links
    $posted = $null
    if (-not $grant) {
        if ($mode -eq 'ask') {
            Write-Host "New Windows device fingerprint: $($device.fp)"
            Write-Host 'Use your trusted Mac to grant this Windows device owner access and full history to both private archives.'
            $choice = Read-Host 'Type MAC to approve over your existing SSH connection, MANUAL to use another trusted device, or Enter to pause'
            if ($choice -eq 'MAC') { $mode = 'mac' }
            elseif ($choice -eq 'MANUAL') { $mode = 'manual' }
            else { Write-Host 'Resume with Connect-Sillok.ps1. Leave both slots empty.'; return }
        }
        if ($mode -eq 'mac') {
            if (-not $macState) {
                $macState = Invoke-SillokRequest state -OnMac
                $macLink = Invoke-SillokRequest connections -OnMac
                Assert-SillokService $macLink
                if ($macState.account -cne $expected.account) { throw 'Unexpected Mac account.' }
                Assert-SillokOwner $slot $macState.device $macLink.fingerprint
                Start-SillokLogin -OnMac
            }
            $macLink = Invoke-SillokRequest connections -OnMac
            $posted = Request-SillokGrant $slot $device $macState $macLink
            Write-Host "Mac approved $kind. Checking the invitation on Windows."
        } else {
            Write-Host "In Sillok on an existing trusted device, sign in again if prompted. Open Archives and access, then select $kind."
            Write-Host 'Grant this device access using its public recipient code. Compare the full fingerprint before approving owner access with full history.'
            Write-Host $recipient
            [void](Read-Host "Press Enter after granting $kind")
        }
        [void](Invoke-SillokRequest network @{action='sync'})
        $until = [DateTime]::UtcNow.AddSeconds(90)
        do {
            Start-Sleep -Seconds 2
            $grant = Get-SillokOffer $slot (Invoke-SillokRequest connections)
        } until ($grant -or [DateTime]::UtcNow -ge $until)
        if (-not $grant) { throw "No matching $kind invitation yet. Resume with Connect-Sillok.ps1 when it arrives." }
    }
    Join-SillokSlot $slot $device $grant $posted
}
[void](Invoke-SillokRequest network @{action='sync'})
& "$PSScriptRoot\Check-Sillok.ps1" -WaitSeconds 900
