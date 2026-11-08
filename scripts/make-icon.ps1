<#
.SYNOPSIS
  Draws Drift's app icon (the D-Wake monogram, docs/design/tokens.md §1) and writes assets/icons/drift.ico.
.DESCRIPTION
  The logo is authored on a 32 x 32 grid; each size is drawn at 4x and scaled down, so edges are
  anti-aliased by coverage. Sizes 16, 20, 24, 32, 40, 48, 64 and 256, all 32-bit PNG entries
  (Windows 10/11 read PNG icon entries at every size). The 16 px variant uses a thicker "D" and a
  single wake line, as the spec asks. build.rs embeds the .ico in drift.exe.

  Rerun after changing the logo; the drawing must stay in step with draw_logo in src/ui/renderer.rs.
.EXAMPLE
  pwsh scripts/make-icon.ps1
  pwsh scripts/make-icon.ps1 -PreviewDir $env:TEMP\drift-icon   # also saves each size as PNG
#>
param(
    [string]$Out = "$PSScriptRoot\..\assets\icons\drift.ico",
    [string]$PreviewDir
)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing

$accent = [System.Drawing.Color]::FromArgb(255, 0x5B, 0x5B, 0xF0)   # brand.accent
$sizes = 16, 20, 24, 32, 40, 48, 64, 256
$supersample = 4

function New-RoundedRect([float]$x, [float]$y, [float]$w, [float]$h, [float]$r) {
    $p = [System.Drawing.Drawing2D.GraphicsPath]::new()
    $d = 2 * $r
    $p.AddArc($x, $y, $d, $d, 180, 90)
    $p.AddArc($x + $w - $d, $y, $d, $d, 270, 90)
    $p.AddArc($x + $w - $d, $y + $h - $d, $d, $d, 0, 90)
    $p.AddArc($x, $y + $h - $d, $d, $d, 90, 90)
    $p.CloseFigure()
    $p
}

# One size, drawn on the 32-unit grid scaled to $px * $supersample, then scaled down to $px.
function Draw-Logo([int]$px) {
    $big = $px * $supersample
    $s = $big / 32.0
    $bmp = [System.Drawing.Bitmap]::new($big, $big, [System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $g.SmoothingMode = 'AntiAlias'
    $g.PixelOffsetMode = 'HighQuality'
    $g.Clear([System.Drawing.Color]::Transparent)

    # Tile: rounded square, radius 9.
    $tile = New-RoundedRect 0 0 $big $big (9 * $s)
    $g.FillPath([System.Drawing.SolidBrush]::new($accent), $tile)

    $small = $px -le 16
    $dStroke = if ($small) { 3.6 } elseif ($px -le 32) { 2.8 } else { 2.6 }

    # "D": M13 8.5 H16.5 A7.5 7.5 0 0 1 16.5 23.5 H13 Z, white, round joins.
    $d = [System.Drawing.Drawing2D.GraphicsPath]::new()
    $d.AddLine(13 * $s, 8.5 * $s, 16.5 * $s, 8.5 * $s)
    $d.AddArc(9 * $s, 8.5 * $s, 15 * $s, 15 * $s, -90, 180)
    $d.AddLine(16.5 * $s, 23.5 * $s, 13 * $s, 23.5 * $s)
    $d.CloseFigure()
    $pen = [System.Drawing.Pen]::new([System.Drawing.Color]::White, $dStroke * $s)
    $pen.LineJoin = 'Round'
    $g.DrawPath($pen, $d)

    # Wake: white at 60 %, stroke 2, round caps; one line at 16 px.
    $wake = [System.Drawing.Pen]::new([System.Drawing.Color]::FromArgb(153, 255, 255, 255), 2 * $s)
    $wake.StartCap = 'Round'; $wake.EndCap = 'Round'
    $lines = if ($small) { , @(4.5, 16) } else { @(6, 12.5), @(4.5, 16), @(6, 19.5) }
    foreach ($l in $lines) { $g.DrawLine($wake, $l[0] * $s, $l[1] * $s, 9.5 * $s, $l[1] * $s) }
    $g.Dispose()

    $out = [System.Drawing.Bitmap]::new($px, $px, [System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
    $g = [System.Drawing.Graphics]::FromImage($out)
    $g.InterpolationMode = 'HighQualityBicubic'
    $g.PixelOffsetMode = 'HighQuality'
    $g.CompositingQuality = 'HighQuality'
    $g.Clear([System.Drawing.Color]::Transparent)
    $g.DrawImage($bmp, 0, 0, $px, $px)
    $g.Dispose(); $bmp.Dispose()

    $ms = [System.IO.MemoryStream]::new()
    $out.Save($ms, [System.Drawing.Imaging.ImageFormat]::Png)
    $out.Dispose()
    , $ms.ToArray()
}

$images = foreach ($px in $sizes) { , @{ Size = $px; Png = (Draw-Logo $px) } }

# ICO: ICONDIR, one ICONDIRENTRY per image, then the PNG data.
$ms = [System.IO.MemoryStream]::new()
$w = [System.IO.BinaryWriter]::new($ms)
$w.Write([uint16]0); $w.Write([uint16]1); $w.Write([uint16]$images.Count)
$offset = 6 + 16 * $images.Count
foreach ($img in $images) {
    $dim = if ($img.Size -ge 256) { 0 } else { $img.Size }   # 0 means 256
    $w.Write([byte]$dim); $w.Write([byte]$dim); $w.Write([byte]0); $w.Write([byte]0)
    $w.Write([uint16]1); $w.Write([uint16]32)
    $w.Write([uint32]$img.Png.Length); $w.Write([uint32]$offset)
    $offset += $img.Png.Length
}
foreach ($img in $images) { $w.Write($img.Png) }
$w.Flush()

$Out = [System.IO.Path]::GetFullPath($Out)
New-Item -ItemType Directory -Force (Split-Path $Out) | Out-Null
[System.IO.File]::WriteAllBytes($Out, $ms.ToArray())
if ($PreviewDir) {
    New-Item -ItemType Directory -Force $PreviewDir | Out-Null
    foreach ($img in $images) { [System.IO.File]::WriteAllBytes((Join-Path $PreviewDir "drift-$($img.Size).png"), $img.Png) }
}
"wrote $Out ($($images.Count) sizes, $([math]::Round($ms.Length / 1KB, 1)) KB)"
