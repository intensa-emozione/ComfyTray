param([switch]$Capture,[switch]$CpuOnly,[switch]$RequirePower,[switch]$Extended,[switch]$Icons,[switch]$Steady,[switch]$NetworkOnly)
$ErrorActionPreference='Stop'
Add-Type -AssemblyName System.Drawing
Add-Type @'
using System;
using System.Runtime.InteropServices;
using System.Drawing;
public class TipTest {
  [DllImport("user32.dll")] public static extern IntPtr SetThreadDpiAwarenessContext(IntPtr c);
  [DllImport("user32.dll")] public static extern IntPtr FindWindowEx(IntPtr h, IntPtr prev, string name, IntPtr title);
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h,out Rectangle r);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr hwnd);
  [DllImport("user32.dll")] public static extern bool GetCursorPos(out Point pos);
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x,int y);
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll",CharSet=CharSet.Unicode)] public static extern int GetWindowText(IntPtr h,System.Text.StringBuilder buf,int size);
  public static Rectangle Bounds(IntPtr window) {
    Rectangle r;
    if(!GetWindowRect(window,out r)) throw new Exception("No window");
    return Rectangle.FromLTRB(r.X,r.Y,r.Width,r.Height);
  }
  static bool HasText(Bitmap header) {
    var bg=header.GetPixel(0,0);
    for(int y=0;y<header.Height;y+=2) {
      for(int x=0;x<header.Width;x+=2) {
        var pixel=header.GetPixel(x,y);
        if(Math.Abs(pixel.R-bg.R)+Math.Abs(pixel.G-bg.G)+Math.Abs(pixel.B-bg.B)>65) return true;
      }
    }
    return false;
  }
  public static string[] Transitions(IntPtr tip, out int frames) {
    var timer=System.Diagnostics.Stopwatch.StartNew();
    var events=new System.Collections.Generic.List<string>();
    Rectangle last=Rectangle.Empty;
    frames=0;
    using(var header=new Bitmap(80,45))
    using(var g=Graphics.FromImage(header)) {
      while(timer.ElapsedMilliseconds<3200) {
        var r=IsWindowVisible(tip) ? Bounds(tip) : Rectangle.Empty;
        if(r!=last) {
          var s=new System.Text.StringBuilder(1024);
          GetWindowText(tip,s,s.Capacity);
          events.Add(String.Format("{0} ms {1} rows={2}",timer.ElapsedMilliseconds,r,s.ToString().Split('\n').Length));
          last=r;
        }
        if(!r.IsEmpty) {
          g.CopyFromScreen(r.X+12,r.Y+7,0,0,header.Size);
          if(HasText(header)) frames++;
          else if(frames>0) events.Add(timer.ElapsedMilliseconds+" ms blank header");
        }
        System.Threading.Thread.Sleep(10);
      }
    }
    return events.ToArray();
  }
}
'@ -ReferencedAssemblies System.Drawing
$zero=[IntPtr]::Zero
$old=[TipTest]::SetThreadDpiAwarenessContext([IntPtr](-4))
$pos=New-Object Drawing.Point
[void][TipTest]::GetCursorPos([ref]$pos)
$tip=[TipTest]::FindWindowEx($zero,$zero,'ComfyTray.Tooltip',$zero)
if (!$tip.ToInt64()) {throw 'No tooltip window'}
$unstable=0
try {
    foreach($name in 'Battery','Secondary'){
        if($NetworkOnly -and $name -eq 'Battery'){continue}
        $shell=if($name -eq 'Battery'){'Shell_TrayWnd'}else{'Shell_SecondaryTrayWnd'}
        $bar=[TipTest]::FindWindowEx($zero,$zero,$shell,$zero)
        $panel=[TipTest]::FindWindowEx($bar,$zero,"ComfyTray.$name",$zero)
        $r=[TipTest]::Bounds($panel)
        $screenBar=[TipTest]::Bounds($bar)
        $cpu,$gpu,$net=if($name -eq 'Battery'){76,92,-1}elseif($Icons){34,43,55}else{46,56,66}
        $spots=if($name -eq 'Battery') {8,50,$cpu,$gpu} elseif($Icons){5,23,$cpu,$gpu,$net,65,73,94} else {5,34,$cpu,$gpu,$net,73,79,94}
        if ($Steady) {$spots=$cpu,$gpu}
        if ($CpuOnly) {$spots=$cpu}
        if ($NetworkOnly) {$spots=$net}
        foreach($n in $spots) {
            $x=[int]($r.Left+$r.Width*$n/100)
            $y=[int]($r.Top+$r.Height/2)
            [void][TipTest]::SetCursorPos($x,$y)
            if($Steady) {
                $frames=0
                $events=@([TipTest]::Transitions($tip,[ref]$frames))
                "$name $n%: $frames frames; $($events -join ' -> ')"
                if($events.Count -ne 1 -or $frames -lt 20){$unstable++}
            }
            elseif($n -in $cpu,$gpu,$net){Start-Sleep -Milliseconds 2350}
            else {Start-Sleep -Milliseconds 1050}
            $actual=New-Object Drawing.Point
            [void][TipTest]::GetCursorPos([ref]$actual)
            if ($actual.X -ne $x -or $actual.Y -ne $y) {throw "Pointer moved away from $name $n"}
            if (![TipTest]::IsWindowVisible($tip)) {throw "Missing tip: $name $n"}
            if ($Extended -or $CpuOnly -or $NetworkOnly) {
                $text=New-Object Text.StringBuilder 1024
                [void][TipTest]::GetWindowText($tip,$text,1024)
            }
            if ($CpuOnly -or ($Extended -and $n -eq $cpu)) {
                if ($text.ToString() -notmatch '^CPU\D+(\d{1,3})[^\n]*[\s\S]+?(\d+,\d\d)\s') {throw 'Expected CPU temperature and clock'}
                "CPU: $($Matches[1]) C, $($Matches[2]) GHz"
                if ($RequirePower) {
                    if ($text.ToString() -notmatch 'CPU: (\d+),(\d) \u0412\u0442$') {throw 'Expected CPU package power'}
                    $watts=[int]$Matches[1]+[int]$Matches[2]/10
                    if ($watts -le 0 -or $watts -gt 1000) {throw "Invalid power: $watts W"}
                    "CPU: $watts W"
                }
            }
            if ($Extended -and $n -eq $gpu) {
                foreach($pattern in '^GPU','\d+%','GPU: \d+ \u041c\u0413\u0446','GPU: \d+,\d \u0412\u0442','\d+ \u041c\u0438\u0411') {
                    if ($text.ToString() -notmatch $pattern) {throw "Missing GPU field $pattern"}
                }
            }
            if (($Extended -or $NetworkOnly) -and $n -eq $net) {
                $pingLabel='(?m)^\u041f\u0438\u043d\u0433 \u0434\u043e \u0424\u0440\u0430\u043d\u043a\u0444\u0443\u0440\u0442\u0430: '
                if ($text.ToString() -match '1\.1\.1\.1|speedtest\.myloc\.de' -or [regex]::Matches($text.ToString(),'(?m)^\u041f\u0438\u043d\u0433 ').Count -ne 1) {throw 'Expected exactly one ping row without legacy targets'}
                foreach($pattern in $pingLabel, 'ipify.org', 'Shift','\u0431\u0438\u0442/\u0441') {
                    if ($text.ToString() -notmatch $pattern) {throw "Missing network field $pattern"}
                }
                if ($NetworkOnly) {
                    if ($text.ToString() -notmatch ($pingLabel+'\u2248?(\d+)\s*\u043c\u0441\s*\u00b7\s*(ICMP|HTTPS)\r?$')) {throw 'Missing Frankfurt timing or protocol'}
                    "PASS: lg.kernelhost.com $($Matches[1]) ms $($Matches[2])"
                }
            }
            if ([TipTest]::GetForegroundWindow() -eq $tip) {throw 'Tip took focus'}
            $box=[TipTest]::Bounds($tip)
            if($box.Bottom -gt $screenBar.Top -or $box.Left -lt $screenBar.Left -or $box.Right -gt $screenBar.Right){throw "Outside monitor: $box"}
            if($Capture) {
                $image=New-Object Drawing.Bitmap $box.Width,$box.Height
                $g=[Drawing.Graphics]::FromImage($image)
                try {
                    $g.CopyFromScreen($box.Location,[Drawing.Point]::Empty,$box.Size)
                    $image.Save("$env:TEMP\opencode\tip-$name-$n.png")
                } finally {$g.Dispose();$image.Dispose()}
            }
            if(!$Steady){"PASS: $name $n% $box"}
            else {
                [void][TipTest]::SetCursorPos($r.Left-15,$y)
                Start-Sleep -Milliseconds 250
                if([TipTest]::IsWindowVisible($tip)){throw 'Tooltip remained visible'}
            }
        }
        [void][TipTest]::SetCursorPos($r.Left-15,$y)
        Start-Sleep -Milliseconds 260
        if([TipTest]::IsWindowVisible($tip)){throw 'Tooltip remained visible'}
    }
    if ($unstable) {throw "Tooltip moved, disappeared or lost its header after opening: $unstable cases"}
} finally {
    [void][TipTest]::SetCursorPos($pos.X,$pos.Y)
    [void][TipTest]::SetThreadDpiAwarenessContext($old)
}
