# Packs the release executable into a portable ZIP (no installer needed).
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Version,
    [Parameter(Mandatory)][string]$Exe,
    [Parameter(Mandatory)][string]$Output
)

$ErrorActionPreference = 'Stop'

$tempRoot = [System.IO.Path]::GetFullPath([System.IO.Path]::GetTempPath())
$stageRoot = Join-Path $tempRoot "cfb-portable-$([guid]::NewGuid().ToString('N'))"
$stage = Join-Path $stageRoot 'CloudFolderBrowser-Reimagined'
New-Item -ItemType Directory -Path $stage -Force | Out-Null

Copy-Item -LiteralPath $Exe -Destination (Join-Path $stage 'CloudFolderBrowser.exe')
Set-Content -LiteralPath (Join-Path $stage 'portable') -Value '' -NoNewline
$readme = @(
    "Cloud Folder Browser Reimagined $Version (portable)",
    "",
    "1. Extract this whole folder into a writable location (e.g. Documents or a USB drive),",
    "   not into Program Files and not run from inside the ZIP preview.",
    "2. Start CloudFolderBrowser.exe.",
    "",
    "All settings, accounts, download history and caches are kept in the ``data`` folder",
    "next to the exe. Delete the ``portable`` file to use %LOCALAPPDATA% instead.",
    "Saved account secrets are protected with the Windows Credential Manager of the",
    "current user; on another PC you must enter them again.",
    ""
) -join "`r`n"
Set-Content -LiteralPath (Join-Path $stage 'README-portable.txt') -Value $readme -Encoding utf8

Compress-Archive -LiteralPath $stage -DestinationPath $Output -Force
$resolvedStage = (Resolve-Path -LiteralPath $stageRoot).Path
if (-not $resolvedStage.StartsWith($tempRoot, [System.StringComparison]::OrdinalIgnoreCase)) {
    throw "Unexpected portable staging directory: $resolvedStage"
}
Remove-Item -LiteralPath $resolvedStage -Recurse -Force
