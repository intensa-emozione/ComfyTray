# Windows PowerShell 5.1. Start ComfyTray first.
[CmdletBinding()]
param([ValidateRange(1,150)][int]$MaxWindows = 20, [switch]$Both)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes, WindowsBase, System.Windows.Forms
if (-not ('DynamicTrayProbe' -as [type])) {
    Add-Type -ReferencedAssemblies System.Windows.Forms,System.Drawing -TypeDefinition @'
using System;
using System.Drawing;
using System.Runtime.InteropServices;
using System.Windows.Forms;

public sealed class DynamicTrayProbe : Form {
    [DllImport("user32.dll")] public static extern IntPtr SetThreadDpiAwarenessContext(IntPtr context);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern IntPtr FindWindow(string cls, string title);
    [DllImport("user32.dll", CharSet=CharSet.Unicode, ExactSpelling=true)]
    static extern IntPtr FindWindowExW(IntPtr parent, IntPtr after, string cls, string title);
    public static IntPtr FindPanel(IntPtr bar, string cls) {
        IntPtr child = FindWindowExW(bar, IntPtr.Zero, cls, null);
        return child != IntPtr.Zero ? child : Find(cls);
    }
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr hwnd);
    [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr hwnd, out RectangleEdges r);
    [StructLayout(LayoutKind.Sequential)]
    public struct RectangleEdges { public int Left, Top, Right, Bottom; }
    public static IntPtr Find(string cls) {
        IntPtr h = FindWindow(cls, null);
        if (h == IntPtr.Zero) throw new Exception("Missing window: " + cls);
        return h;
    }
    public static RectangleEdges BoundsOf(IntPtr h, string cls) {
        RectangleEdges r;
        if (!IsWindowVisible(h) || !GetWindowRect(h, out r) || r.Right <= r.Left || r.Bottom <= r.Top)
            throw new Exception("Missing or hidden: " + cls);
        return r;
    }

    [StructLayout(LayoutKind.Sequential, Pack=4)]
    struct Key { public Guid fmtid; public uint id; }
    [StructLayout(LayoutKind.Sequential)]
    struct PropVariant { public ushort vt, a, b, c; public IntPtr text, padding; }
    [ComImport, Guid("886D8EEB-8CF2-4446-8D02-CDBA1DBDCF99"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    interface IPropertyStore {
        void GetCount(out uint count);
        void GetAt(uint index, out Key key);
        void GetValue(ref Key key, out PropVariant value);
        void SetValue(ref Key key, ref PropVariant value);
        void Commit();
    }
    [DllImport("shell32.dll", PreserveSig=false)]
    static extern void SHGetPropertyStoreForWindow(IntPtr hwnd, ref Guid iid,
        [MarshalAs(UnmanagedType.Interface)] out IPropertyStore store);

    protected override bool ShowWithoutActivation { get { return true; } }
    public void Open(Rectangle work, int index) {
        StartPosition = FormStartPosition.Manual;
        Bounds = new Rectangle(work.Left + 20, work.Top + 20, 200, 80);
        Text = "ComfyTray test " + index;
        ShowInTaskbar = true;
        Guid iid = typeof(IPropertyStore).GUID;
        IPropertyStore store;
        SHGetPropertyStoreForWindow(Handle, ref iid, out store);
        Key key = new Key { fmtid = new Guid("9F4C2855-9F79-4B39-A8D0-E1D42DE1D5F3"), id = 5 };
        PropVariant value = new PropVariant { vt = 31 }; // VT_LPWSTR, PKEY_AppUserModel_ID
        try {
            value.text = Marshal.StringToCoTaskMemUni("ComfyTray.Test." + Guid.NewGuid().ToString("N"));
            store.SetValue(ref key, ref value);
            store.Commit();
        } finally {
            Marshal.FreeCoTaskMem(value.text);
            Marshal.ReleaseComObject(store);
        }
        Show();
    }
}
'@
}

$peer = [System.Windows.Automation.PropertyCondition]::new(
    [System.Windows.Automation.AutomationElement]::ClassNameProperty,
    'Taskbar.TaskListButtonAutomationPeer')

function Measure-Bar($shell, $panel) {
    $hwnd = [DynamicTrayProbe]::Find($shell)
    $bar = [DynamicTrayProbe]::BoundsOf($hwnd, $shell)
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($hwnd)
    $buttons = $root.FindAll([System.Windows.Automation.TreeScope]::Descendants, $peer)
    $right = $null
    $count = 0
    foreach ($button in $buttons) {
        $info = $button.Current
        $r = $info.BoundingRectangle
        if ($info.IsOffscreen -or $r.IsEmpty -or $r.Width -le 0 -or $r.Height -le 0 -or
            $r.Bottom -le $bar.Top -or $r.Top -ge $bar.Bottom -or
            $r.Right -le $bar.Left -or $r.Left -ge $bar.Right) { continue }
        $count++
        if ($null -eq $right -or $r.Right -gt $right) { $right = [Math]::Ceiling($r.Right) }
    }
    $p = [DynamicTrayProbe]::BoundsOf([DynamicTrayProbe]::FindPanel($hwnd, $panel), $panel)
    if ($p.Left -lt $bar.Left -or $p.Right -gt $bar.Right -or
        $p.Bottom -le $bar.Top -or $p.Top -ge $bar.Bottom) { throw "$panel outside $shell" }
    [pscustomobject]@{
        Count = $count; Right = $right; Left = $p.Left
        Width = $p.Right - $p.Left; Height = $p.Bottom - $p.Top
        Gap = if ($count) { $p.Left - $right } else { $null }
    }
}

function Wait-Layout($phase, $initial, $previous) {
    $timer = [Diagnostics.Stopwatch]::StartNew()
    $last = ''
    do {
        [System.Windows.Forms.Application]::DoEvents()
        Start-Sleep -Milliseconds 80
        try {
            $a = Measure-Bar 'Shell_TrayWnd' 'ComfyTray.Battery'
            $b = Measure-Bar 'Shell_SecondaryTrayWnd' 'ComfyTray.Secondary'
            $summary = "primary: $a; secondary: $b"
            if (!$a.Count) { throw 'No visible primary task buttons' }
            if ($a.Gap -lt 0 -or ($b.Count -and $b.Gap -lt 0)) { throw 'Task button overlap' }
            if ($phase -eq 'load') {
                if ($b.Count -le $previous.Count -and $b.Right -le $previous.Right) {
                    throw 'No additional secondary button visible (grouping or overflow)'
                }
            }
            if ($phase -eq 'restore') {
                foreach ($pair in @(@($a,$initial.Primary), @($b,$initial.Secondary))) {
                    $now, $before = $pair
                    if ($now.Width -ne $before.Width -or $now.Height -ne $before.Height -or
                        $now.Count -ne $before.Count -or $now.Right -ne $before.Right) {
                        throw 'Original dimensions or task buttons not restored'
                    }
                }
            }
            if ($summary -ne $last) {
                $last = $summary
                $since = $timer.ElapsedMilliseconds
            } elseif ($timer.ElapsedMilliseconds - $since -ge 400) {
                return [pscustomobject]@{ Primary=$a; Secondary=$b; Summary=$summary }
            }
            $reason = 'Layout still changing'
        } catch {
            $last = ''
            $reason = $_.Exception.Message
        }
    } while ($timer.ElapsedMilliseconds -lt 3000)
    throw "${phase}: $reason. $summary"
}

$oldDpi = [DynamicTrayProbe]::SetThreadDpiAwarenessContext([IntPtr](-4))
if ($oldDpi -eq [IntPtr]::Zero) { throw 'Cannot enable per-monitor DPI awareness' }
try {
    $screen = [System.Windows.Forms.Screen]::FromHandle([DynamicTrayProbe]::Find('Shell_SecondaryTrayWnd'))
    if ($screen.Primary) { throw 'A secondary monitor with a taskbar is required' }
    $initial = Wait-Layout 'baseline' $null $null
    Write-Host "Baseline (px): $($initial.Summary)"
    $previous = $initial.Secondary
    $forms = [Collections.Generic.List[DynamicTrayProbe]]::new()
    try {
        for ($i = 1; $i -le $MaxWindows; $i++) {
            $form = [DynamicTrayProbe]::new()
            $forms.Add($form)
            $form.Open($screen.WorkingArea, $i)
            $state = Wait-Layout 'load' $initial $previous
            Write-Verbose "Windows=$i $($state.Summary)"
            $previous = $state.Secondary
            if ((!$Both -or $state.Primary.Width -lt $initial.Primary.Width) -and
                $previous.Right -gt $initial.Secondary.Right -and
                $previous.Width -lt $initial.Secondary.Width -and
                $previous.Left -gt $initial.Secondary.Left) {
                Write-Host "Compressed ($i windows): $($state.Summary)"
                break
            }
        }
        if ($i -gt $MaxWindows) { throw "No secondary compression with $MaxWindows windows" }
    } finally {
        foreach ($form in $forms) { $form.Dispose() }
        [System.Windows.Forms.Application]::DoEvents()
    }
    $restored = Wait-Layout 'restore' $initial $null
    Write-Host "PASS: restored (px): $($restored.Summary)"
} finally {
    [void][DynamicTrayProbe]::SetThreadDpiAwarenessContext($oldDpi)
}
