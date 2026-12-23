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
    $output = cargo test -p cfb-app $filter -- --ignored 2>&1
    $code = $LASTEXITCODE
    $output | Where-Object { $_ -match 'Updated snapshot|test result' }
    $passed = ($output |
        Select-String -Pattern 'test result: ok\. (\d+) passed' |
        ForEach-Object { [int]$_.Matches[0].Groups[1].Value } |
        Measure-Object -Sum).Sum
    $ErrorActionPreference = 'Stop'
} finally {
    Remove-Item Env:UPDATE_SNAPSHOTS -ErrorAction SilentlyContinue
    Pop-Location
}
if ($code -ne 0) {
    throw "Snapshot rendering failed (exit $code)."
}
if (-not $passed) {
    throw "No snapshot tests matched '$filter'."
}
Get-ChildItem (Join-Path $root 'app/tests/snapshots') -Filter *.png |
    ForEach-Object { $_.FullName }
