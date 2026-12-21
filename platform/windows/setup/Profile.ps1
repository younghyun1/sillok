#Requires -Version 5.1
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version 3
$expected = Get-Content -Raw -Encoding UTF8 -LiteralPath (Join-Path $PSScriptRoot 'Expected.json') | ConvertFrom-Json
$origin = $expected.origin
if ($origin -cnotmatch '^https://[a-z0-9.-]+(:[0-9]{1,5})?$' -or
    -not [Uri]::IsWellFormedUriString($origin, [UriKind]::Absolute)) {
    throw 'Set the bare HTTPS origin of the existing service in Expected.json.'
}
if ($expected.macHost -cnotmatch '^[a-zA-Z0-9][a-zA-Z0-9_.-]*$') { throw 'Invalid SSH host alias.' }
if ([guid]$expected.account -eq [guid]::Empty -or -not $expected.windowsUser -or
    -not $expected.cliVersion -or -not $expected.packageVersion) {
    throw 'Missing account, profile or package metadata.'
}
foreach ($digest in @($expected.databaseHash, $expected.legacyHash, $expected.cliHash)) {
    if ($digest -notmatch '^[0-9a-f]{64}$') { throw 'Invalid SHA-256 digest in Expected.json.' }
}
foreach ($check in $expected.recovered) {
    if ([guid]$check.record -eq [guid]::Empty -or [guid]$check.event -eq [guid]::Empty) {
        throw 'Invalid recovered Work record or event.'
    }
}
foreach ($routine in $expected.routines) {
    if ([guid]$routine -eq [guid]::Empty) { throw 'Invalid routine identifier.' }
}
if ($expected.slots.Count -ne 2 -or $expected.slots.kind -cnotcontains 'work' -or
    $expected.slots.kind -cnotcontains 'personal' -or $expected.slots[0].id -eq $expected.slots[1].id) {
    throw 'Expected one Work archive and one distinct Personal archive.'
}
foreach ($slot in $expected.slots) {
    if ([guid]$slot.id -eq [guid]::Empty -or $slot.minimum -lt 0 -or $slot.owners.Count -lt 1) {
        throw 'Check the trusted archive metadata in Expected.json.'
    }
    foreach ($owner in $slot.owners) {
        if ([guid]$owner.id -eq [guid]::Empty -or $owner.fp -cnotmatch '^[a-f0-9]{64}$') {
            throw 'Invalid trusted device identity.'
        }
    }
}
$packageName = 'dev.cyh.Sillok'
$store = Join-Path $env:LOCALAPPDATA 'sillok'
$oldRoot = Join-Path $env:LOCALAPPDATA 'Sillok-1.2-preserved'
$legacy = Join-Path $env:USERPROFILE '.cargo\bin\sillok.exe'
$cli = Join-Path $env:LOCALAPPDATA 'Microsoft\WindowsApps\sillok.exe'
$databaseHash = $expected.databaseHash
$legacyHash = $expected.legacyHash

function Assert-SillokHost {
    if ($env:OS -ne 'Windows_NT' -or $env:PROCESSOR_ARCHITECTURE -ne 'AMD64' -or
        $PSVersionTable.PSEdition -ne 'Desktop' -or [Environment]::OSVersion.Version.Build -lt 22000) {
        throw 'Run this from 64-bit Windows PowerShell on Windows 11.'
    }
    if ((Split-Path -Leaf $env:USERPROFILE) -ne $expected.windowsUser -or $env:SILLOK_STORE -or $env:SILLOK_LEGACY_STORE) {
        throw 'Use the intended Windows profile with the standard store and no legacy store override.'
    }
    $principal = [Security.Principal.WindowsPrincipal]::new([Security.Principal.WindowsIdentity]::GetCurrent())
    if ($principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
        throw 'Use a normal PowerShell window. Setup will ask for elevation only for package registration.'
    }
}

function Assert-SillokFile([string]$Path, [string]$Digest) {
    $entry = Get-Item -LiteralPath $Path -Force
    if (($entry.Attributes -band [IO.FileAttributes]::ReparsePoint) -or
        (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash -ne $Digest) {
        throw "Unexpected or modified file at $Path. Stop and reconcile this copy before continuing."
    }
}

function Get-SillokPackage {
    $app = Get-AppxPackage -Name $packageName
    if ($app) {
        if (@($app).Count -ne 1 -or $app.Version -ne $expected.packageVersion -or $app.Status -ne 'Ok' -or
            $app.Publisher -notmatch '311729368913984317654407730594956997722\s*=\s*1') {
            throw 'Found another Sillok package. Leave it in place and review its version and identity.'
        }
        Assert-SillokFile (Join-Path $app.InstallLocation 'sillok.exe') $expected.cliHash
        if (-not (Test-Path -LiteralPath $cli)) {
            throw 'Enable the Sillok app execution alias in Windows Settings, then retry.'
        }
        $banner = & $cli --version
        if ($LASTEXITCODE -ne 0 -or $banner -ne "sillok $($expected.cliVersion)") { throw 'Unexpected Sillok execution alias.' }
    }
    return $app
}

function Test-SillokLegacy {
    foreach ($path in @($oldRoot, $store)) {
        if ((Test-Path -LiteralPath $path) -and ((Get-Item -Force -LiteralPath $path).Attributes -band [IO.FileAttributes]::ReparsePoint)) {
            throw "Unexpected redirect at $path."
        }
    }
    $prior = Join-Path $oldRoot 'data'
    $saved = Join-Path $oldRoot 'sillok.exe'
    if (Test-Path -LiteralPath $prior) {
        Assert-SillokFile (Join-Path $prior 'sillok.db') $databaseHash
        Assert-SillokFile $saved $legacyHash
        if (Test-Path -LiteralPath $legacy) { throw 'A second Cargo CLI has appeared. Check your PATH.' }
        return $true
    }
    if (Get-Process -Name 'sillok','sillok-desktop','sillok-helper' -ErrorAction SilentlyContinue) {
        throw 'Close Sillok and any active command, then retry.'
    }
    Assert-SillokFile (Join-Path $store 'sillok.db') $databaseHash
    foreach ($ext in @('-wal','-shm','-journal','.keys','.upgrade','.trusted')) {
        if (Test-Path -LiteralPath (Join-Path $store "sillok.db$ext")) {
            throw "Found sillok.db$ext. Close the old app and check for new data."
        }
    }
    if (Test-Path -LiteralPath $saved) {
        Assert-SillokFile $saved $legacyHash
        if (Test-Path -LiteralPath $legacy) { throw 'Two copies of the old CLI are present.' }
    } else {
        Assert-SillokFile $legacy $legacyHash
    }
    return $false
}

function Move-SillokLegacy {
    if (Test-SillokLegacy) { return }
    [void][IO.Directory]::CreateDirectory($oldRoot)
    $saved = Join-Path $oldRoot 'sillok.exe'
    if (Test-Path -LiteralPath $legacy) { [IO.File]::Move($legacy, $saved) }
    try {
        Assert-SillokFile (Join-Path $store 'sillok.db') $databaseHash
        [IO.Directory]::Move($store, (Join-Path $oldRoot 'data'))
    } catch {
        if (-not (Test-Path -LiteralPath $legacy)) { [IO.File]::Move($saved, $legacy) }
        throw
    }
    Write-Host "Preserved the old CLI and plaintext profile at $oldRoot"
}
