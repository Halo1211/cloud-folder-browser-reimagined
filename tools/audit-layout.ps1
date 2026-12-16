# Runs the egui layout audit: every dialog is opened at the default window
# size and checked for widgets outside the window or their parent, clipped
# text, clipped height and misaligned rows.
#
# Usage:
#   ./tools/audit-layout.ps1                 # all cases
#   ./tools/audit-layout.ps1 -Case settings  # one case
[CmdletBinding()]
param([string]$Case)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$code = 0
Push-Location $root
try {
    if ($Case) {
        $env:CFB_AUDIT_CASE = $Case
    } else {
        Remove-Item Env:CFB_AUDIT_CASE -ErrorAction SilentlyContinue
    }
    # Cargo writes progress to stderr; keep the run going and check the code.
    $ErrorActionPreference = 'Continue'
    cargo test -p cfb-app dialogs_fit_the_window -- --nocapture 2>&1 |
        Where-Object { $_ -match 'audit |layout problems|outside |clipped |misaligned|test result' }
    $code = $LASTEXITCODE
    $ErrorActionPreference = 'Stop'
} finally {
    Remove-Item Env:CFB_AUDIT_CASE -ErrorAction SilentlyContinue
    Pop-Location
}
if ($code -ne 0) {
    throw "Layout audit failed (exit $code)."
}
