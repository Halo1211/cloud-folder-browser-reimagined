[CmdletBinding()]
param([string]$ExpectedVersion = '')

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$app = Join-Path $root 'app'
$config = Get-Content -LiteralPath (Join-Path $app 'src-tauri/tauri.conf.json') -Raw | ConvertFrom-Json
if (-not $config.version) {
    throw 'tauri.conf.json does not declare a version.'
}
if ($ExpectedVersion -and $ExpectedVersion -cne $config.version) {
    throw "Release tag version '$ExpectedVersion' does not match Tauri version '$($config.version)'."
}

# The installer and ZIP names come from tauri.conf.json, but the packaged
# executable reports its Cargo package version and npm tooling uses the
# package.json version. Refuse to publish when those disagree instead of
# shipping artifacts whose internal version contradicts their file names.
$packageJson = Get-Content -LiteralPath (Join-Path $app 'package.json') -Raw | ConvertFrom-Json
if ($packageJson.version -cne $config.version) {
    throw "package.json version '$($packageJson.version)' does not match Tauri version '$($config.version)'."
}
$manifest = Join-Path $app 'src-tauri/Cargo.toml'
$metadata = cargo metadata --manifest-path $manifest --no-deps --locked --format-version 1
if ($LASTEXITCODE -ne 0) { throw 'Cargo metadata failed.' }
$cargoVersion = ($metadata | ConvertFrom-Json).packages[0].version
if ($cargoVersion -cne $config.version) {
    throw "Cargo.toml version '$cargoVersion' does not match Tauri version '$($config.version)'."
}

$previousTargetDir = $env:CARGO_TARGET_DIR
Push-Location $app
try {
    # Portable packaging and artifact collection both read this directory.
    $env:CARGO_TARGET_DIR = Join-Path $app 'src-tauri/target'
    npm.cmd ci
    if ($LASTEXITCODE -ne 0) { throw 'npm ci failed.' }
    npm.cmd run tauri -- build -- --locked
    if ($LASTEXITCODE -ne 0) { throw 'Tauri build failed.' }
    node scripts/make-portable.mjs
    if ($LASTEXITCODE -ne 0) { throw 'Portable packaging failed.' }
} finally {
    $env:CARGO_TARGET_DIR = $previousTargetDir
    Pop-Location
}

$target = Join-Path $app 'src-tauri/target/release'
$version = $config.version
$product = $config.productName
$packages = @(
    "bundle/msi/${product}_${version}_x64_en-US.msi",
    "bundle/nsis/${product}_${version}_x64-setup.exe",
    "portable/CloudFolderBrowser-Reimagined-${version}-portable-x64.zip"
)
$output = Join-Path $root 'release'
New-Item -ItemType Directory -Path $output -Force | Out-Null
$checksums = foreach ($package in $packages) {
    $source = Join-Path $target $package
    $name = Split-Path -Leaf $package
    Copy-Item -LiteralPath $source -Destination (Join-Path $output $name) -Force
    $hash = (Get-FileHash -LiteralPath (Join-Path $output $name) -Algorithm SHA256).Hash.ToLowerInvariant()
    "$hash *$name"
}
$checksums | Set-Content -LiteralPath (Join-Path $output 'SHA256SUMS.txt') -Encoding ascii

if ($env:GITHUB_OUTPUT) {
    @('files<<CFB_ASSETS') +
        @($packages | ForEach-Object { 'release/' + (Split-Path -Leaf $_) }) +
        @('release/SHA256SUMS.txt', 'CFB_ASSETS') |
        Add-Content -LiteralPath $env:GITHUB_OUTPUT -Encoding utf8
}
