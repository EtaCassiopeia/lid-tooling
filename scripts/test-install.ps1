# Offline checks of install.ps1's checksum handling.
#
# Invoke-WebRequest is replaced by a function of the same name (functions take
# precedence over cmdlets), so no network is used. The case is passed in a
# global variable because the stub runs inside install.ps1's script scope. Each case starts with an
# existing lidc.exe in the install directory and checks whether the script
# replaced it.
#
# Usage: powershell -File scripts/test-install.ps1   (or pwsh -File ...)

Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"

$Installer = Join-Path $PSScriptRoot "..\install.ps1"
$global:LidInstallTestMode = ""

function Invoke-WebRequest {
    param([string]$Uri, [string]$OutFile, [switch]$UseBasicParsing)
    if ($Uri.EndsWith(".sha256")) {
        switch ($global:LidInstallTestMode) {
            "missing"   { throw "404 Not Found: $Uri" }
            "mismatch"  { $sum = "0" * 64 }
            "malformed" { $sum = "not-a-checksum" }
            "valid"     { $sum = (Get-FileHash -Algorithm SHA256 ($OutFile -replace '\.sha256$', '')).Hash.ToLower() }
            "star"      { $sum = (Get-FileHash -Algorithm SHA256 ($OutFile -replace '\.sha256$', '')).Hash.ToLower() }
        }
        $name = Split-Path -Leaf ($Uri -replace '\.sha256$', '')
        $line = if ($global:LidInstallTestMode -eq "star") { "$sum *$name`n" } else { "$sum  $name`n" }
        [IO.File]::WriteAllText($OutFile, $line)
    } else {
        [IO.File]::WriteAllText($OutFile, "new binary")
    }
}

$failures = 0

function Test-Case {
    param([string]$Mode, [bool]$ShouldInstall, [string]$ErrorLike)
    $global:LidInstallTestMode = $Mode
    $dir = Join-Path ([IO.Path]::GetTempPath()) ([guid]::NewGuid())
    New-Item -ItemType Directory -Path $dir | Out-Null
    $lidc = Join-Path $dir "lidc.exe"
    [IO.File]::WriteAllText($lidc, "old binary")

    $err = $null
    try {
        & $Installer -Version "v9.9.9" -Dir $dir *> $null
    } catch {
        $err = $_.Exception.Message
    }

    $content = [IO.File]::ReadAllText($lidc)
    $problems = @()
    if ($ShouldInstall) {
        if ($err) { $problems += "failed: $err" }
        if ($content -ne "new binary") { $problems += "lidc.exe was not replaced" }
    } else {
        if (-not $err) { $problems += "did not fail" }
        elseif ($err -notlike $ErrorLike) { $problems += "wrong error: $err" }
        if ($content -ne "old binary") { $problems += "lidc.exe was replaced" }
    }
    Remove-Item -Recurse -Force $dir

    if ($problems.Count -eq 0) {
        Write-Host "ok   $Mode"
    } else {
        Write-Host "FAIL $Mode - $($problems -join '; ')"
        $script:failures++
    }
}

Test-Case -Mode "valid"     -ShouldInstall $true
Test-Case -Mode "star"      -ShouldInstall $true
Test-Case -Mode "mismatch"  -ShouldInstall $false -ErrorLike "Checksum mismatch for lidc-*"
Test-Case -Mode "malformed" -ShouldInstall $false -ErrorLike "Malformed checksum file*"
Test-Case -Mode "missing"   -ShouldInstall $false -ErrorLike "404*"

Remove-Variable -Scope Global LidInstallTestMode
if ($failures -gt 0) { throw "$failures install.ps1 check(s) failed" }
Write-Host "all install.ps1 checks passed"
