#Requires -Version 5.1
# Exercise the installer with disposable files and an in-memory invitation exchange.
$ErrorActionPreference = 'Stop'
$source = Split-Path -Parent $PSScriptRoot
foreach ($file in Get-ChildItem -LiteralPath $source -Filter '*.ps1' -File) {
    $errors = $null
    [void][System.Management.Automation.Language.Parser]::ParseFile($file.FullName,[ref]$null,[ref]$errors)
    if ($errors.Count) { throw $errors[0] }
}

function Test-SillokSetup([string]$base) {
    $owner = @{ id = [guid]::NewGuid(); fp = 'a' * 64 }
    $slots = foreach ($kind in @('work','personal')) {
        @{ kind=$kind; id=[guid]::NewGuid(); minimum=0; owners=@($owner) }
    }
    $sample = @{
        origin='https://example.invalid'; account=[guid]::NewGuid(); slots=$slots
        windowsUser='example'; macHost='mac'; databaseHash='b' * 64; legacyHash='c' * 64
        cliHash='d' * 64; cliVersion='2.0.0'; packageVersion='2.0.0.1'; recovered=@(); routines=@()
    }
    $config = Join-Path $base 'Expected.json'
    $sample | ConvertTo-Json -Depth 10 | Set-Content -Encoding UTF8 -LiteralPath $config
    foreach ($file in @('Profile.ps1', 'Device.ps1', 'Install-Sillok.ps1')) {
        Copy-Item -LiteralPath (Join-Path $source $file) -Destination $base
    }
    . (Join-Path $base 'Profile.ps1')
    . (Join-Path $base 'Device.ps1')
    function Assert-Rejected([scriptblock]$Call,[string]$Message) {
        try { & $Call } catch {
            if ($_.Exception.Message -notlike "*$Message*") { throw }
            Write-Host "Rejected: $Message"
            return
        }
        throw "Unexpected success for $Message"
    }
    # Live processes are unrelated to the disposable profile.
    function Get-Process { }
    $legacy = Join-Path $base 'cargo/sillok.exe'
    $store = Join-Path $base 'AppData/sillok'
    $oldRoot = Join-Path $base 'AppData/backup'
    [void][IO.Directory]::CreateDirectory($store)
    [void][IO.Directory]::CreateDirectory((Split-Path $legacy))
    $db = Join-Path $store 'sillok.db'
    [IO.File]::WriteAllText($db,'original data')
    [IO.File]::WriteAllText($legacy,'old app')
    $databaseHash = (Get-FileHash $db).Hash
    $legacyHash = (Get-FileHash $legacy).Hash
    [IO.File]::WriteAllText($db,'later edits')
    Assert-Rejected { Move-SillokLegacy } 'modified file'
    [IO.File]::WriteAllText($db,'original data')
    [IO.File]::WriteAllText("$db-wal",'another transaction')
    Assert-Rejected { Move-SillokLegacy } 'db-wal'
    [IO.File]::Delete("$db-wal")
    [void][IO.Directory]::CreateDirectory($oldRoot)
    [IO.File]::Move($legacy, (Join-Path $oldRoot 'sillok.exe'))
    Move-SillokLegacy
    if (-not (Test-SillokLegacy)) { throw 'Resume failed' }
    [void][IO.Directory]::CreateDirectory($store)
    [IO.File]::WriteAllText($db,'new vault')
    Move-SillokLegacy
    if ([IO.File]::ReadAllText($db) -ne 'new vault') { throw 'Rerun modified new vault' }
    Write-Host 'Legacy move, interrupted move, rerun with new vault passed'
    $winState = @{device='new-device';account=$expected.account;work='empty-work';personal='empty-personal'}
    $winLink = @{signed_in=$true;strict=$true;origin=$origin;fingerprint='new-fp';empty=@('empty-work','empty-personal');invitations=@()}
    $macLink = @{signed_in=$true;strict=$true;origin=$origin;fingerprint=$expected.slots[0].owners[0].fp}
    $macState = @{account=$expected.account;device=$expected.slots[0].owners[0].id;work=$expected.slots[0].id;personal=$expected.slots[1].id}
    $device = @{device=$winState.device;fp=$winLink.fingerprint}
    $contactFp = 'false-fingerprint'
    function Invoke-SillokRequest([string]$Request,[hashtable]$Payload,[switch]$OnMac) {
        if ($Request -eq 'connections') {return $winLink}
        if ($Request -eq 'state') {return $winState}
        if ($Payload.action -eq 'contact' -and $OnMac) {return @{result='contact';address=$Payload.address;fingerprint=$contactFp}}
        if ($Payload.action -eq 'invite' -and $OnMac) {
            $offer = @{scope=@{archive=$Payload.archive;stream='s'};id='i';pin='p';issuer=@{account=$expected.account;device=$macState.device};fingerprint=$macLink.fingerprint;history=$Payload.history;role=$Payload.role;expires_ms=[DateTimeOffset]::UtcNow.AddMinutes(1).ToUnixTimeMilliseconds()}
            $winLink.invitations=@($offer)
            return @{result='published';scope=$offer.scope;pin=$offer.pin}
        }
        if ($Payload.action -eq 'accept' -and -not $OnMac) {
            if ($Payload.issuer -cne $macLink.fingerprint -or $Payload.pin -cne 'p' -or $Payload.stream -cne 's') {throw 'Bad acceptance'}
            $winState[$Payload.kind]=$winLink.invitations[0].scope.archive
            return @{result='done'}
        }
        throw 'Unexpected control'
    }
    Assert-Rejected { Request-SillokGrant $expected.slots[0] $device $macState $macLink } 'fingerprint differs'
    $contactFp = $device.fp
    foreach ($slot in $expected.slots) {
        $posted = Request-SillokGrant $slot $device $macState $macLink
        $grant = Get-SillokOffer $slot $winLink
        $grant.expires_ms=0
        Assert-Rejected { Get-SillokOffer $slot $winLink } 'expired'
        $grant.expires_ms=[DateTimeOffset]::UtcNow.AddMinutes(1).ToUnixTimeMilliseconds()
        $grant.history='current'
        Assert-Rejected { Get-SillokOffer $slot $winLink } 'full history'
        $grant.history='full'
        $grant.fingerprint='unexpected'
        Assert-Rejected { Get-SillokOffer $slot $winLink } 'Unrecognized owner'
        $grant.fingerprint=$macLink.fingerprint
        $posted.pin='other'
        Assert-Rejected { Join-SillokSlot $slot $device $grant $posted } 'membership does not match'
        $posted.pin='p'
        $empty = $winLink.empty
        $winLink.empty=@()
        Assert-Rejected { Join-SillokSlot $slot $device $grant $posted } 'destination changed'
        $winLink.empty=$empty
        Join-SillokSlot $slot $device $grant $posted
    }
    if ($winState.work -ne $macState.work -or $winState.personal -ne $macState.personal) {throw 'Wrong slot'}
    Write-Host 'Two simulated grants accepted into correct slots.'
    $manifest = Join-Path $base 'SHA256SUMS'
    [IO.File]::WriteAllText($manifest, '')
    Assert-Rejected { & (Join-Path $base 'Install-Sillok.ps1') -CheckOnly } 'Missing checksum'
    [IO.File]::WriteAllText($manifest, ('0' * 64) + '  Expected.json')
    Assert-Rejected { & (Join-Path $base 'Install-Sillok.ps1') -CheckOnly } 'Modified setup file'
}

$dir = Join-Path ([IO.Path]::GetTempPath()) ('sillok-setup-' + [guid]::NewGuid())
$save = @($env:LOCALAPPDATA, $env:USERPROFILE, $env:SystemRoot)
[void][IO.Directory]::CreateDirectory($dir)
try {
    $env:LOCALAPPDATA = $dir
    $env:USERPROFILE = $dir
    if (-not $env:SystemRoot) { $env:SystemRoot = $dir }
    Test-SillokSetup $dir
} finally {
    $env:LOCALAPPDATA, $env:USERPROFILE, $env:SystemRoot = $save
    Remove-Item -LiteralPath $dir -Recurse -Force
}
