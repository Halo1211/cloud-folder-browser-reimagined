# Compares the rendered UI with the reference screenshot, band by band.
#
# Usage:
#   ./tools/compare-reference.ps1
#
# Renders app/tests/snapshots/main_window_reference.png (1440x914, the client
# area of docs/screenshots/main-window.png) and reports, per band, how many
# pixels differ and the mean absolute difference. Also writes side-by-side
# crops to target/parity/ for inspection.

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$reference = Join-Path $root 'docs/screenshots/main-window.png'
$rendered = Join-Path $root 'app/tests/snapshots/main_window_reference.png'
$out = Join-Path $root 'target/parity'

if (-not (Test-Path -LiteralPath $rendered)) {
    throw "Missing $rendered. Run: ./tools/render-ui.ps1 -All"
}

Add-Type -AssemblyName System.Drawing
New-Item -ItemType Directory -Path $out -Force | Out-Null

$ref = [System.Drawing.Bitmap]::FromFile((Resolve-Path $reference))
$mine = [System.Drawing.Bitmap]::FromFile((Resolve-Path $rendered))

# The reference window has an 11px border and a 25px titlebar.
$offsetX = 11
$offsetY = 45
$width = 1440
$height = 900

$bands = @(
    @{ name = 'header';  y = 0;   h = 68 },
    @{ name = 'source';  y = 68;  h = 154 },
    @{ name = 'filter';  y = 222; h = 52 },
    @{ name = 'tree';    y = 274; h = 548 },
    @{ name = 'compare'; y = 822; h = 78 }
)

$report = @()
foreach ($band in $bands) {
    $diffPixels = 0
    $total = 0
    $sum = 0
    $crop = New-Object System.Drawing.Bitmap $width, $band.h
    $g = [System.Drawing.Graphics]::FromImage($crop)
    $g.DrawImage(
        $mine,
        (New-Object System.Drawing.Rectangle 0, 0, $width, $band.h),
        (New-Object System.Drawing.Rectangle 0, $band.y, $width, $band.h),
        [System.Drawing.GraphicsUnit]::Pixel)
    $g.Dispose()
    for ($y = 0; $y -lt $band.h; $y += 2) {
        for ($x = 0; $x -lt $width; $x += 2) {
            $a = $ref.GetPixel($offsetX + $x, $offsetY + $band.y + $y)
            $b = $crop.GetPixel($x, $y)
            $delta = [math]::Abs($a.R - $b.R) + [math]::Abs($a.G - $b.G) + [math]::Abs($a.B - $b.B)
            if ($delta -gt 30) { $diffPixels++ }
            $sum += $delta
            $total++
        }
    }
    $side = New-Object System.Drawing.Bitmap $width, ($band.h * 2 + 4)
    $sg = [System.Drawing.Graphics]::FromImage($side)
    $sg.DrawImage(
        $ref,
        (New-Object System.Drawing.Rectangle 0, 0, $width, $band.h),
        (New-Object System.Drawing.Rectangle $offsetX, ($offsetY + $band.y), $width, $band.h),
        [System.Drawing.GraphicsUnit]::Pixel)
    $sg.DrawImage(
        $crop,
        (New-Object System.Drawing.Rectangle 0, ($band.h + 4), $width, $band.h),
        (New-Object System.Drawing.Rectangle 0, 0, $width, $band.h),
        [System.Drawing.GraphicsUnit]::Pixel)
    $sg.Dispose()
    $side.Save((Join-Path $out "band-$($band.name)-compare.png"), [System.Drawing.Imaging.ImageFormat]::Png)
    $side.Dispose()
    $crop.Save((Join-Path $out "band-$($band.name)-ours.png"), [System.Drawing.Imaging.ImageFormat]::Png)
    $crop.Dispose()
    $report += [pscustomobject]@{
        Band = $band.name
        Sampled = $total
        Different = $diffPixels
        Match = '{0:N1}%' -f (100 * (1 - $diffPixels / $total))
        MeanAbsDiff = '{0:N1}' -f ($sum / $total)
    }
}

$ref.Dispose()
$mine.Dispose()
$report | Format-Table -AutoSize
$report | ConvertTo-Json | Set-Content -LiteralPath (Join-Path $out 'band-scores.json')
