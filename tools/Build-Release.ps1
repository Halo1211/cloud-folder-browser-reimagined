[CmdletBinding()]
param([string]$ExpectedVersion = '')

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
# The native app lives in app/.
$app = Join-Path $root 'app'
$manifest = Join-Path $app 'Cargo.toml'
$versionMatch = Select-String -LiteralPath $manifest -Pattern '^version\s*=\s*"([^"]+)"' | Select-Object -First 1
if (-not $versionMatch) {
    throw 'Cargo.toml does not declare a version.'
}
$version = $versionMatch.Matches[0].Groups[1].Value
if ($ExpectedVersion -and $ExpectedVersion -cne $version) {
    throw "Release tag version '$ExpectedVersion' does not match Cargo version '$version'."
}

$product = 'Cloud.Folder.Browser.Reimagined'
$output = Join-Path $root 'release'
New-Item -ItemType Directory -Path $output -Force | Out-Null

# Native tools write progress to stderr. With ErrorActionPreference=Stop
# PowerShell would treat that as a terminating error, so run them with
# Continue and check the exit code explicitly.
function Invoke-External {
    param([string]$What, [scriptblock]$Command)
    $previous = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    try {
        & $Command
    } finally {
        $ErrorActionPreference = $previous
    }
    if ($LASTEXITCODE -ne 0) {
        throw "$What failed (exit $LASTEXITCODE)."
    }
}

Push-Location $root
try {
    Invoke-External 'cargo build' { cargo build --release --locked -p cfb-app }
} finally {
    Pop-Location
}

$exe = Join-Path $root 'target/release/cloud-folder-browser.exe'
if (-not (Test-Path -LiteralPath $exe)) {
    throw "Missing release executable: $exe"
}
if ((Get-Item -LiteralPath $exe).VersionInfo.ProductVersion -cne $version) {
    throw "The executable's ProductVersion does not match Cargo version $version."
}

$wix = if ($env:CFB_WIX_DIR) { $env:CFB_WIX_DIR } else { Join-Path $env:LOCALAPPDATA 'tauri/WixTools-3.14.1' }
$makensis = if ($env:CFB_MAKENSIS) { $env:CFB_MAKENSIS } else { Join-Path $env:LOCALAPPDATA 'tauri/NSIS-3.13/makensis.exe' }
$icon = Join-Path $PSScriptRoot 'installer/app.ico'
foreach ($tool in @((Join-Path $wix 'candle.exe'), (Join-Path $wix 'light.exe'), $makensis, $icon)) {
    if (-not (Test-Path -LiteralPath $tool)) { throw "Missing build tool or asset: $tool" }
}

$work = Join-Path $root 'target/release/bundle-native'
New-Item -ItemType Directory -Path $work -Force | Out-Null

$msi = Join-Path $output "${product}_${version}_x64_en-US.msi"
$setup = Join-Path $output "${product}_${version}_x64-setup.exe"
$zip = Join-Path $output "CloudFolderBrowser-Reimagined-${version}-portable-x64.zip"
$standalone = Join-Path $output "CloudFolderBrowser-Reimagined-${version}-x64.exe"

Invoke-External 'candle' {
    & (Join-Path $wix 'candle.exe') -nologo -arch x64 `
        "-dVersion=$version" "-dExePath=$exe" "-dIconPath=$icon" `
        -out (Join-Path $work 'app.wixobj') (Join-Path $PSScriptRoot 'installer/app.wxs')
}
Invoke-External 'light' {
    & (Join-Path $wix 'light.exe') -nologo -out $msi -pdbout (Join-Path $work 'app.wixpdb') (Join-Path $work 'app.wixobj')
}

Invoke-External 'makensis' {
    & $makensis /V2 "/DVERSION=$version" "/DOUTFILE=$setup" "/DEXE=$exe" "/DICON=$icon" (Join-Path $PSScriptRoot 'installer/installer.nsi')
}
if ((Get-Item -LiteralPath $setup).VersionInfo.ProductVersion -cne $version) {
    throw "The installer's ProductVersion does not match Cargo version $version."
}

& (Join-Path $PSScriptRoot 'make-portable.ps1') -Version $version -Exe $exe -Output $zip
Copy-Item -LiteralPath $exe -Destination $standalone -Force

$packages = @($msi, $setup, $zip, $standalone)
$checksums = foreach ($package in $packages) {
    $name = Split-Path -Leaf $package
    $hash = (Get-FileHash -LiteralPath $package -Algorithm SHA256).Hash.ToLowerInvariant()
    "$hash *$name"
}
$checksums | Set-Content -LiteralPath (Join-Path $output 'SHA256SUMS.txt') -Encoding ascii

if ($env:GITHUB_OUTPUT) {
    @('files<<CFB_ASSETS') +
        @($packages | ForEach-Object { 'release/' + (Split-Path -Leaf $_) }) +
        @('release/SHA256SUMS.txt', 'CFB_ASSETS') |
        Add-Content -LiteralPath $env:GITHUB_OUTPUT -Encoding utf8
}
