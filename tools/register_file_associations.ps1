# Register / unregister per-user "Open with" entries for the Rust native GUI.
#
# Node 33 preparation only: this script writes HKCU\Software\Classes entries
# so mrz-gui.exe appears in Explorer's "Open with" list for e-book formats and
# exposes a ProgID + Capabilities entry. It NEVER changes the default handler
# silently -- Windows 10 requires the user to confirm "Always use this app"
# (or Settings > Apps > Default apps), which is the manual acceptance step.
#
# Usage (PowerShell 5.1, ASCII-safe):
#   powershell -ExecutionPolicy Bypass -File tools\register_file_associations.ps1
#   powershell -ExecutionPolicy Bypass -File tools\register_file_associations.ps1 -ExePath "D:\path\to\mrz-gui.exe"
#   powershell -ExecutionPolicy Bypass -File tools\register_file_associations.ps1 -Unregister
#
# Manual check after registering:
#   1. Right-click an .epub -> Open with -> Choose another app -> select
#      "MangaResizeRust (native GUI)" -> check "Always use this app".
#   2. Double-click the file: the window opens with the book already loaded
#      (if the app is already running, the path is handed to that window).
#   3. Run -Unregister to remove the entries created by this script.

param(
    [string]$ExePath = "",
    [switch]$Unregister
)

$ErrorActionPreference = "Stop"

$formats = @(".epub", ".mobi", ".azw3", ".azw", ".prc", ".zip", ".cbz", ".pdf")
$appName = "mrz-gui.exe"
$appKey = "HKCU:\Software\Classes\Applications\$appName"
$progId = "MangaResizeRust.Book"
$progKey = "HKCU:\Software\Classes\$progId"
$capKey = "$appKey\Capabilities"
$registered = "HKCU:\Software\RegisteredApplications"
$regValueName = "MangaResizeRust"

function Ensure-Key([string]$Path) {
    if (-not (Test-Path -LiteralPath $Path)) {
        New-Item -Path $Path -Force | Out-Null
    }
}

function Set-Default([string]$Path, [string]$Value) {
    Ensure-Key $Path
    $key = Get-Item -LiteralPath $Path
    $key.SetValue("", $Value, [Microsoft.Win32.RegistryValueKind]::String)
}

function Set-String([string]$Path, [string]$Name, [string]$Value) {
    Ensure-Key $Path
    $key = Get-Item -LiteralPath $Path
    $key.SetValue($Name, $Value, [Microsoft.Win32.RegistryValueKind]::String)
}

if ($Unregister) {
    # Remove only the values / keys this script creates.
    if (Test-Path -LiteralPath $registered) {
        $rk = Get-Item -LiteralPath $registered
        if ($rk.GetValueNames() -contains $regValueName) {
            $rk.DeleteValue($regValueName, $false)
        }
    }
    foreach ($ext in $formats) {
        $owp = "HKCU:\Software\Classes\$ext\OpenWithProgids"
        if (Test-Path -LiteralPath $owp) {
            $k = Get-Item -LiteralPath $owp
            if ($k.GetValueNames() -contains $progId) {
                $k.DeleteValue($progId, $false)
            }
        }
    }
    foreach ($path in @($capKey, $appKey, $progKey)) {
        if (Test-Path -LiteralPath $path) {
            Remove-Item -LiteralPath $path -Recurse -Force
        }
    }
    Write-Host "Unregistered $regValueName entries (HKCU only)."
    exit 0
}

if (-not $ExePath) {
    $repoRoot = Split-Path -Parent $PSScriptRoot
    $candidates = @(
        (Join-Path $repoRoot "target\release\mrz-gui.exe"),
        (Join-Path $repoRoot "target\debug\mrz-gui.exe")
    )
    foreach ($c in $candidates) {
        if (Test-Path -LiteralPath $c) { $ExePath = $c; break }
    }
}
if (-not $ExePath -or -not (Test-Path -LiteralPath $ExePath)) {
    Write-Error "mrz-gui.exe not found. Build it first or pass -ExePath <full path>."
    exit 1
}
$ExePath = (Resolve-Path -LiteralPath $ExePath).Path
$openCmd = "`"$ExePath`" `"%1`""

# Application entry (shows up in "Open with" and Default apps).
Set-Default $appKey ""
Set-String $appKey "FriendlyAppName" "MangaResizeRust (native GUI)"
Set-Default "$appKey\DefaultIcon" "`"$ExePath`",0"
Set-Default "$appKey\shell\open\command" $openCmd
Ensure-Key "$appKey\SupportedTypes"
foreach ($ext in $formats) {
    Set-String "$appKey\SupportedTypes" $ext ""
}

# Capabilities (per-user registered application entry).
Set-String $capKey "ApplicationName" "MangaResizeRust (native GUI)"
Set-String $capKey "ApplicationDescription" "E-ink point-perfect resize & novel typesetting (native GUI)"
Set-String "$capKey\FileAssociations" ".epub" $progId
foreach ($ext in $formats) {
    Set-String "$capKey\FileAssociations" $ext $progId
}
Set-String $registered $regValueName "Software\Classes\Applications\$appName\Capabilities"

# ProgID + per-extension OpenWithProgids (does NOT override the user's default).
Set-Default $progKey "E-book (MangaResizeRust)"
Set-Default "$progKey\DefaultIcon" "`"$ExePath`",0"
Set-Default "$progKey\shell\open\command" $openCmd
foreach ($ext in $formats) {
    $owp = "HKCU:\Software\Classes\$ext\OpenWithProgids"
    Set-String $owp $progId ""
}

Write-Host "Registered: $ExePath"
Write-Host "Formats: $($formats -join ', ')"
Write-Host ""
Write-Host "Windows 10 will not let a script set the default handler silently."
Write-Host "To finish, right-click any supported file -> Open with -> Choose another app ->"
Write-Host "select 'MangaResizeRust (native GUI)' and tick 'Always use this app'."
Write-Host "Undo with: powershell -ExecutionPolicy Bypass -File tools\register_file_associations.ps1 -Unregister"
