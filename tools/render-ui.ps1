# Renders the UI snapshots (PNG) so the layout can be inspected visually.
# Output: app/tests/snapshots/*.png
#
# Usage:
#   ./tools/render-ui.ps1            # main window at 1000x625 and 1462x916
#   ./tools/render-ui.ps1 -All       # also the settings dialog
[CmdletBinding()]
param([switch]$All)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$filter = if ($All) { 'snapshot' } else { 'snapshot_main_window' }
Push-Location $root
try {
    $env:UPDATE_SNAPSHOTS = '1'
    $ErrorActionPreference = 'Continue'
    cargo test -p cfb-app $filter -- --ignored 2>&1 |
        Where-Object { $_ -match 'Updated snapshot|test result' }
    $code = $LASTEXITCODE
    $ErrorActionPreference = 'Stop'
} finally {
    Remove-Item Env:UPDATE_SNAPSHOTS -ErrorAction SilentlyContinue
    Pop-Location
}
if ($code -ne 0) {
    throw "Snapshot rendering failed (exit $code)."
}
Get-ChildItem (Join-Path $root 'app/tests/snapshots') -Filter *.png |
    ForEach-Object { $_.FullName }
