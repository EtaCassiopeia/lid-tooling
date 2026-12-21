# Offline checks of install.ps1's checksum handling and of its rollback.
#
# Invoke-WebRequest is replaced by a function of the same name (functions take
# precedence over cmdlets), so no network is used. The case is passed in global
# variables because the stub runs inside install.ps1's script scope: the mode
# says what the stub serves as a .sha256 file, and LidInstallFailBin which
# binary gets it (the others get a valid checksum; empty means all of them).
# Each case starts with an existing lidc.exe in the install directory and
# checks whether the script replaced it, and that nothing else was added when
# it should fail.
#
# install.ps1 adds each case's install directory to the persistent User PATH.
# Afterwards the test takes out the entries it added and leaves the rest of the
# User PATH alone, whatever another process did to it meanwhile: the raw value
# keeps its %VAR% references, and the value its registry kind.
#
# Usage: powershell -File scripts/test-install.ps1   (or pwsh -File ...)

Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"

$Installer = Join-Path $PSScriptRoot "..\install.ps1"
$global:LidInstallTestMode = ""
$global:LidInstallFailBin = ""

function Invoke-WebRequest {
    param([string]$Uri, [string]$OutFile, [switch]$UseBasicParsing)
    if ($Uri.EndsWith(".sha256")) {
        $asset = Split-Path -Leaf ($Uri -replace '\.sha256$', '')
        $mode = $global:LidInstallTestMode
        if ($global:LidInstallFailBin -and -not $asset.StartsWith("$($global:LidInstallFailBin)-")) { $mode = "valid" }
        switch ($mode) {
            "missing"   { throw "404 Not Found: $Uri" }
            "mismatch"  { $sum = "0" * 64 }
            "malformed" { $sum = "not-a-checksum" }
            "valid"     { $sum = (Get-FileHash -Algorithm SHA256 ($OutFile -replace '\.sha256$', '')).Hash.ToLower() }
            "star"      { $sum = (Get-FileHash -Algorithm SHA256 ($OutFile -replace '\.sha256$', '')).Hash.ToLower() }
        }
        $name = Split-Path -Leaf ($Uri -replace '\.sha256$', '')
        $line = if ($mode -eq "star") { "$sum *$name`n" } else { "$sum  $name`n" }
        [IO.File]::WriteAllText($OutFile, $line)
    } else {
        [IO.File]::WriteAllText($OutFile, "new binary")
    }
}

$failures = 0
$AddedDirs = @()

# A new install directory holding $Files (name = content).
function New-InstallDir {
    param([hashtable]$Files)
    $dir = Join-Path ([IO.Path]::GetTempPath()) ([guid]::NewGuid())
    New-Item -ItemType Directory -Path $dir | Out-Null
    $script:AddedDirs += $dir
    foreach ($name in $Files.Keys) { [IO.File]::WriteAllText((Join-Path $dir $name), $Files[$name]) }
    return $dir
}

function Test-Case {
    param([string]$Mode, [bool]$ShouldInstall, [string]$ErrorLike, [string]$FailBin = "", [switch]$Mcp, [switch]$Lsp)
    $global:LidInstallTestMode = $Mode
    $global:LidInstallFailBin = $FailBin
    $dir = New-InstallDir @{ "lidc.exe" = "old binary" }
    $lidc = Join-Path $dir "lidc.exe"

    $err = $null
    try {
        & $Installer -Version "v9.9.9" -Dir $dir -Mcp:$Mcp -Lsp:$Lsp *> $null
    } catch {
        $err = $_.Exception.Message
    }

    $content = [IO.File]::ReadAllText($lidc)
    $wanted = @("lidc")
    if ($Mcp) { $wanted += "lid-mcp" }
    if ($Lsp) { $wanted += "lid-lsp" }
    $problems = @()
    if ($ShouldInstall) {
        if ($err) { $problems += "failed: $err" }
        foreach ($bin in $wanted) {
            $exe = Join-Path $dir "$bin.exe"
            if (-not (Test-Path $exe) -or [IO.File]::ReadAllText($exe) -ne "new binary") { $problems += "$bin.exe was not installed" }
        }
    } else {
        if (-not $err) { $problems += "did not fail" }
        elseif ($err -notlike $ErrorLike) { $problems += "wrong error: $err" }
        if ($content -ne "old binary") { $problems += "lidc.exe was replaced" }
        $left = @(Get-ChildItem -Name $dir)
        if ($left.Count -ne 1) { $problems += "install dir holds: $($left -join ' ')" }
    }
    Remove-Item -Recurse -Force $dir

    $label = "$Mode"
    if ($FailBin) { $label += " ($FailBin)" }
    if ($Mcp) { $label += " -Mcp" }
    if ($Lsp) { $label += " -Lsp" }
    if ($problems.Count -eq 0) {
        Write-Host "ok   $label"
    } else {
        Write-Host "FAIL $label - $($problems -join '; ')"
        $script:failures++
    }
}

function Assert-That {
    param([bool]$Condition, [string]$Label, [string]$Detail = "")
    if ($Condition) {
        Write-Host "ok   $Label"
    } else {
        Write-Host "FAIL $Label - $Detail"
        $script:failures++
    }
}

# The User PATH as the registry holds it. [Environment]::GetEnvironmentVariable
# returns it expanded and does not say which kind it is.
function Get-UserPath {
    param([string]$Name = "Path")
    $key = [Microsoft.Win32.Registry]::CurrentUser.CreateSubKey("Environment")
    try {
        $exists = $key.GetValueNames() -contains $Name
        $kind = [Microsoft.Win32.RegistryValueKind]::ExpandString
        if ($exists) { $kind = $key.GetValueKind($Name) }
        return @{ Exists = $exists; Raw = $key.GetValue($Name, "", "DoNotExpandEnvironmentNames"); Kind = $kind }
    } finally {
        $key.Close()
    }
}

# Writes back what Get-UserPath returned: deletes the value if it did not exist.
function Set-UserPath {
    param([hashtable]$Value, [string]$Name = "Path")
    $key = [Microsoft.Win32.Registry]::CurrentUser.CreateSubKey("Environment")
    try {
        if ($Value.Exists) { $key.SetValue($Name, $Value.Raw, $Value.Kind) } else { $key.DeleteValue($Name, $false) }
    } finally {
        $key.Close()
    }
}

# The file names in $Dir, space-separated. In ordinal order: Sort-Object puts "-"
# in a different place in Windows PowerShell than in pwsh.
function Get-Names {
    param([string]$Dir)
    $names = [string[]]@(Get-ChildItem -Name $Dir)
    [Array]::Sort($names, [StringComparer]::Ordinal)
    return $names -join " "
}

# Runs install.ps1 -Mcp with valid checksums; returns its error message, or "".
function Install-Mcp {
    param([string]$InstallDir)
    $global:LidInstallTestMode = "valid"
    $global:LidInstallFailBin = ""
    try {
        & $Installer -Version "v9.9.9" -Dir $InstallDir -Mcp *> $null
        return ""
    } catch {
        return "$_"
    }
}

# Upgrading while lid-mcp.exe runs, as it does during an agent session.
function Test-RunningUpgrade {
    $dir = New-InstallDir @{ "lidc.exe" = "old binary" }
    $mcp = Join-Path $dir "lid-mcp.exe"
    Copy-Item "$env:SystemRoot\System32\PING.EXE" $mcp
    $process = Start-Process -PassThru -WindowStyle Hidden $mcp -ArgumentList "-n", "60", "127.0.0.1"
    try {
        Start-Sleep -Seconds 1
        if ($process.HasExited) { throw "the stand-in for a running lid-mcp.exe did not keep running" }
        $err = Install-Mcp $dir
        Assert-That ($err -eq "") "a running lid-mcp.exe is upgraded" $err
        Assert-That (-not $process.HasExited) "the running lid-mcp.exe is left running"
        foreach ($bin in "lidc.exe", "lid-mcp.exe") {
            $new = (Get-Item (Join-Path $dir $bin)).Length -eq "new binary".Length
            Assert-That $new "$bin is the new one after upgrading a running lid-mcp.exe"
        }
    } finally {
        Stop-Process -Force -InputObject $process -ErrorAction SilentlyContinue
        $process.WaitForExit()
    }
    # The old lid-mcp.exe could not be deleted while it ran; the next install does it.
    $err = Install-Mcp $dir
    $left = Get-Names $dir
    Assert-That ($err -eq "" -and $left -eq "lid-mcp.exe lidc.exe") "the next install removes the old lid-mcp.exe" "$err; install dir holds: $left"
    Remove-Item -Recurse -Force $dir
}

# lid-mcp.exe cannot even be renamed, so the install fails after replacing lidc.exe.
function Test-Rollback {
    $dir = New-InstallDir @{ "lidc.exe" = "old binary"; "lid-mcp.exe" = "old mcp" }
    $lock = [IO.File]::Open((Join-Path $dir "lid-mcp.exe"), "Open", "Read", "None")
    try { $err = Install-Mcp $dir } finally { $lock.Close() }
    $lidc = [IO.File]::ReadAllText((Join-Path $dir "lidc.exe"))
    $mcp = [IO.File]::ReadAllText((Join-Path $dir "lid-mcp.exe"))
    $left = Get-Names $dir
    Assert-That ($err -ne "") "an install that cannot replace lid-mcp.exe fails" "it did not"
    Assert-That ($lidc -eq "old binary" -and $mcp -eq "old mcp") "a failed install puts the previous binaries back" "lidc.exe: $lidc; lid-mcp.exe: $mcp"
    Assert-That ($left -eq "lid-mcp.exe lidc.exe") "a failed install leaves no other files" "install dir holds: $left"
    Remove-Item -Recurse -Force $dir
}

# $Raw without $Entries. Whole entries are compared, ignoring case and one
# trailing "\"; the others, empty ones included, stay as they are.
function Remove-PathEntries {
    param([string]$Raw, [string[]]$Entries)
    $drop = @($Entries | ForEach-Object { $_ -replace '\\$', '' })
    return (@($Raw -split ";" | Where-Object { ($_ -replace '\\$', '') -notin $drop }) -join ";")
}

# Takes $Entries out of the User PATH as it is now. $Original says which kind
# to give the value, and whether to delete it if nothing is left.
function Remove-UserPathEntries {
    param([hashtable]$Original, [string[]]$Entries)
    $raw = Remove-PathEntries (Get-UserPath).Raw $Entries
    Set-UserPath @{ Exists = ($Original.Exists -or $raw -ne ""); Raw = $raw; Kind = $Original.Kind }
}

$cases = @(
    @{ Label = "drops the entry";                       Raw = "C:\a;C:\t\x;%USERPROFILE%\b"; Want = "C:\a;%USERPROFILE%\b" }
    @{ Label = "ignores case and a trailing backslash"; Raw = "C:\a;C:\T\X\;C:\b";           Want = "C:\a;C:\b" }
    @{ Label = "keeps a longer entry";                  Raw = "C:\t\x2;C:\t\x";               Want = "C:\t\x2" }
    @{ Label = "changes nothing without a match";       Raw = "C:\a;;C:\b\;";                 Want = "C:\a;;C:\b\;" }
    @{ Label = "can leave nothing";                     Raw = "C:\t\x";                       Want = "" }
)
foreach ($case in $cases) {
    $got = Remove-PathEntries $case.Raw @("C:\t\x")
    Assert-That ($got -ceq $case.Want) "Remove-PathEntries $($case.Label)" "got '$got'"
}

# On a scratch value, so the real Path is never deleted.
$scratch = "LidInstallTestPath"
$absent = Get-UserPath $scratch
Set-UserPath @{ Exists = $true; Raw = "%USERPROFILE%\x"; Kind = [Microsoft.Win32.RegistryValueKind]::ExpandString } $scratch
$written = Get-UserPath $scratch
Set-UserPath $absent $scratch
Assert-That ($written.Raw -eq "%USERPROFILE%\x" -and $written.Kind -eq "ExpandString") "user path helpers keep the raw value" "got $($written.Kind) '$($written.Raw)'"
Assert-That (-not $absent.Exists -and -not (Get-UserPath $scratch).Exists) "user path helpers delete a value that did not exist"

$marker = "%USERPROFILE%\lid-install-test-marker"
$concurrent = "C:\lid-install-test-concurrent"
$savedUserPath = Get-UserPath
$savedPath = $env:PATH
try {
    Set-UserPath @{
        Exists = $true
        Raw    = (@($savedUserPath.Raw, $marker) | Where-Object { $_ }) -join ";"
        Kind   = [Microsoft.Win32.RegistryValueKind]::ExpandString
    }
    Test-Case -Mode "valid"     -ShouldInstall $true
    # Another process adds an entry while the cases run; the cleanup must keep it.
    $edited = Get-UserPath
    $edited.Raw = "$($edited.Raw);$concurrent"
    Set-UserPath $edited
    Test-Case -Mode "star"      -ShouldInstall $true
    Test-Case -Mode "mismatch"  -ShouldInstall $false -ErrorLike "Checksum mismatch for lidc-*"
    Test-Case -Mode "malformed" -ShouldInstall $false -ErrorLike "Malformed checksum file*"
    Test-Case -Mode "missing"   -ShouldInstall $false -ErrorLike "404*"
    Test-Case -Mode "valid"     -ShouldInstall $true  -Mcp -Lsp
    # All or nothing: a bad checksum for any requested binary installs none of them.
    Test-Case -Mode "mismatch"  -ShouldInstall $false -ErrorLike "Checksum mismatch for lid-mcp-*" -FailBin "lid-mcp" -Mcp
    Test-Case -Mode "missing"   -ShouldInstall $false -ErrorLike "404*" -FailBin "lid-lsp" -Mcp -Lsp
    Test-RunningUpgrade
    Test-Rollback
    $after = Get-UserPath
    Assert-That ($after.Kind -eq "ExpandString") "install.ps1 keeps the User PATH's registry kind" "it is $($after.Kind)"
    Assert-That (($after.Raw -split ";") -contains $marker) "install.ps1 keeps %VAR% entries of the User PATH unexpanded" "the User PATH is '$($after.Raw)'"
} finally {
    Remove-UserPathEntries $savedUserPath ($AddedDirs + $marker)
    $cleaned = Get-UserPath
    Remove-UserPathEntries $savedUserPath @($concurrent)
    # Explorer has seen the cases' directories (install.ps1 announces them): have
    # it read the restored PATH.
    if ("LidTooling.User32" -as [type]) {
        $result = [UIntPtr]::Zero
        [LidTooling.User32]::SendMessageTimeout([IntPtr]0xffff, 0x1A, [UIntPtr]::Zero, "Environment", 2, 5000, [ref]$result) | Out-Null
    }
    $env:PATH = $savedPath
    Remove-Variable -Scope Global LidInstallTestMode, LidInstallFailBin
}
$left = @($cleaned.Raw -split ";" | Where-Object { $_ -in ($AddedDirs + $marker) })
Assert-That ($left.Count -eq 0) "the cleanup removes every entry the test added" "left: $($left -join ' ')"
Assert-That ($cleaned.Kind -eq $savedUserPath.Kind) "the cleanup restores the registry kind" "it is $($cleaned.Kind)"
Assert-That (($cleaned.Raw -split ";") -contains $concurrent) "the cleanup keeps an entry added during the run" "the User PATH is '$($cleaned.Raw)'"
if ($failures -gt 0) { throw "$failures install.ps1 check(s) failed" }
Write-Host "all install.ps1 checks passed"
