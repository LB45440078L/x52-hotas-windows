# SPDX-License-Identifier: BSD-3-Clause
# Generates the source icon for `tauri icon`. Kept in the repo so the artwork is
# reproducible rather than a mystery binary.
param([string]$Out = "installer/icon-source.png")

Add-Type -AssemblyName System.Drawing

$size = 1024
$bmp = New-Object System.Drawing.Bitmap($size, $size)
$g = [System.Drawing.Graphics]::FromImage($bmp)
$g.SmoothingMode = [System.Drawing.Drawing2D.SmoothingMode]::AntiAlias
$g.TextRenderingHint = [System.Drawing.Text.TextRenderingHint]::AntiAliasGridFit

# Background: deep charcoal with a green edge, echoing the MFD.
$bg = New-Object System.Drawing.SolidBrush([System.Drawing.Color]::FromArgb(255, 16, 19, 22))
$g.FillRectangle($bg, 0, 0, $size, $size)

$pen = New-Object System.Drawing.Pen([System.Drawing.Color]::FromArgb(255, 60, 220, 130), 28)
$g.DrawRectangle($pen, 60, 60, $size - 120, $size - 120)

# Three MFD-style lines.
$line = New-Object System.Drawing.Pen([System.Drawing.Color]::FromArgb(255, 60, 220, 130), 18)
$g.DrawLine($line, 150, 300, $size - 150, 300)
$g.DrawLine($line, 150, 360, $size - 300, 360)

# "X52" wordmark.
$font = New-Object System.Drawing.Font("Consolas", 300, [System.Drawing.FontStyle]::Bold, [System.Drawing.GraphicsUnit]::Pixel)
$fg = New-Object System.Drawing.SolidBrush([System.Drawing.Color]::FromArgb(255, 60, 220, 130))
$fmt = New-Object System.Drawing.StringFormat
$fmt.Alignment = [System.Drawing.StringAlignment]::Center
$g.DrawString("X52", $font, $fg, (New-Object System.Drawing.RectangleF(0, 420, $size, 400)), $fmt)

# "PRO" subscript.
$font2 = New-Object System.Drawing.Font("Consolas", 96, [System.Drawing.FontStyle]::Bold, [System.Drawing.GraphicsUnit]::Pixel)
$g.DrawString("PRO", $font2, $fg, (New-Object System.Drawing.RectangleF(0, 760, $size, 140)), $fmt)

$dir = Split-Path -Parent $Out
if ($dir -and -not (Test-Path $dir)) { New-Item -ItemType Directory -Path $dir | Out-Null }
$bmp.Save($Out, [System.Drawing.Imaging.ImageFormat]::Png)
$g.Dispose(); $bmp.Dispose()
Write-Output "wrote $Out"
