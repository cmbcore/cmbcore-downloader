# Generates the CMBCore app icons (PNG + multi-size ICO) into crates/cmb-app/icons and browser-ext/icons.
Add-Type -AssemblyName System.Drawing
$root = Split-Path -Parent $PSScriptRoot
function New-IconPng([int]$size, [string]$path) {
    $bmp = New-Object System.Drawing.Bitmap $size, $size
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $g.SmoothingMode = 'AntiAlias'
    $g.Clear([System.Drawing.Color]::Transparent)
    $r = [single]($size * 0.22); $s = [single]($size - 1)
    $p = New-Object System.Drawing.Drawing2D.GraphicsPath
    $p.AddArc(0, 0, $r, $r, 180, 90); $p.AddArc($s - $r, 0, $r, $r, 270, 90)
    $p.AddArc($s - $r, $s - $r, $r, $r, 0, 90); $p.AddArc(0, $s - $r, $r, $r, 90, 90); $p.CloseFigure()
    $rect = New-Object System.Drawing.RectangleF 0, 0, $size, $size
    $br = New-Object System.Drawing.Drawing2D.LinearGradientBrush $rect, ([System.Drawing.Color]::FromArgb(255, 38, 140, 230)), ([System.Drawing.Color]::FromArgb(255, 10, 70, 160)), 90
    $g.FillPath($br, $p)
    $w = [single]$size
    $arrow = [System.Drawing.PointF[]]@(
        (New-Object System.Drawing.PointF ($w*0.40), ($w*0.16)), (New-Object System.Drawing.PointF ($w*0.60), ($w*0.16)),
        (New-Object System.Drawing.PointF ($w*0.60), ($w*0.46)), (New-Object System.Drawing.PointF ($w*0.76), ($w*0.46)),
        (New-Object System.Drawing.PointF ($w*0.50), ($w*0.72)), (New-Object System.Drawing.PointF ($w*0.24), ($w*0.46)),
        (New-Object System.Drawing.PointF ($w*0.40), ($w*0.46)))
    $g.FillPolygon([System.Drawing.Brushes]::White, $arrow)
    $bar = New-Object System.Drawing.SolidBrush ([System.Drawing.Color]::FromArgb(255, 120, 230, 120))
    $g.FillRectangle($bar, [single]($w*0.22), [single]($w*0.78), [single]($w*0.56), [single][Math]::Max(1, $w*0.08))
    $g.Dispose(); $bmp.Save($path, [System.Drawing.Imaging.ImageFormat]::Png); $bmp.Dispose()
}
$appIcons = Join-Path $root 'crates\cmb-app\icons'
$extIcons = Join-Path $root 'browser-ext\icons'
New-Item -ItemType Directory -Force $appIcons, $extIcons | Out-Null
New-IconPng 32 "$appIcons\32x32.png"; New-IconPng 128 "$appIcons\128x128.png"; New-IconPng 256 "$appIcons\icon.png"
foreach ($s in 16, 32, 48, 128) { New-IconPng $s "$extIcons\icon$s.png" }
# ICO with embedded PNG images
$sizes = 16, 24, 32, 48, 64, 256
$pngs = foreach ($s in $sizes) { $t = [IO.Path]::GetTempFileName(); New-IconPng $s $t; ,[IO.File]::ReadAllBytes($t); Remove-Item $t }
$ms = New-Object IO.MemoryStream; $bw = New-Object IO.BinaryWriter $ms
$bw.Write([UInt16]0); $bw.Write([UInt16]1); $bw.Write([UInt16]$sizes.Count)
$offset = 6 + 16 * $sizes.Count
for ($i = 0; $i -lt $sizes.Count; $i++) {
    $s = $sizes[$i]; $b = if ($s -ge 256) { 0 } else { $s }
    $bw.Write([byte]$b); $bw.Write([byte]$b); $bw.Write([byte]0); $bw.Write([byte]0)
    $bw.Write([UInt16]1); $bw.Write([UInt16]32); $bw.Write([UInt32]$pngs[$i].Length); $bw.Write([UInt32]$offset)
    $offset += $pngs[$i].Length
}
foreach ($p in $pngs) { $bw.Write($p) }
[IO.File]::WriteAllBytes("$appIcons\icon.ico", $ms.ToArray())
Write-Output "icons written"
