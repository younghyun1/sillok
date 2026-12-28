#Requires -Version 5.1
[CmdletBinding()]
param([switch]$CheckOnly)
$ErrorActionPreference = 'Stop'

$required = @('Install-Sillok.ps1', 'Register-Sillok.ps1', 'Profile.ps1', 'Connect-Sillok.ps1',
              'Device.ps1', 'Check-Sillok.ps1', 'Expected.json', 'Sillok.msix')
$verified = @{}
foreach ($line in Get-Content -LiteralPath (Join-Path $PSScriptRoot 'SHA256SUMS')) {
    if ($line -notmatch '^([a-f0-9]{64})  ([a-zA-Z0-9][a-zA-Z0-9.-]+)$') { throw 'Invalid checksum entry.' }
    $name = $Matches[2]
    $path = Join-Path $PSScriptRoot $name
    $digest = $Matches[1]
    if ($verified.ContainsKey($name)) { throw "Duplicate checksum for $name." }
    if ((Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash -ne $digest) { throw "Modified setup file: $path" }
    $verified[$name] = $digest
}
foreach ($name in $required) {
    if (-not $verified.ContainsKey($name)) { throw "Missing checksum for $name." }
}
. "$PSScriptRoot\Profile.ps1"
Assert-SillokHost
$moved = Test-SillokLegacy
Write-Host 'Setup and the preserved 1.2 data match their expected hashes.'
if ($CheckOnly) { return }

$app = Get-SillokPackage
if (-not $app) {
    Write-Host 'Windows 11 requires administrator approval for this local unsigned MSIX. It contains executable code and is installed for all users.'
    Write-Host 'Only your profile will be linked. No certificates or permanent policy changes are installed.'
    $registration = Join-Path $PSScriptRoot 'Register-Sillok.ps1'
    $engine = Join-Path $env:SystemRoot 'System32\WindowsPowerShell\v1.0\powershell.exe'
    $registrationArgs = '-NoProfile -ExecutionPolicy RemoteSigned -File "' + $registration + '" -PackageHash ' + $verified['Sillok.msix']
    $proc = Start-Process -FilePath $engine -Verb RunAs -ArgumentList $registrationArgs -PassThru -Wait
    if ($proc.ExitCode -ne 0) { throw 'Registration did not complete. No profile changes were requested.' }
    $app = Get-SillokPackage
    if (-not $app) { throw 'Package unavailable to this user. The legacy data is untouched.' }
}
if (-not $moved) { Move-SillokLegacy }

Write-Host '1. In Sillok, create a new local vault. Choose your own password and save the recovery key offline.'
Write-Host '   If resuming, unlock the existing vault instead. Keep the 24-hour option on for automatic resume on a personal device.'
Write-Host '2. Leave Today empty. Do not add, import or publish anything before both archives are linked.'
Write-Host '3. Unlock the Mac and its Sillok app if you plan to approve from there.'
Start-Process -FilePath (Join-Path $env:SystemRoot 'explorer.exe') -ArgumentList ('shell:AppsFolder\' + $app.PackageFamilyName + '!Sillok')
[void](Read-Host 'When Today is open and unlocked, return here and press Enter')
& "$PSScriptRoot\Connect-Sillok.ps1"
