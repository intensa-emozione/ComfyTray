param([switch]$ExitTest,[switch]$ToggleTest,[switch]$Edges,[switch]$Native,[switch]$Capture,[switch]$BatteryRefresh,[switch]$BatteryFeedback)
$ErrorActionPreference='Stop'
Add-Type @'
using System;
using System.Threading;
using System.Runtime.InteropServices;
public class MenuCheck {
    readonly uint pid;
    readonly IntPtr owner;
    IntPtr menu;
    [DllImport("user32.dll")] static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] static extern void keybd_event(byte k,byte s,uint flags,UIntPtr info);
    struct Point {public int x,y;}
    struct Rect {public int left,top,right,bottom;}
    [DllImport("user32.dll")] public static extern IntPtr SetThreadDpiAwarenessContext(IntPtr c);
    [DllImport("user32.dll")] static extern IntPtr FindWindowEx(IntPtr h, IntPtr prev, string name, IntPtr title);
    [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr h,out Rect r);
    [DllImport("user32.dll")] static extern bool GetClientRect(IntPtr h,out Rect r);
    [DllImport("user32.dll")] static extern bool ClientToScreen(IntPtr h,ref Point p);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr hwnd);
    [DllImport("user32.dll")] static extern bool GetCursorPos(out Point pos);
    [DllImport("user32.dll")] static extern bool SetCursorPos(int x,int y);
    [DllImport("user32.dll")] static extern void mouse_event(uint flags,uint x,uint y,uint data,UIntPtr info);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h,out uint id);
    [DllImport("user32.dll")] static extern bool PostMessage(IntPtr h,uint msg,IntPtr wp,IntPtr lp);
    [DllImport("user32.dll")] static extern IntPtr WindowFromPoint(Point pt);
    [DllImport("user32.dll")] static extern IntPtr GetAncestor(IntPtr h,uint type);
    static IntPtr Find(IntPtr root,string cls) {return FindWindowEx(root,IntPtr.Zero,cls,IntPtr.Zero);}
    bool Owned(IntPtr h) {
        uint id;
        return h!=IntPtr.Zero && GetWindowThreadProcessId(h,out id)!=0 && id==pid;
    }
    bool IsMenu(IntPtr h) {
        return Owned(h) && Find(IntPtr.Zero,"ComfyTray.Settings")==h && IsWindowVisible(h);
    }
    public MenuCheck(uint processId) {
        pid=processId;
        owner=Find(IntPtr.Zero,"ComfyTray.Controller");
        if(!Owned(owner)) throw new Exception("No ComfyTray controller");
    }
    [DllImport("user32.dll",CharSet=CharSet.Unicode)]
    static extern int GetWindowText(IntPtr h,System.Text.StringBuilder buf,int size);
    public string BatteryStamp() {
        var panel=Find(Find(IntPtr.Zero,"Shell_TrayWnd"),"ComfyTray.Battery");
        Point start;
        Rect r;
        if(!Owned(panel) || !GetWindowRect(panel,out r) || !GetCursorPos(out start))
            throw new Exception("Missing primary panel");
        try {
            SetCursorPos(r.left+(r.right-r.left)*8/100,(r.top+r.bottom)/2);
            Thread.Sleep(1250);
            var tip=Find(IntPtr.Zero,"ComfyTray.Tooltip");
            var text=new System.Text.StringBuilder(1024);
            if(!Owned(tip) || !IsWindowVisible(tip) || GetWindowText(tip,text,1024)==0)
                throw new Exception("No tooltip");
            var stamp=System.Text.RegularExpressions.Regex.Match(text.ToString(),@"\d\d:\d\d:\d\d");
            if(!stamp.Success) throw new Exception("Expected a live battery reading");
            return stamp.Value;
        } finally { SetCursorPos(start.x,start.y); }
    }
    public void Refresh() {
        if(!Owned(owner) || !PostMessage(owner,0x7e,(IntPtr)32,IntPtr.Zero)) throw new Exception("Refresh failed");
    }
    public void Open(bool primary,int X,int Y) {
        if(IsWindowVisible(Find(IntPtr.Zero,"ComfyTray.Settings"))) throw new Exception("Settings already open");
        Point start;
        if(!GetCursorPos(out start)) throw new Exception("No cursor");
        var bar=Find(IntPtr.Zero,primary?"Shell_TrayWnd":"Shell_SecondaryTrayWnd");
        var panel=Find(bar,primary?"ComfyTray.Battery":"ComfyTray.Secondary");
        try {
            Rect r;
            if(bar==IntPtr.Zero || !Owned(panel) || !IsWindowVisible(panel) || !GetWindowRect(panel,out r)) throw new Exception("No overlay");
            int x=r.left+Math.Min(r.bottom-r.top,(r.right-r.left)/2), y=(r.top+r.bottom)/2;
            if(X==-2) x=r.left-12;
            if(X>=0) {
                x=r.left+1+(r.right-r.left-3)*X/100;
                y=r.top+1+(r.bottom-r.top-3)*Y/100;
            }
            SetCursorPos(x,y);
            Thread.Sleep(80);
            Point click;
            if(!GetCursorPos(out click) || click.x!=x || click.y!=y || GetAncestor(WindowFromPoint(click),2)!=bar ||
               !Owned(owner) || !Owned(panel) || !IsWindowVisible(panel) || !GetWindowRect(panel,out r) ||
               (X==-2 ? x!=r.left-12 : x<r.left || x>=r.right) || y<r.top || y>=r.bottom)
                throw new Exception("Cursor moved or taskbar obscured");
            mouse_event(8,0,0,0,UIntPtr.Zero);
            mouse_event(16,0,0,0,UIntPtr.Zero);
            if(X==-2) {
                bool lost=false;
                for(int i=0;i<175;i++) {
                    Thread.Sleep(40);
                    if(!IsWindowVisible(panel)) lost=true;
                }
                if(GetForegroundWindow()!=bar) throw new Exception("Native taskbar lost focus");
                GetCursorPos(out click);
                if(click.x==x && click.y==y) {
                    keybd_event(27,0,0,UIntPtr.Zero);
                    keybd_event(27,0,2,UIntPtr.Zero);
                }
                if(lost) throw new Exception("Panel disappeared during native context menu");
                Console.WriteLine("PASS: panel remained visible outside overlay");
                return;
            }
            for(int i=0;i<30;i++) {
                Thread.Sleep(40);
                if(!IsWindowVisible(panel)) throw new Exception("Panel disappeared at "+X+","+Y);
                var h=Find(IntPtr.Zero,"ComfyTray.Settings");
                if(IsMenu(h)) {
                    menu=h;
                    var b=Bounds();
                    Console.WriteLine("PASS: ComfyTray settings primary={0}, {1}x{2}",primary,b[2],b[3]);
                    return;
                }
            }
            throw new Exception("Menu not found at "+X+","+Y);
        } finally {
            SetCursorPos(start.x,start.y);
        }
    }
    public int[] Bounds() {
        Rect r;
        var origin=new Point();
        if(!IsMenu(menu) || !GetClientRect(menu,out r) || !ClientToScreen(menu,ref origin) || r.right<=0 || r.bottom<=0)
            throw new Exception("Settings unavailable");
        return new[]{origin.x,origin.y,r.right,r.bottom};
    }
    void CheckPoint(int[] b,int x,int y) {
        if(WindowFromPoint(new Point{x=b[0]+x,y=b[1]+y})!=menu || !IsMenu(menu))
            throw new Exception("Settings moved or obscured");
    }
    public int[] CaptureBounds() {
        var b=Bounds();
        foreach(int x in new[]{b[2]/16,b[2]/2,b[2]*15/16})
            foreach(int y in new[]{b[3]/16,b[3]/2,b[3]*15/16}) CheckPoint(b,x,y);
        return b;
    }
    public void Click(int logicalX,int logicalY) {
        var b=Bounds();
        int x=(logicalX*b[2]+230)/460, y=(logicalY*b[3]+285)/570;
        var pos=(IntPtr)((y<<16)|x);
        CheckPoint(b,x,y);
        if(!PostMessage(menu,0x201,(IntPtr)1,pos)) throw new Exception("WM_LBUTTONDOWN failed");
        Thread.Sleep(60);
        var now=Bounds();
        if(now[2]!=b[2] || now[3]!=b[3]) throw new Exception("Settings resized");
        CheckPoint(now,x,y);
        if(!PostMessage(menu,0x202,IntPtr.Zero,pos)) throw new Exception("WM_LBUTTONUP failed");
        Thread.Sleep(220);
    }
    public void Close() {
        var h=menu;
        menu=IntPtr.Zero;
        if(!IsMenu(h)) return;
        if(!PostMessage(h,0x10,IntPtr.Zero,IntPtr.Zero)) throw new Exception("WM_CLOSE failed");
        for(int i=0;i<50 && IsMenu(h);i++) Thread.Sleep(20);
        if(IsMenu(h)) throw new Exception("Settings did not close");
    }
}
'@
function Save-Tab($screen,$tab) {
    $b=$menu.CaptureBounds()
    $img=[Drawing.Bitmap]::new($b[2],$b[3])
    try {
        $g=[Drawing.Graphics]::FromImage($img)
        try { $g.CopyFromScreen($b[0],$b[1],0,0,$img.Size) }
        finally { $g.Dispose() }
        if (($menu.CaptureBounds() -join ',') -ne ($b -join ',')) {throw 'Settings moved during capture'}
        $path="$env:TEMP\opencode\Menu-$screen-$tab.png"
        $img.Save($path,[Drawing.Imaging.ImageFormat]::Png)
        if ($BatteryFeedback) {
            $r=[Drawing.Rectangle]::new([int](211*$b[2]/460),[int](526*$b[3]/570),[int](104*$b[2]/460),[int](27*$b[3]/570))
            $label=$img.Clone($r,$img.PixelFormat)
            try {
                $path="$env:TEMP\opencode\Label-$tab.png"
                $label.Save($path,[Drawing.Imaging.ImageFormat]::Png)
            } finally { $label.Dispose() }
        }
        (Get-FileHash -LiteralPath $path).Hash
    } finally { $img.Dispose() }
}
function Test-Toggle {
    $key=[Microsoft.Win32.Registry]::CurrentUser.CreateSubKey('Software\ComfyTray\Profiles')
    $name=$null
    try {
        if ($key.ValueCount) {'SKIP: custom monitor profiles'; return}
        $menu.Open($true,-1,50)
        $menu.Click(230,78)
        if ($key.ValueCount) {'SKIP: custom monitor profiles'; return}
        $menu.Click(410,157)
        if ($key.ValueCount -ne 1) {throw 'Expected one new monitor profile'}
        $name=$key.GetValueNames()[0]
        $first=$key.GetValue($name)
        $menu.Click(410,157)
        $second=$key.GetValue($name)
        if (($first[1] -bxor $second[1]) -ne 128) {throw 'Unexpected card mask'}
        [void]$menu.Bounds()
        'PASS: toggled one card twice in the same window'
    } finally {
        try { $menu.Close() }
        finally {
            try {
                if ($name) {
                    $key.DeleteValue($name,$false)
                    $menu.Refresh()
                }
            } finally { $key.Dispose() }
        }
    }
}
$current=Get-Process ComfyTray
$menu=[MenuCheck]::new($current.Id)
$old=[MenuCheck]::SetThreadDpiAwarenessContext([IntPtr](-4))
try {
    if ($Capture -or $BatteryFeedback) {
        Add-Type -AssemblyName System.Drawing
        [void][IO.Directory]::CreateDirectory("$env:TEMP\opencode")
    } elseif ($Native) {
        $menu.Open($false,-2,50)
        return
    } elseif ($Edges) {
        foreach($point in @(@(0,50),@(100,50),@(40,50),@(61,50),@(82,50),@(50,0),@(50,100),@(25,50),@(75,50))) {
            $menu.Open($false,$point[0],$point[1])
            $menu.Close()
            Start-Sleep -Milliseconds 110
        }
        return
    }
    if ($BatteryFeedback) {
        # Verify completion even when every receiver is asleep. Capture just
        # the footer label so changing live values or focus cannot hide a failure.
        $menu.Open($true,8,50)
        $menu.Click(260,540)
        Start-Sleep -Milliseconds 400
        $result = Save-Tab 'battery' 'result'
        Start-Sleep -Milliseconds 2100
        $ready = Save-Tab 'battery' 'ready'
        if ($result -eq $ready) {throw 'No temporary poll result in the footer'}
        Write-Host 'PASS: battery poll result appears and clears'
        return
    }
    if ($BatteryRefresh) {
        $times = foreach ($i in 1..2) {
            $menu.Open($true,8,50)
            if ($Capture) { $null = Save-Tab 'battery' $i }
            $menu.Click(260,540)
            $menu.Close()
            $menu.BatteryStamp()
        }
        $elapsed = (([TimeSpan]::Parse($times[1]) - [TimeSpan]::Parse($times[0])).TotalSeconds + 86400) % 86400
        if ($elapsed -lt 1 -or $elapsed -ge 10) { throw "No out-of-cycle battery reading: $times" }
        Write-Host "PASS: consecutive manual battery polls: $times"
        return
    }
    foreach($screen in 'primary','secondary') {
        $menu.Open(($screen -eq 'primary'),-1,50)
        if ($Capture) {
            $tabs=90,230,372
            $hashes=for($i=0;$i -lt $tabs.Length;$i++) {
                $menu.Click($tabs[$i],78)
                Save-Tab $screen $i
            }
            if (@($hashes | Select-Object -Unique).Count -ne 3) {throw "Identical tab captures on $screen"}
        }
        $menu.Close()
        Start-Sleep -Milliseconds 250
    }
    if ($Capture) {return}
    if ($ToggleTest) {Test-Toggle}
    if (!$ExitTest) {return}
    $exe=$current.Path
    $key='HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
    $before=(Get-Item $key).GetValue('ComfyTray')
    try {
        Start-Sleep -Milliseconds 250
        $menu.Open($true,-1,50)
        $menu.Click(372,78)
        $menu.Click(225,478)
        if (!$current.WaitForExit(3000)) {throw 'Failed to close from menu'}
        if ((Get-Item $key).GetValue('ComfyTray') -cne $before) {throw 'Autostart changed'}
        'PASS: menu exits, autostart preserved'
    } finally {
        if ($current.HasExited) {Start-Process $exe '--start'}
    }
} finally {
    try { $menu.Close() }
    finally { [void][MenuCheck]::SetThreadDpiAwarenessContext($old) }
}
