# 自动检查覆盖窗口：透明、置顶、鼠标穿透、不抢焦点、不被当成全屏应用，以及资源占用。
# 会在主屏中央显示一块纯色底板约 20 秒，会读取底板范围内的像素，-Shot 也会保存遮挡它的其他窗口内容。
param(
    [string]$Exe = "$PSScriptRoot\..\target\release\tabletop-fish.exe",
    [string]$Shot = "",
    [int]$Sample = 12,
    [switch]$AllowDesktop
)
$ErrorActionPreference = 'Stop'
if (-not $AllowDesktop) { throw '本检查会读取真实桌面。请先关闭敏感窗口，确认后传入 -AllowDesktop。' }
if ([version](Get-Item -LiteralPath $Exe).VersionInfo.ProductVersion -lt [version]'0.12.2') {
    throw '请先编译 0.12.2 或更新版本，旧版测试实例可能改动真实启动项。'
}
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
Add-Type @'
using System; using System.Text; using System.Collections.Generic; using System.Runtime.InteropServices;
public static class N {
  public struct P { public int X, Y; } public struct R { public int L, T, Rr, B; }
  public delegate bool EnumProc(IntPtr h, IntPtr l);
  [DllImport("user32.dll")] public static extern bool SetProcessDpiAwarenessContext(IntPtr v);
  [DllImport("user32.dll")] public static extern IntPtr WindowFromPoint(P p);
  [DllImport("user32.dll")] public static extern IntPtr GetAncestor(IntPtr h, uint f);
  [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
  [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc p, IntPtr l);
  [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out R r);
  [DllImport("user32.dll", EntryPoint="GetWindowLongPtrW")] public static extern IntPtr GetWindowLongPtr(IntPtr h, int i);
  [DllImport("shell32.dll")] public static extern int SHQueryUserNotificationState(out int s);
  public static List<IntPtr> Of(uint pid) { var a = new List<IntPtr>(); EnumWindows((h, l) => { uint p; GetWindowThreadProcessId(h, out p); if (p == pid && IsWindowVisible(h)) a.Add(h); return true; }, IntPtr.Zero); return a; }
}
'@
[void][N]::SetProcessDpiAwarenessContext([IntPtr](-4))
$script:bad = 0
function Check($name, $ok, $detail) {
    if (-not $ok) { $script:bad++ }
    '{0} {1}  {2}' -f $(if ($ok) { '[通过]' } else { '[失败]' }), $name, $detail
}
function Pump($ms) { $w = [Diagnostics.Stopwatch]::StartNew(); while ($w.ElapsedMilliseconds -lt $ms) { [Windows.Forms.Application]::DoEvents(); Start-Sleep -Milliseconds 15 } }

$b = [Windows.Forms.Screen]::PrimaryScreen.Bounds
$form = New-Object Windows.Forms.Form -Property @{ FormBorderStyle = 'None'; StartPosition = 'Manual'; AutoScaleMode = 'None'; TopMost = $true; ShowInTaskbar = $false; BackColor = [Drawing.Color]::FromArgb(0, 0, 255) }
$form.SetBounds($b.X + $b.Width / 2 - 450, $b.Y + $b.Height / 2 - 450, 900, 900)
$proc = $null
try {
    $form.Show(); $form.Activate(); Pump 500
    $focus = [N]::GetForegroundWindow()
    $state0 = 0; [void][N]::SHQueryUserNotificationState([ref]$state0)
    $err = [IO.Path]::GetTempFileName()
    $cfg = [IO.Path]::GetTempFileName()
    Set-Content $cfg 'welcomed = true', 'hide_in_capture = false', 'hotkey = false'
    $proc = Start-Process $Exe -ArgumentList '--hold', '--settings', "`"$cfg`"", '--seconds', "$($Sample + 8)" -PassThru -RedirectStandardError $err -WindowStyle Hidden
    [void]$proc.Handle
    Pump 3000
    if ($proc.HasExited) { Get-Content $err -Encoding UTF8; throw "程序提前退出，代码 $($proc.ExitCode)" }

    $wins = [N]::Of([uint32]$proc.Id) | Where-Object { $r = New-Object N+R; [void][N]::GetWindowRect($_, [ref]$r); ($r.Rr - $r.L) -gt 400 }
    Check '每块屏幕一个窗口' (@($wins).Count -eq [Windows.Forms.Screen]::AllScreens.Count) "$(@($wins).Count) 个"
    $r = New-Object N+R; [void][N]::GetWindowRect(@($wins)[0], [ref]$r)
    $ex = [int64][N]::GetWindowLongPtr(@($wins)[0], -20)
    Check '扩展样式' (($ex -band 0x080800A8) -eq 0x080800A8) ('0x{0:X}，区域 {1},{2} - {3},{4}' -f $ex, $r.L, $r.T, $r.Rr, $r.B)

    $shotBmp = New-Object Drawing.Bitmap 900, 900
    $g = [Drawing.Graphics]::FromImage($shotBmp)
    $g.CopyFromScreen($form.Left, $form.Top, 0, 0, $shotBmp.Size); $g.Dispose()
    $edge = $shotBmp.GetPixel(20, 20); $mid = $shotBmp.GetPixel(450, 450)
    Check '空白处完全透明' ($edge.R -eq 0 -and $edge.G -eq 0 -and $edge.B -eq 255) "$edge"
    Check '鱼身盖在置顶底板之上且明亮' ($mid.R -gt 190 -and $mid.G -gt 190) "$mid"
    if ($Shot) { $shotBmp.Save($Shot) }

    $p = New-Object N+P; $p.X = $form.Left + 450; $p.Y = $form.Top + 450
    $hit = [N]::GetAncestor([N]::WindowFromPoint($p), 2)
    Check '物体正中鼠标穿透' ($hit -eq $form.Handle) "命中 $hit，底板 $($form.Handle)"
    Check '没有抢走焦点' ([N]::GetForegroundWindow() -eq $focus) ''
    $state = 0; [void][N]::SHQueryUserNotificationState([ref]$state)
    Check '不影响系统全屏状态' ($state -eq $state0) "$state0 -> $state"

    $proc.Refresh(); $c0 = $proc.TotalProcessorTime.TotalMilliseconds
    $gpu = @(); $w = [Diagnostics.Stopwatch]::StartNew()
    while ($w.Elapsed.TotalSeconds -lt $Sample - 2) {
        try {
            $s = (Get-Counter "\GPU Engine(pid_$($proc.Id)_*engtype_3D)\Utilization Percentage" -ErrorAction Stop).CounterSamples
            $gpu += ($s | Measure-Object CookedValue -Sum).Sum
        } catch { Pump 500 }
        [Windows.Forms.Application]::DoEvents()
    }
    $proc.Refresh()
    if ($proc.HasExited) { throw '采样期间程序退出' }
    $cpu = ($proc.TotalProcessorTime.TotalMilliseconds - $c0) / $w.ElapsedMilliseconds * 100
    $gpuText = if ($gpu.Count) { '{0:N2}%（{1} 次采样）' -f ($gpu | Measure-Object -Average).Average, $gpu.Count } else { '未取到' }
    'CPU {0:N2}% 单核（整机 {1:N2}%）；GPU 3D {2}；工作集 {3:N0} MB；专用内存 {4:N0} MB' -f $cpu, ($cpu / [Environment]::ProcessorCount), $gpuText, ($proc.WorkingSet64 / 1MB), ($proc.PrivateMemorySize64 / 1MB)
    [void]$proc.WaitForExit(12000)
    Check '正常退出' ($proc.HasExited -and $proc.ExitCode -eq 0) "代码 $($proc.ExitCode)"
    Get-Content $err -Encoding UTF8

    # 再开一次，这次要求截图里没有它
    Set-Content $cfg 'welcomed = true', 'hide_in_capture = true', 'hotkey = false'
    $proc = Start-Process $Exe -ArgumentList '--hold', '--settings', "`"$cfg`"", '--seconds', '4' -PassThru -WindowStyle Hidden
    [void]$proc.Handle
    Pump 2500
    $g = [Drawing.Graphics]::FromImage($shotBmp)
    $g.CopyFromScreen($form.Left, $form.Top, 0, 0, $shotBmp.Size); $g.Dispose()
    $mid = $shotBmp.GetPixel(450, 450)
    Check '开启“截图时隐藏”后截不到鱼' ($mid.R -eq 0 -and $mid.G -eq 0 -and $mid.B -eq 255 -and -not $proc.HasExited) "$mid"
    [void]$proc.WaitForExit(6000)
} finally {
    if ($proc -and -not $proc.HasExited) { $proc.Kill(); $proc.WaitForExit() }
    if ($err) { Remove-Item -LiteralPath $err -ErrorAction SilentlyContinue }
    $form.Close()
    if ($cfg -and (Test-Path $cfg)) { Remove-Item $cfg }
}
if ($script:bad) { "$($script:bad) 项失败"; exit 1 }
