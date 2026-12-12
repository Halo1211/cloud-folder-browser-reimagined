[CmdletBinding()]
param([string]$ExpectedVersion = '')

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$app = Join-Path $root 'app'
$config = Get-Content -LiteralPath (Join-Path $app 'src-tauri/tauri.conf.json') -Raw | ConvertFrom-Json
if ($ExpectedVersion -and $ExpectedVersion -cne $config.version) {
    throw "Release tag version '$ExpectedVersion' does not match Tauri version '$($config.version)'."
}

Push-Location $app
try {
    npm.cmd ci
    if ($LASTEXITCODE -ne 0) { throw 'npm ci failed.' }
    npm.cmd run tauri -- build -- --locked
    if ($LASTEXITCODE -ne 0) { throw 'Tauri build failed.' }
    node scripts/make-portable.mjs
    if ($LASTEXITCODE -ne 0) { throw 'Portable packaging failed.' }
} finally {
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
    Copy-Item -LiteralPath $source -Destination (Join-Path $output $name)
    $hash = (Get-FileHash -LiteralPath (Join-Path $output $name) -Algorithm SHA256).Hash.ToLowerInvariant()
    "$hash *$name"
}
$checksums | Set-Content -LiteralPath (Join-Path $output 'SHA256SUMS.txt') -Encoding ascii
