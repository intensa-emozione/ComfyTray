$ErrorActionPreference='Stop'
Add-Type -AssemblyName System.Drawing
Add-Type @'
using System; using System.Runtime.InteropServices;
public class PanelCapture {
[DllImport("user32.dll")] public static extern IntPtr SetThreadDpiAwarenessContext(IntPtr c);
[DllImport("user32.dll")] public static extern IntPtr FindWindow(string cls,IntPtr title);
[DllImport("user32.dll")] public static extern IntPtr FindWindowEx(IntPtr h,IntPtr after,string cls,IntPtr title);
[DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out System.Drawing.Rectangle r);
[DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr hwnd);
}
'@ -ReferencedAssemblies System.Drawing
$old=[PanelCapture]::SetThreadDpiAwarenessContext([IntPtr](-4))
try {
    foreach($n in 'Secondary','Battery') {
        $shell=if ($n -eq 'Battery') {'Shell_TrayWnd'} else {'Shell_SecondaryTrayWnd'}
        $bar=[PanelCapture]::FindWindow($shell,[IntPtr]::Zero)
        $h=[PanelCapture]::FindWindowEx($bar,[IntPtr]::Zero,"ComfyTray.$n",[IntPtr]::Zero)
        $r=New-Object Drawing.Rectangle
        if (![PanelCapture]::IsWindowVisible($h) -or ![PanelCapture]::GetWindowRect($h,[ref]$r)) {throw "$n is not visible"}
        $img=New-Object Drawing.Bitmap ($r.Width-$r.X),($r.Height-$r.Y)
        $g=[Drawing.Graphics]::FromImage($img)
        try {
            $g.CopyFromScreen($r.X,$r.Y,0,0,$img.Size)
            $img.Save("$env:TEMP\ComfyTray-$n.png")
            Write-Host "$n $($img.Width)x$($img.Height)"
        } finally { $g.Dispose(); $img.Dispose() }
    }
} finally { [void][PanelCapture]::SetThreadDpiAwarenessContext($old) }
