# Install lidc, and optionally lid-mcp and lid-lsp, from the latest GitHub release.
#
# Usage (from PowerShell):
#   irm https://raw.githubusercontent.com/EtaCassiopeia/lid-tooling/main/install.ps1 | iex
#   & ([scriptblock]::Create((irm https://raw.githubusercontent.com/EtaCassiopeia/lid-tooling/main/install.ps1))) -Mcp
#   & ([scriptblock]::Create((irm https://raw.githubusercontent.com/EtaCassiopeia/lid-tooling/main/install.ps1))) -Mcp -Lsp
#
# Parameters:
#   -Mcp        Also install lid-mcp
#   -Lsp        Also install lid-lsp (language server, used by the Orca plugin)
#   -Dir        Install directory (default: $env:LOCALAPPDATA\lid-tooling\bin)
#   -Version    Specific version tag (e.g. v0.2.3)
#
# Each binary is checked against the .sha256 file published next to it in the
# release. Every requested binary is downloaded and checked before any is
# installed: a missing or mismatched checksum for any of them stops the install
# before anything is copied into the install directory. If installing one of them
# then fails, the binaries that were there before are put back.
#
# A running lid-mcp.exe or lid-lsp.exe can be upgraded: it keeps running the old
# version, and the new one is used the next time it starts.

param(
    [switch]$Mcp,
    [switch]$Lsp,
    [string]$Dir = "$env:LOCALAPPDATA\lid-tooling\bin",
    [string]$Version = ""
)

Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"

$Target = "x86_64-pc-windows-msvc"

# ── Resolve version ──────────────────────────────────────────────────────────

if (-not $Version) {
    $latest = Invoke-RestMethod "https://api.github.com/repos/EtaCassiopeia/lid-tooling/releases/latest"
    $Version = $latest.tag_name
}

Write-Host "Installing lid-tooling $Version for Windows x64"

$BaseUrl = "https://github.com/EtaCassiopeia/lid-tooling/releases/download/$Version"

# ── Install directory ────────────────────────────────────────────────────────

if (-not (Test-Path $Dir)) {
    New-Item -ItemType Directory -Path $Dir | Out-Null
}

# Tells running programs such as Explorer to reload the environment, which a
# registry write does not do. Best effort: a program that does not answer in
# time sees the new PATH after the next sign-in.
function Send-EnvironmentChange {
    if (-not ("LidTooling.User32" -as [type])) {
        Add-Type -Namespace LidTooling -Name User32 -MemberDefinition @'
[DllImport("user32.dll", SetLastError = true, CharSet = CharSet.Auto)]
public static extern IntPtr SendMessageTimeout(
    IntPtr hWnd, uint msg, UIntPtr wParam, string lParam, uint flags, uint timeout, out UIntPtr result);
'@
    }
    $HWND_BROADCAST = [IntPtr]0xffff
    $WM_SETTINGCHANGE = 0x1A
    $SMTO_ABORTIFHUNG = 2
    $result = [UIntPtr]::Zero
    [LidTooling.User32]::SendMessageTimeout(
        $HWND_BROADCAST, $WM_SETTINGCHANGE, [UIntPtr]::Zero, "Environment", $SMTO_ABORTIFHUNG, 5000, [ref]$result) | Out-Null
}

# Add to PATH for the current session and persistently for the user, the latter
# through the registry: [Environment]'s PATH calls expand %VAR% references and
# store the result as a plain string.
$envKey = [Microsoft.Win32.Registry]::CurrentUser.CreateSubKey("Environment")
try {
    $rawPath = $envKey.GetValue("Path", "", "DoNotExpandEnvironmentNames")
    if ([Environment]::ExpandEnvironmentVariables($rawPath) -notlike "*$Dir*") {
        $kind = [Microsoft.Win32.RegistryValueKind]::ExpandString
        if ($envKey.GetValueNames() -contains "Path") { $kind = $envKey.GetValueKind("Path") }
        $newPath = if ($rawPath) { "$rawPath;$Dir" } else { $Dir }
        $envKey.SetValue("Path", $newPath, $kind)
        Send-EnvironmentChange
        $env:PATH = "$env:PATH;$Dir"
        Write-Host "  Added $Dir to PATH"
    }
} finally {
    $envKey.Close()
}

# ── Download helper ──────────────────────────────────────────────────────────

$Tmp = Join-Path ([IO.Path]::GetTempPath()) ([guid]::NewGuid())
New-Item -ItemType Directory -Path $Tmp | Out-Null

# Downloads $Name into $Tmp and checks it; nothing is installed yet.
function Get-Bin {
    param([string]$Name)
    Write-Host "  -> $Name"
    $asset   = "$Name-$Target.exe"
    $exe     = Join-Path $Tmp $asset
    $sumFile = "$exe.sha256"
    Invoke-WebRequest -Uri "$BaseUrl/$asset" -OutFile $exe -UseBasicParsing
    # Read from a file: Windows PowerShell 5.1 returns an octet-stream body as bytes.
    Invoke-WebRequest -Uri "$BaseUrl/$asset.sha256" -OutFile $sumFile -UseBasicParsing

    # sha256sum format: "<hex>  <name>", or "<hex> *<name>" in binary mode.
    $expected = ((Get-Content -Raw $sumFile).Trim() -split '\s+')[0]
    if ($expected -notmatch '^[0-9a-fA-F]{64}$') {
        throw "Malformed checksum file for $asset"
    }
    $actual = (Get-FileHash -Algorithm SHA256 $exe).Hash
    if ($actual -ne $expected) {
        throw "Checksum mismatch for ${asset}: expected $expected, got $actual"
    }
}

$Bins = @("lidc")
if ($Mcp) { $Bins += "lid-mcp" }
if ($Lsp) { $Bins += "lid-lsp" }

# Moves every verified binary into the install directory, or none of them.
function Install-Bins {
    # Previous versions that were still running when an earlier upgrade replaced them.
    foreach ($name in $Bins) {
        Remove-Item -Force (Join-Path $Dir "$name.exe.*.old") -ErrorAction SilentlyContinue
    }
    $placed = @()
    $backups = @{}
    try {
        foreach ($name in $Bins) {
            $exe = Join-Path $Dir "$name.exe"
            if (Test-Path $exe) {
                # Windows does not overwrite a running .exe but lets it be renamed. The
                # name is unique because a backup that is still running cannot be deleted.
                $old = "$exe.$([guid]::NewGuid()).old"
                Move-Item $exe $old
                $backups[$exe] = $old
            }
            $placed += $exe
            Move-Item (Join-Path $Tmp "$name-$Target.exe") $exe
        }
    } catch {
        $failure = $_
        Write-Host "Could not install $name; putting the previous binaries back"
        foreach ($exe in $placed) { Remove-Item -Force $exe -ErrorAction SilentlyContinue }
        foreach ($exe in $backups.Keys) {
            try {
                Move-Item -Force $backups[$exe] $exe
            } catch {
                Write-Host "Could not restore ${exe}: the previous version is still at $($backups[$exe])"
            }
        }
        throw $failure
    }
    foreach ($old in $backups.Values) { Remove-Item -Force $old -ErrorAction SilentlyContinue }
}

# All or nothing: every binary is downloaded and verified before any is
# installed, and a failed install puts the previous ones back, so neither
# leaves a new lidc beside an old lid-mcp.
try {
    foreach ($name in $Bins) { Get-Bin $name }
    Install-Bins
} finally {
    Remove-Item -Recurse -Force $Tmp -ErrorAction SilentlyContinue
}

Write-Host ""
Write-Host "Done!  Try:  lidc --version"
if ($Mcp) { Write-Host "       and:  lid-mcp --help" }
Write-Host ""
Write-Host "Note: open a new terminal for the PATH change to take effect."
