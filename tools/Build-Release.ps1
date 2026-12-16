[CmdletBinding()]
param([string]$ExpectedVersion = '')

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
# During the egui migration the native app lives in app-native/; after the
# Tauri app is removed it is app/. Pick whichever has a Cargo manifest.
$app = if (Test-Path -LiteralPath (Join-Path $root 'app/Cargo.toml')) {
    Join-Path $root 'app'
} else {
    Join-Path $root 'app-native'
}
$manifest = Join-Path $app 'Cargo.toml'
$versionMatch = Select-String -LiteralPath $manifest -Pattern '^version\s*=\s*"([^"]+)"' | Select-Object -First 1
if (-not $versionMatch) {
    throw 'Cargo.toml does not declare a version.'
}
$version = $versionMatch.Matches[0].Groups[1].Value
if ($ExpectedVersion -and $ExpectedVersion -cne $version) {
    throw "Release tag version '$ExpectedVersion' does not match Cargo version '$version'."
}

$product = 'Cloud Folder Browser Reimagined'
$output = Join-Path $root 'release'
New-Item -ItemType Directory -Path $output -Force | Out-Null

Push-Location $root
try {
    cargo build --release --locked -p cfb-app
    if ($LASTEXITCODE -ne 0) { throw 'cargo build failed.' }
} finally {
    Pop-Location
}

$exe = Join-Path $root 'target/release/cloud-folder-browser.exe'
if (-not (Test-Path -LiteralPath $exe)) {
    throw "Missing release executable: $exe"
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

& (Join-Path $wix 'candle.exe') -nologo -arch x64 `
    "-dVersion=$version" "-dExePath=$exe" "-dIconPath=$icon" `
    -out (Join-Path $work 'app.wixobj') (Join-Path $PSScriptRoot 'installer/app.wxs')
if ($LASTEXITCODE -ne 0) { throw 'candle failed.' }
& (Join-Path $wix 'light.exe') -nologo -out $msi (Join-Path $work 'app.wixobj')
if ($LASTEXITCODE -ne 0) { throw 'light failed.' }

& $makensis /V2 "/DVERSION=$version" "/DOUTFILE=$setup" "/DEXE=$exe" (Join-Path $PSScriptRoot 'installer/installer.nsi')
if ($LASTEXITCODE -ne 0) { throw 'makensis failed.' }

& (Join-Path $PSScriptRoot 'make-portable.ps1') -Version $version -Exe $exe -Output $zip

$packages = @($msi, $setup, $zip)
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
