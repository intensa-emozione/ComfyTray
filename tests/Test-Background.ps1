$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Windows.Forms,System.Drawing
Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class BackgroundTest {
 [StructLayout(LayoutKind.Sequential)] public struct Rect { public int Left, Top, Right, Bottom; }
 [DllImport("user32.dll")] public static extern bool SetProcessDpiAwarenessContext(IntPtr context);
 [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern IntPtr FindWindow(string name, IntPtr title);
 [DllImport("user32.dll", CharSet=CharSet.Unicode, ExactSpelling=true)]
 public static extern IntPtr FindWindowExW(IntPtr parent, IntPtr after, string cls, IntPtr title);
 [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr hwnd, out Rect rect);
 [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr hwnd, IntPtr insert, int x, int y, int w, int h, uint flags);
}
'@
[void][BackgroundTest]::SetProcessDpiAwarenessContext([IntPtr](-4))
function Bounds($class) {
 $h = [IntPtr]::Zero
 if ($class -eq 'ComfyTray.Secondary') {
  $bar = [BackgroundTest]::FindWindow('Shell_SecondaryTrayWnd', [IntPtr]::Zero)
  if ($bar -ne [IntPtr]::Zero) {
   $h = [BackgroundTest]::FindWindowExW($bar, [IntPtr]::Zero, $class, [IntPtr]::Zero)
  }
 }
 if ($h -eq [IntPtr]::Zero) { $h = [BackgroundTest]::FindWindow($class, [IntPtr]::Zero) }
 $r = New-Object BackgroundTest+Rect
 if (![BackgroundTest]::GetWindowRect($h, [ref]$r)) { throw "Window unavailable: $class" }
 $r
}
$source = Bounds 'Shell_TrayWnd'
$target = Bounds 'ComfyTray.Secondary'
$sx = $source.Left + [int](($source.Right - $source.Left) * 0.75)
$bmp = New-Object Drawing.Bitmap 1,1
$g = [Drawing.Graphics]::FromImage($bmp)
function Pixel($x,$y) {
 $g.CopyFromScreen($x,$y,0,0,[Drawing.Size]::new(1,1))
 $bmp.GetPixel(0,0).ToArgb()
}
$form = New-Object Windows.Forms.Form
try {
 $form.StartPosition = 'Manual'
 $form.FormBorderStyle = 'None'
 $form.TopMost = $true
 $form.Bounds = [Drawing.Rectangle]::new($sx-80, $source.Top-60, 160, $source.Bottom-$source.Top+60)
 $form.Show()
 for ($i=0; $i -lt 2; $i++) { [void][BackgroundTest]::SetWindowPos($form.Handle,[IntPtr](-1),$sx-80,$source.Top-60,160,$source.Bottom-$source.Top+60,0x10); [Windows.Forms.Application]::DoEvents() }
 $observed = foreach ($color in @([Drawing.Color]::Red,[Drawing.Color]::Blue)) {
  $form.BackColor = $color
  $form.Refresh()
  [void][BackgroundTest]::SetWindowPos($form.Handle,[IntPtr](-2),0,0,0,0,0x13)
  [void][BackgroundTest]::SetWindowPos($form.Handle,[IntPtr](-1),0,0,0,0,0x13)
  [Windows.Forms.Application]::DoEvents()
  Start-Sleep -Milliseconds 2200
  if ((Pixel $sx ($source.Bottom-3)) -ne $color.ToArgb()) { throw 'Test surface did not cover source sample.' }
  $r = Bounds 'ComfyTray.Secondary'
  Pixel ($r.Left+3) ($r.Bottom-5)
 }
 if ($observed[0] -ne $observed[1]) { throw 'Secondary tray changes color with primary-screen content.' }
 Write-Host 'Pass: primary-screen color changes do not tint the secondary tray.'
} finally { $form.Dispose(); $g.Dispose(); $bmp.Dispose() }
