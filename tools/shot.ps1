# Screenshot Open Power Designer on a given workflow tab (for checks and docs).
# Usage: .\tools\shot.ps1 -Tab 2 -Out C:\path\shot.png [-Exe target\debug\opd-app.exe]
# The process is made per-monitor DPI aware first: at 125 % display scaling a DPI-unaware capture
# only grabs the top-left 80 % of the window.
param([int]$Tab = 1, [Parameter(Mandatory)][string]$Out, [string]$Exe = "$PSScriptRoot\..\target\debug\opd-app.exe")
Add-Type -AssemblyName System.Drawing
Add-Type @"
using System; using System.Runtime.InteropServices;
public static class OpdShot {
  [StructLayout(LayoutKind.Sequential)] public struct RC { public int L, T, R, B; }
  [DllImport("user32.dll")] public static extern bool SetProcessDpiAwarenessContext(IntPtr v);
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RC r);
  [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr h, IntPtr hdc, uint f);
}
"@
[void][OpdShot]::SetProcessDpiAwarenessContext([IntPtr](-4))
$p = Start-Process $Exe -ArgumentList "--tab", "$Tab" -PassThru
for ($i = 0; $i -lt 60; $i++) { Start-Sleep -Milliseconds 500; $p.Refresh(); if ($p.MainWindowTitle) { break } }
Start-Sleep 2; $p.Refresh(); $h = $p.MainWindowHandle
$r = New-Object OpdShot+RC; [void][OpdShot]::GetWindowRect($h, [ref]$r)
$bmp = New-Object System.Drawing.Bitmap ($r.R - $r.L), ($r.B - $r.T)
$g = [System.Drawing.Graphics]::FromImage($bmp); $hdc = $g.GetHdc()
[void][OpdShot]::PrintWindow($h, $hdc, 2); $g.ReleaseHdc($hdc); $g.Dispose()
$bmp.Save($Out, [System.Drawing.Imaging.ImageFormat]::Png); $bmp.Dispose()
Stop-Process -Id $p.Id
"saved $Out ($($r.R - $r.L) x $($r.B - $r.T) px)"
