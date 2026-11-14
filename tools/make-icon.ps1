# Draws assets/app.ico (16-256 px PNG frames). Run once; the .ico is committed.
#   powershell -ExecutionPolicy Bypass -File tools/make-icon.ps1
Add-Type -AssemblyName System.Drawing
$out = Join-Path $PSScriptRoot '..\assets\app.ico'
New-Item -ItemType Directory -Force (Split-Path $out) | Out-Null

function Draw([int]$size) {
    $bmp = New-Object System.Drawing.Bitmap $size, $size
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $g.SmoothingMode = 'AntiAlias'
    $g.Clear([System.Drawing.Color]::Transparent)
    $s = $size / 64.0

    # Rounded blue tile
    $tile = New-Object System.Drawing.Drawing2D.GraphicsPath
    $r = 14 * $s; $x = 2 * $s; $y = 2 * $s; $w = 60 * $s
    $tile.AddArc($x, $y, $r, $r, 180, 90); $tile.AddArc($x + $w - $r, $y, $r, $r, 270, 90)
    $tile.AddArc($x + $w - $r, $y + $w - $r, $r, $r, 0, 90); $tile.AddArc($x, $y + $w - $r, $r, $r, 90, 90)
    $tile.CloseFigure()
    $g.FillPath((New-Object System.Drawing.SolidBrush ([System.Drawing.Color]::FromArgb(37, 99, 235))), $tile)

    # White battery outline + green fill + check-ish level
    $pen = New-Object System.Drawing.Pen ([System.Drawing.Color]::White), (4 * $s)
    $g.DrawRectangle($pen, [single](12 * $s), [single](21 * $s), [single](36 * $s), [single](22 * $s))
    $g.FillRectangle([System.Drawing.Brushes]::White, [single](49 * $s), [single](27 * $s), [single](4 * $s), [single](10 * $s))
    $g.FillRectangle((New-Object System.Drawing.SolidBrush ([System.Drawing.Color]::FromArgb(74, 222, 128))), [single](17 * $s), [single](26 * $s), [single](20 * $s), [single](12 * $s))
    $g.Dispose()
    $ms = New-Object System.IO.MemoryStream
    $bmp.Save($ms, [System.Drawing.Imaging.ImageFormat]::Png)
    $bmp.Dispose()
    return ,$ms.ToArray()
}

$sizes = 16, 24, 32, 48, 64, 128, 256
$frames = $sizes | ForEach-Object { ,(Draw $_) }
$fs = [System.IO.File]::Create($out)
$bw = New-Object System.IO.BinaryWriter $fs
$bw.Write([uint16]0); $bw.Write([uint16]1); $bw.Write([uint16]$sizes.Count)
$offset = 6 + 16 * $sizes.Count
for ($i = 0; $i -lt $sizes.Count; $i++) {
    $sz = $sizes[$i]; $len = $frames[$i].Length
    $bw.Write([byte]($(if ($sz -ge 256) { 0 } else { $sz }))); $bw.Write([byte]($(if ($sz -ge 256) { 0 } else { $sz })))
    $bw.Write([byte]0); $bw.Write([byte]0); $bw.Write([uint16]1); $bw.Write([uint16]32)
    $bw.Write([uint32]$len); $bw.Write([uint32]$offset); $offset += $len
}
foreach ($f in $frames) { $bw.Write($f) }
$bw.Close()
"Wrote $out"
