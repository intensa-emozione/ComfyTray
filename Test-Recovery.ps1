# Simulate notifications only for ComfyTray. Never suspend the PC or change display settings.
$ErrorActionPreference='Stop'
Add-Type @'
using System;
using System.Runtime.InteropServices;
public class Recovery {
    [DllImport("user32.dll",CharSet=CharSet.Unicode)] public static extern IntPtr FindWindowEx(IntPtr parent,IntPtr after,string cls,IntPtr title);
    [DllImport("user32.dll",CharSet=CharSet.Unicode)] public static extern uint RegisterWindowMessage(string name);
    [DllImport("user32.dll",SetLastError=true)] public static extern IntPtr SendMessageTimeout(IntPtr h,uint msg,UIntPtr wp,IntPtr lp,uint flags,uint timeout,out UIntPtr result);
    [DllImport("user32.dll",SetLastError=true)] public static extern bool PostMessage(IntPtr h,uint msg,UIntPtr wp,IntPtr lp);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr hwnd);
    [DllImport("user32.dll")] public static extern uint GetGuiResources(IntPtr h, uint kind);
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h,out uint pid);
    public static void Check(IntPtr parent, string cls, uint pid) {
        uint id;
        var h=FindWindowEx(parent,IntPtr.Zero,cls,IntPtr.Zero);
        if(h==IntPtr.Zero || !IsWindowVisible(h) || GetWindowThreadProcessId(h,out id)==0 || id!=pid)
            throw new Exception("Missing or hidden panel: "+cls);
    }
}
'@
$z=[IntPtr]::Zero
$controller=[Recovery]::FindWindowEx($z,$z,'ComfyTray.Controller',$z)
[uint32]$id=0
if (![Recovery]::GetWindowThreadProcessId($controller,[ref]$id)) {throw 'No controller'}
$p=Get-Process -Id $id
if ($p.Name -ne 'ComfyTray') {throw 'Unexpected application'}
function Check-Panels {
    foreach($cls in 'Shell_TrayWnd','Shell_SecondaryTrayWnd') {
        $bar=[Recovery]::FindWindowEx($z,$z,$cls,$z)
        if ($bar -eq $z) {throw 'Two taskbars required'}
        $name=if($cls -eq 'Shell_TrayWnd') {'Battery'} else {'Secondary'}
        [Recovery]::Check($bar,"ComfyTray.$name",$id)
    }
}
Check-Panels
$gdi=[Recovery]::GetGuiResources($p.Handle,0)
$taskbarCreated=[Recovery]::RegisterWindowMessage('TaskbarCreated')
if (!$taskbarCreated) {throw 'Could not register TaskbarCreated'}
foreach($evt in @(@(0x219,7),@(0x7e,32),@(0x2e3,0),@($taskbarCreated,0),@(0x218,18),@(0x218,7))) {
    if ($evt[0] -eq 0x2e3) {
        # Windows delivers DPI notifications synchronously.
        $result=[UIntPtr]::Zero
        if ([Recovery]::SendMessageTimeout($controller,$evt[0],[UIntPtr]::Zero,$z,2,2000,[ref]$result) -eq $z) {
            throw "DPI notification failed: $([Runtime.InteropServices.Marshal]::GetLastWin32Error())"
        }
    } elseif (![Recovery]::PostMessage($controller,$evt[0],[UIntPtr]([uint32]$evt[1]),$z)) {
        throw "Notification $($evt[0]) failed: $([Runtime.InteropServices.Marshal]::GetLastWin32Error())"
    }
    Start-Sleep -Milliseconds 2500
    Check-Panels
    "PASS: message $($evt[0])/$($evt[1]), both panels visible in PID $id"
}
$end=[Recovery]::GetGuiResources($p.Handle,0)
if (!$gdi -or !$end -or $end -gt $gdi + 3) {throw "GDI: $gdi -> $end"}
"GDI: $gdi -> $end"
