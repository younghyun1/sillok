# Run with the caller's own unlocked helper. No passwords, approver codes or private keys are stored here.
$sshPath = Join-Path $env:SystemRoot 'System32\OpenSSH\ssh.exe'
$sshArgs = @('-T','-o','ConnectTimeout=8','-o','BatchMode=yes','-o','StrictHostKeyChecking=yes',$expected.macHost)

function Invoke-SillokRequest([string]$Request, [hashtable]$Payload, [switch]$OnMac) {
    $message = @{request=$Request}
    if ($null -ne $Payload) { $message.payload = $Payload }
    $wire = ConvertTo-Json -InputObject $message -Depth 12 -Compress
    if ($OnMac) {
        $raw = $wire | & $sshPath @sshArgs 'sillok vault request'
    } else {
        $raw = $wire | & $cli vault request
    }
    if ($LASTEXITCODE -ne 0 -or -not $raw) {
        if ($OnMac) { throw 'Mac request failed. Unlock the Mac and Sillok, or use manual pairing. No SSH trust settings were changed.' }
        throw "The Windows helper could not complete $Request. Check the error above and unlock Sillok before retrying."
    }
    $reply = $raw | ConvertFrom-Json
    if ($reply.reply -cne $Request) { throw "Unexpected reply to $Request." }
    return $reply.payload
}

function Assert-SillokService($Connection) {
    if (-not $Connection.signed_in -or -not $Connection.strict -or $Connection.origin -cne $origin) {
        throw 'Expected a strict connection to the existing Sillok service.'
    }
}

function Start-SillokLogin([switch]$OnMac) {
    $login = Invoke-SillokRequest network @{action='connect'; origin=$origin; strict=$true; invite=$null} -OnMac:$OnMac
    $signInPattern = '^' + [regex]::Escape($origin) + '/signin/#[a-zA-Z0-9_-]{43}\z'
    if ($login.result -cne 'browser' -or $login.url -cnotmatch $signInPattern) {
        throw 'The helper did not return a valid sign-in for this service.'
    }
    if ($OnMac) {
        # The callback listens on the Mac. Keep the browser on that machine.
        $login.url | & $sshPath @sshArgs 'read -l url; and /usr/bin/open (string trim -- $url)'
        if ($LASTEXITCODE -ne 0) { throw 'Could not open the sign-in on the Mac.' }
        [void](Read-Host 'Complete sign-in in the Mac browser. Once it confirms approval, press Enter here')
    } else {
        Start-Process -FilePath $login.url
        Write-Host 'Sign in on Windows using the existing account. Leave this window and Sillok open.'
    }
    $until = [DateTime]::UtcNow.AddMinutes(5)
    do {
        Start-Sleep -Seconds 2
        $link = Invoke-SillokRequest connections -OnMac:$OnMac
        if ($link.signed_in -and $link.online) {
            Assert-SillokService $link
            return
        }
    } while ([DateTime]::UtcNow -lt $until)
    throw 'Sign-in did not finish. Re-run Connect-Sillok.ps1 to resume.'
}

function Assert-SillokOwner($Slot, [string]$Device, [string]$Fingerprint) {
    $known = @($Slot.owners | Where-Object { $_.id -ceq $Device -and $_.fp -ceq $Fingerprint })
    if ($known.Count -ne 1) { throw "Unrecognized owner for $($Slot.kind). Verify the device from an existing installation." }
}

function Get-SillokOffer($Slot, $Links) {
    $offers = @($Links.invitations | Where-Object { $_.scope.archive -ceq $Slot.id })
    if ($offers.Count -eq 0) { return }
    if ($offers.Count -ne 1) { throw 'Multiple invitations for this archive. Check them in Sillok.' }
    $grant = $offers[0]
    if ($grant.issuer.account -cne $expected.account -or $grant.role -cne 'owner' -or
        $grant.history -cne 'full' -or $grant.expires_ms -le [DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds()) {
        throw "The $($Slot.kind) invitation is expired or does not grant the expected full history to this account."
    }
    Assert-SillokOwner $Slot $grant.issuer.device $grant.fingerprint
    return $grant
}

function Request-SillokGrant($Slot, $Device, $MacState, $MacLink) {
    Assert-SillokService $MacLink
    $kind = $Slot.kind
    if ($MacState.account -cne $expected.account -or $MacState.$kind -cne $Slot.id) {
        throw 'The Mac account or archive does not match.'
    }
    Assert-SillokOwner $Slot $MacState.device $MacLink.fingerprint
    $address = @{account=$expected.account; device=$Device.device}
    $found = Invoke-SillokRequest network @{action='contact'; address=$address} -OnMac
    if ($found.result -cne 'contact' -or $found.address.account -cne $address.account -or
        $found.address.device -cne $address.device -or $found.fingerprint -cne $Device.fp) {
        throw 'The service fingerprint differs from the local Windows fingerprint. No invitation sent.'
    }
    $request = @{action='invite'; archive=$Slot.id; address=$address; fingerprint=$Device.fp; role='owner'; history='full'}
    $posted = Invoke-SillokRequest network $request -OnMac
    if ($posted.result -cne 'published' -or $posted.scope.archive -cne $Slot.id) {
        throw 'Unexpected invitation reply. Check the existing invitations before retrying.'
    }
    return $posted
}

function Join-SillokSlot($Slot, $Device, $Grant, $Posted) {
    $kind = $Slot.kind
    $current = Invoke-SillokRequest state
    $links = Invoke-SillokRequest connections
    Assert-SillokService $links
    $fresh = Get-SillokOffer $Slot $links
    if (-not $fresh -or $current.device -cne $Device.device -or $current.account -cne $expected.account -or
        $links.fingerprint -cne $Device.fp -or $links.empty -notcontains $current.$kind -or
        $fresh.id -cne $Grant.id -or $fresh.pin -cne $Grant.pin -or $fresh.scope.stream -cne $Grant.scope.stream) {
        throw "Invitation or destination changed. Leave the $kind archive untouched and check its contents."
    }
    if ($Posted -and ($Posted.scope.stream -cne $fresh.scope.stream -or $Posted.pin -cne $fresh.pin)) {
        throw 'The membership does not match the approval from the Mac.'
    }
    $name = if ($kind -eq 'work') { 'Work' } else { 'Personal' }
    $accept = @{action='accept'; stream=$fresh.scope.stream; issuer=$fresh.fingerprint; pin=$fresh.pin; name=$name; kind=$kind}
    $answer = Invoke-SillokRequest network $accept
    if ($answer.result -cne 'done' -or (Invoke-SillokRequest state).$kind -cne $Slot.id) {
        throw "Could not verify the new $name binding."
    }
    Write-Host "Joined the existing $name archive."
}
