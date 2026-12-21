#Requires -Version 5.1
#Requires -RunAsAdministrator
param([Parameter(Mandatory)][ValidatePattern('^[a-fA-F0-9]{64}$')][string]$PackageHash)
# Only package registration needs elevation. Keep the account and data steps unelevated.
$ErrorActionPreference = 'Stop'
try {
    $file = Join-Path $PSScriptRoot 'Sillok.msix'
    if ((Get-FileHash -LiteralPath $file -Algorithm SHA256).Hash -ne $PackageHash) {
        throw 'Unexpected Sillok package hash.'
    }
    if (-not (Get-Command Add-AppxPackage).Parameters.ContainsKey('AllowUnsigned')) {
        throw 'This installer needs Windows 11 and the inbox Windows PowerShell Appx module.'
    }
    Add-AppxPackage -Path $file -AllowUnsigned -ErrorAction Stop
    exit 0
} catch {
    Write-Warning $_.Exception.Message
    [void](Read-Host 'Press Enter to return to setup')
    exit 1
}
