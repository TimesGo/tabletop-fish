# 自动检查托盘设置、设置窗口、快捷键、启动失败提示、一键清理、全屏隐藏、重复打开和启动项隔离。
# 菜单命令直接发给托盘窗口，不弹菜单、不动鼠标。中途会有约 4 秒的全屏黑底窗口（不抢焦点）。
# 设置窗口的按钮编号见 src/platform/tray.rs 顶部。预览里的鼠标互动直接给预览控件发消息，不动真鼠标。
# 使用独立的设置文件。会读取真实桌面并发送 Ctrl+Alt+H，-Shot 会保存图片。
param([string]$Exe = "$PSScriptRoot\..\target\release\tabletop-fish.exe", [string]$Shot = "", [switch]$AllowDesktop)
$ErrorActionPreference = 'Stop'
if (-not $AllowDesktop) { throw '本检查会读取真实桌面。请先关闭敏感窗口，确认后传入 -AllowDesktop。' }
if ([version](Get-Item -LiteralPath $Exe).VersionInfo.ProductVersion -lt [version]'0.12.2') {
    throw '请先编译 0.12.2 或更新版本，旧版测试实例可能改动真实启动项。'
}
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
Add-Type -ReferencedAssemblies System.Windows.Forms, System.Drawing @'
using System; using System.Text; using System.Runtime.InteropServices;
public class QuietForm : System.Windows.Forms.Form { protected override bool ShowWithoutActivation { get { return true; } } }
public static class T {
  public struct R { public int L, T, Rr, B; }
  [StructLayout(LayoutKind.Sequential)] public struct Id { public int Size; public IntPtr Hwnd; public uint Uid; public Guid G; }
  public delegate bool EnumProc(IntPtr h, IntPtr l);
  [DllImport("user32.dll")] public static extern bool SetProcessDpiAwarenessContext(IntPtr v);
  [DllImport("user32.dll")] static extern bool EnumWindows(EnumProc p, IntPtr l);
  [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern int GetClassName(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
  [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern IntPtr FindWindowEx(IntPtr p, IntPtr a, string c, string t);
  [DllImport("user32.dll")] public static extern IntPtr SendMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
  [DllImport("user32.dll")] public static extern IntPtr GetDlgItem(IntPtr h, int id);
  [DllImport("user32.dll")] public static extern bool GetWindowDisplayAffinity(IntPtr h, out uint a);
  [DllImport("user32.dll")] public static extern void keybd_event(byte k, byte s, uint f, IntPtr e);
  [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr h, IntPtr dc, uint f);
  [DllImport("user32.dll")] public static extern bool RedrawWindow(IntPtr h, IntPtr r, IntPtr g, uint f);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll")] public static extern bool IsWindowEnabled(IntPtr h);
  [DllImport("user32.dll")] public static extern uint GetDpiForWindow(IntPtr h);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out R r);
  [DllImport("shell32.dll")] static extern int Shell_NotifyIconGetRect(ref Id id, out R r);
  public static IntPtr Window(uint pid, string cls, string title) {
    IntPtr h = IntPtr.Zero;
    while ((h = FindWindowEx(IntPtr.Zero, h, cls, title)) != IntPtr.Zero) {
      uint p; GetWindowThreadProcessId(h, out p); if (p == pid) return h;
    }
    return IntPtr.Zero;
  }
  public static IntPtr Find(uint pid) { IntPtr f = IntPtr.Zero; EnumWindows((h, l) => { uint p; GetWindowThreadProcessId(h, out p); var s = new StringBuilder(200); GetClassName(h, s, 200); if (p == pid && s.ToString().Contains("tray_icon")) f = h; return true; }, IntPtr.Zero); return f; }
  // 高缩放下设置窗口也很宽，不算在内
  public static uint Affinity(uint pid) { uint found = 999; EnumWindows((h, l) => { uint p; GetWindowThreadProcessId(h, out p); R r; var s = new StringBuilder(200); GetClassName(h, s, 200); if (p == pid && s.ToString() != "TabletopFishPanel" && IsWindowVisible(h) && GetWindowRect(h, out r) && r.Rr - r.L > 1000) GetWindowDisplayAffinity(h, out found); return true; }, IntPtr.Zero); return found; }
  public static int Overlays(uint pid) { int n = 0; EnumWindows((h, l) => { uint p; GetWindowThreadProcessId(h, out p); R r; if (p == pid && IsWindowVisible(h) && GetWindowRect(h, out r) && r.Rr - r.L > 1000) n++; return true; }, IntPtr.Zero); return n; }
  public static bool HasIcon(IntPtr h) { for (uint i = 0; i < 16; i++) { var id = new Id { Hwnd = h, Uid = i }; id.Size = Marshal.SizeOf(id); R r; if (Shell_NotifyIconGetRect(ref id, out r) == 0) return true; } return false; }
}
'@
[void][T]::SetProcessDpiAwarenessContext([IntPtr](-4))
$bad = 0
function Check($name, $ok, $detail) { if (-not $ok) { $script:bad++ }; '{0} {1}  {2}' -f $(if ($ok) { '[通过]' } else { '[失败]' }), $name, $detail }
function Pump($ms) { $w = [Diagnostics.Stopwatch]::StartNew(); while ($w.ElapsedMilliseconds -lt $ms) { [Windows.Forms.Application]::DoEvents(); Start-Sleep -Milliseconds 15 } }
function Until($ms, $test) { $w = [Diagnostics.Stopwatch]::StartNew(); while ($w.ElapsedMilliseconds -lt $ms) { if (& $test) { return $true }; Pump 50 }; return $false }
# 菜单命令编号从 1000 起按创建顺序分配
$Cmd = @{ Quit = 1000; Show = 1001; Fullscreen = 1002; Touch = 1003; Autostart = 1004; Mini = 1005; Big = 1008; AvoidText = 1009; Custom = 1010; Capture = 1011; Hotkey = 1012; About = 1013; Clean = 1014; Side = 1015; Top = 1016; Kohaku = 1017; Showa = 1020; Asagi = 1023; Panda = 1024; Minnow = 1029; Guppy = 1030; Cory = 1039; Adjust = 1040; Routine = 1053 }
function Click($name) { [void][T]::PostMessage($script:tray, 0x0111, [IntPtr]$Cmd[$name], [IntPtr]::Zero); Pump 400 }

# 设置每半秒写一次文件，稍等再比较
function Saved($want) { [void](Until 2000 { (Test-Path $cfg) -and ((Get-Content $cfg) -join '; ') -like $want }); $script:text = (Get-Content $cfg) -join '; '; $text -like $want }
function Key($code) { [void][T]::PostMessage($script:track, 0x0100, [IntPtr]$code, [IntPtr]::Zero); [void][T]::PostMessage($script:track, 0x0101, [IntPtr]$code, [IntPtr]::Zero); Pump 200 }
function Mouse($message, $x, $y, $down) { [void][T]::PostMessage($script:track, $message, [IntPtr]$down, [IntPtr](($y -shl 16) -bor $x)); Pump 60 }

function Panel($title) { [T]::Window($script:id, 'TabletopFishPanel', $title) }
function Press($panel, $id) { [void][T]::PostMessage([T]::GetDlgItem($panel, $id), 0x00F5, [IntPtr]::Zero, [IntPtr]::Zero); Pump 400 }
function Snap($panel, $name) {
    if (-not $Shot) { return }
    $q = New-Object T+R; [void][T]::GetWindowRect($panel, [ref]$q)
    $bmp = New-Object Drawing.Bitmap ($q.Rr - $q.L), ($q.B - $q.T); $g = [Drawing.Graphics]::FromImage($bmp)
    $dc = $g.GetHdc(); [void][T]::PrintWindow($panel, $dc, 2); $g.ReleaseHdc($dc); $g.Dispose(); $bmp.Save((Join-Path $Shot "$name.png"))
}
function Item($id) { [T]::GetDlgItem($script:size, $id) }
function Shown($id) { [T]::IsWindowVisible((Item $id)) }
# 按钮给读屏软件的名字带着状态，例如“鼠标互动，开”
function Name($id) { $s = New-Object Text.StringBuilder 200; [void][T]::GetWindowText((Item $id), $s, 200); $s.ToString() }
# 在预览控件里移动光标，坐标按控件大小的比例给
function Point($fx, $fy) {
    $q = New-Object T+R; [void][T]::GetWindowRect($script:stage, [ref]$q)
    $x = [int](($q.Rr - $q.L) * $fx); $y = [int](($q.B - $q.T) * $fy)
    [void][T]::PostMessage($script:stage, 0x0200, [IntPtr]::Zero, [IntPtr](($y -shl 16) -bor $x)); Pump 30
}
function Reads { @(Get-Content $log -Encoding UTF8 | Select-String '读屏').Count }

$dir = Join-Path ([IO.Path]::GetTempPath()) ([IO.Path]::GetRandomFileName())
$cfg = Join-Path $dir 'settings.txt'
$log = [IO.Path]::GetTempFileName()
$oldLog = $env:RUST_LOG
$form = $null
$env:RUST_LOG = 'tabletop_fish=debug,warn'
$launch = @{ FilePath = $Exe; ArgumentList = '--settings', "`"$cfg`""; PassThru = $true; WindowStyle = 'Hidden' }
$p = $null
try {
    $p = Start-Process @launch -RedirectStandardError $log
    $id = [uint32]$p.Id; [void]$p.Handle
    [void](Until 5000 { [T]::Overlays($id) -gt 0 })
    $tray = [T]::Find($id)
    Check '托盘图标已显示' ([T]::HasIcon($tray)) ''

    # 读屏要用户自己打开
    Pump 2500; Check '第一次打开不弹窗口，也不读取屏幕' ([T]::Window($script:id, 'TabletopFishPanel', [NullString]::Value) -eq [IntPtr]::Zero -and (Reads) -eq 0) "$(Reads) 次"
    Click 'AvoidText'
    Check '打开“避开文字”后保存决定' (Saved '*avoid_text = true; *welcomed = true*') $text
    Check '并开始读取屏幕' (Until 4000 { (Reads) -gt 0 }) "$(Reads) 次"
    Click 'Show'; Pump 500; $n = Reads; Pump 2500
    Check '隐藏后不再读取屏幕' ((Reads) -eq $n) "$n -> $(Reads) 次"
    Click 'Show'
    Check '默认截图时隐藏' ([T]::Affinity($id) -eq 0x11) ('0x{0:X}' -f [T]::Affinity($id))
    Click 'Capture'; Check '可以关闭' ([T]::Affinity($id) -eq 0 -and (Saved '*hide_in_capture = false*')) ''
    Click 'Capture'

    # 快捷键
    if (Get-Content $log -Encoding UTF8 | Select-String '已被占用') { '       快捷键被其他程序占用，跳过这项检查' }
    else {
        function Hot { foreach ($k in 0x11, 0x12, 0x48) { [T]::keybd_event($k, 0, 0, [IntPtr]::Zero) }; foreach ($k in 0x48, 0x12, 0x11) { [T]::keybd_event($k, 0, 2, [IntPtr]::Zero) }; Pump 500 }
        Hot; $a = [T]::Overlays($id); Hot; $b = [T]::Overlays($id)
        Check '快捷键收起和叫出' ($a -eq 0 -and $b -gt 0) "$a -> $b"
    }

    # 全屏隐藏
    $focus = [T]::GetForegroundWindow()
    $form = New-Object QuietForm -Property @{ FormBorderStyle = 'None'; StartPosition = 'Manual'; AutoScaleMode = 'None'; ShowInTaskbar = $false; TopMost = $true; BackColor = 'Black' }
    $form.Bounds = [Windows.Forms.Screen]::PrimaryScreen.Bounds
    # 每个屏幕的窗口数相同（鱼和接收点击的各一个），只有全屏的那个屏幕会隐藏
    $before = [T]::Overlays($id); $left = $before - $before / [Windows.Forms.Screen]::AllScreens.Count
    $form.Show(); $form.BringToFront()
    $hidden = Until 1500 { [T]::Overlays($id) -eq $left }
    Check '全屏窗口出现后隐藏' $hidden "可见窗口 $before -> $([T]::Overlays($id))"
    $p.Refresh(); $c = $p.TotalProcessorTime.TotalMilliseconds; Pump 2000; $p.Refresh()
    '       隐藏期间 CPU {0:N2}% 单核' -f (($p.TotalProcessorTime.TotalMilliseconds - $c) / 20)
    $form.Close(); $form = $null
    Check '全屏窗口关闭后恢复' (Until 3500 { [T]::Overlays($id) -eq $before }) ''

    # 托盘设置
    Click 'Show'; Check '取消“显示小鱼”后隐藏' ([T]::Overlays($id) -eq 0) ''
    $second = Start-Process @launch
    Check '重复打开时第二个自动退出' ($second.WaitForExit(3000) -and $second.ExitCode -eq 0) ''
    Check '并把隐藏的鱼叫出来' (Until 1500 { [T]::Overlays($id) -gt 0 }) ''
    Check '叫回小鱼时不会同时打开设置' ((Panel '设置小鱼') -eq [IntPtr]::Zero) ''
    Click 'Show'; Check '此时再点一次能隐藏（勾选状态已同步）' ([T]::Overlays($id) -eq 0) ''
    Click 'Show'; Check '再点一次又显示' ([T]::Overlays($id) -gt 0) ''
    Click 'Mini'; Click 'Touch'; Click 'Fullscreen'; Click 'AvoidText'
    Check '设置已保存' ((Saved 'length = 110; hide_in_fullscreen = false; shy = true; avoid_text = false; *') -and $text -like '*touch = false*') $text
    Click 'Big'; Click 'Fullscreen'; Click 'AvoidText'
    Check '再次修改也已保存' (Saved 'length = 250; hide_in_fullscreen = true; shy = true; avoid_text = true; *') $text
    # 占住设置的临时文件，解除后不再操作，检查自动重试保留最后一次修改。
    $tmp = [IO.Path]::ChangeExtension($cfg, 'tmp')
    $lock = [IO.File]::Open($tmp, 'CreateNew', 'Write', 'None')
    try {
        Click 'Mini'; Pump 700; Click 'Panda'; Pump 600
        Check '写入失败保留上一版设置' ((Get-Content $cfg -First 1) -eq 'length = 250') ''
    } finally { $lock.Dispose(); Remove-Item $tmp } # 程序不会动自定义路径旁的同名文件，占位的由这里删
    Check '解除占用后自动重试，保留最后一次更改' (Until 6500 { ((Get-Content $cfg) -join '; ') -like 'length = 110; *variety = panda*' }) ''
    Click 'Big'; Click 'Kohaku'
    Click 'Routine'; $a = Saved '*random = false*'; Click 'Routine'
    Check '菜单里开关“自动做小动作”' ($a -and (Saved '*random = true*')) $text

    Click 'Top'; $a = Saved '*view = top*'; Pump 1500; Click 'Side'
    Check '侧面和俯视可以来回切换' ($a -and (Saved '*view = side*') -and [T]::Overlays($id) -gt 0) $text

    Click 'Showa'; $a = Saved '*variety = showa*'; Click 'Asagi'; $b = Saved '*variety = asagi*'; Click 'Kohaku'
    Check '可以更换花色' ($a -and $b -and (Saved '*variety = kohaku*') -and -not $p.HasExited) $text
    Click 'Panda'; $a = Saved '*variety = panda*'; Click 'Minnow'; $b = Saved '*variety = minnow*'; Click 'Kohaku'
    Check '可以换成金鱼和原生鱼' ($a -and $b -and (Saved '*variety = kohaku*') -and -not $p.HasExited) $text
    Click 'Guppy'; $a = Saved '*variety = guppy*'; Click 'Cory'; $b = Saved '*variety = cory*'; Click 'Kohaku'
    Check '可以切换热带鱼组的首尾两种' ($a -and $b -and (Saved '*variety = kohaku*') -and -not $p.HasExited) $text

    Check '全程没有抢焦点' ([T]::GetForegroundWindow() -eq $focus) ''

    # 设置窗口（窗口打开时会拿到焦点，所以放在上一项之后）
    $second = Start-Process @launch
    Check '小鱼已显示时再次运行会打开设置' ($second.WaitForExit(3000) -and (Until 2000 { [T]::IsWindowVisible((Panel '设置小鱼')) })) ''
    [void][T]::PostMessage((Panel '设置小鱼'), 0x0010, [IntPtr]::Zero, [IntPtr]::Zero); Pump 200
    Click 'Adjust'
    $size = Panel '设置小鱼'
    $track = [T]::FindWindowEx($size, [IntPtr]::Zero, 'msctls_trackbar32', [NullString]::Value)
    function Position { [int][T]::SendMessage($script:track, 0x0400, [IntPtr]::Zero, [IntPtr]::Zero) }
    Check '“设置小鱼…”打开窗口，滑块停在当前大小' ([T]::IsWindowVisible($size) -and (Position) -eq 139) "$(Position)%"
    $r = New-Object T+R; [void][T]::GetWindowRect($size, [ref]$r)
    $area = [Windows.Forms.Screen]::FromHandle($size).WorkingArea
    Check '窗口完整落在屏幕内' ($r.L -ge $area.Left -and $r.T -ge $area.Top -and $r.Rr -le $area.Right -and $r.B -le $area.Bottom) "$($r.L),$($r.T) - $($r.Rr),$($r.B)"
    Key 0x24; Check '拖到最小' (Saved 'length = 72; *') $text
    Key 0x23; Check '拖到最大' (Saved 'length = 450; *') $text
    Key 0x25; Check '方向键微调' (Saved 'length = 448.2; *') $text
    $t = New-Object T+R; [void][T]::GetWindowRect($track, [ref]$t)
    $w = $t.Rr - $t.L; $y = [int](($t.B - $t.T) * 0.35); $x = $w - [int]($w * 0.06)
    Mouse 0x0201 $x $y 1
    foreach ($k in 0.8, 0.65, 0.5) { Mouse 0x0200 ([int]($w * $k)) $y 1 }
    Mouse 0x0202 ([int]($w * 0.5)) $y 0
    $now = Position
    Check '鼠标拖动滑块' ($now -gt 115 -and $now -lt 175 -and (Saved "length = $($now * 1.8); *")) "$now%，$text"
    # 拖动和按键之后滑块的样子，应当与整块重画一次完全相同。
    # 要看真实的屏幕：PrintWindow 会让窗口先重画，看不出残影。鱼先收起来，免得挡住。
    function Look {
        $q = New-Object T+R; [void][T]::GetWindowRect($script:track, [ref]$q)
        $b = New-Object Drawing.Bitmap ($q.Rr - $q.L), ($q.B - $q.T); $g = [Drawing.Graphics]::FromImage($b)
        $g.CopyFromScreen($q.L, $q.T, 0, 0, $b.Size); $g.Dispose()
        $s = New-Object Text.StringBuilder
        for ($y = 0; $y -lt $b.Height; $y += 3) { for ($x = 0; $x -lt $b.Width; $x += 3) { [void]$s.Append($b.GetPixel($x, $y).ToArgb()) } }
        if ($Shot) { $b.Save((Join-Path $Shot 'track.png')) }
        $b.Dispose(); $s.ToString()
    }
    function Clean { Pump 200; $a = Look; [void][T]::RedrawWindow($script:track, [IntPtr]::Zero, [IntPtr]::Zero, 0x101); Pump 100; $a -eq (Look) }
    Click 'Show'
    Mouse 0x0201 ([int]($w * 0.2)) $y 1
    foreach ($k in 3..9) { Mouse 0x0200 ([int]($w * $k / 10)) $y 1 }
    $a = Clean; Mouse 0x0202 ([int]($w * 0.9)) $y 0
    foreach ($k in 1..5) { Key 0x21 }
    $b = Clean; Click 'Show'
    Check '拖动和按键后没有残影' ($a -and $b) "拖动 $a，按键 $b"
    $stage = [T]::FindWindowEx($size, [IntPtr]::Zero, 'Static', '预览')
    $dpi = [T]::GetDpiForWindow($size)
    # 每段各自取整，合起来会多几个像素
    Check '窗口高度按 100% 缩放不超过 642' (($r.B - $r.T) -le [Math]::Ceiling(642 * $dpi / 96) + 3) "$($r.B - $r.T) 像素，$dpi DPI"
    # 截整个窗口，数预览区里与同一行水色不同的点
    function Face {
        $o = New-Object T+R; [void][T]::GetWindowRect($script:size, [ref]$o); $q = New-Object T+R; [void][T]::GetWindowRect($script:stage, [ref]$q)
        $b = New-Object Drawing.Bitmap ($o.Rr - $o.L), ($o.B - $o.T); $g = [Drawing.Graphics]::FromImage($b)
        $dc = $g.GetHdc(); [void][T]::PrintWindow($script:size, $dc, 2); $g.ReleaseHdc($dc); $g.Dispose()
        $w = $q.Rr - $q.L; $h = $q.B - $q.T; $left = $q.L - $o.L; $top = $q.T - $o.T; $n = 0; $s = New-Object Text.StringBuilder
        # 上面留给状态文字，下面留给提示
        for ($y = [int]($h * 0.2); $y -lt $h * 0.85; $y += 8) {
            $back = $b.GetPixel($left + 4, $top + $y)
            for ($x = 4; $x -lt $w - 4; $x += 8) {
                $c = $b.GetPixel($left + $x, $top + $y)
                if ([Math]::Abs($c.R - $back.R) + [Math]::Abs($c.B - $back.B) -gt 40) { $n++; [void]$s.Append("$x,$y;") }
            }
        }
        $b.Dispose(); @{ Area = $n * 64 / ($w * $h); Shape = $s.ToString() }
    }
    $a = Face; Pump 300; $b = Face
    Check '预览里有鱼，而且在动' ($a.Area -gt 0.02 -and $a.Shape -ne $b.Shape) ('占画面 {0:P1}' -f $a.Area)
    Press $size 312; $a = Saved '*variety = minnow*'; Press $size 307
    Check '点缩略图换鱼' ($a -and (Saved '*variety = panda*')) $text
    Press $size 205; $a = Saved '*view = top*'; Press $size 204
    Check '点按钮换视角' ($a -and (Saved '*view = side*')) $text

    # 五个标签
    Check '打开时在“外观”标签' ((Shown 204) -and -not (Shown 430) -and -not (Shown 450) -and -not (Shown 461) -and -not (Shown 500)) ''
    Check '找不到托盘图标时仍有菜单和退出入口' ((Shown 460) -and [T]::IsWindowEnabled((Item 460)) -and (Name 460) -like '更多*') (Name 460)
    Press $size 403
    Check '切到“桌面”标签' ((Shown 461) -and (Shown 462) -and @(207, 466, 467, 468, 469 | Where-Object { -not (Shown $_) }).Count -eq 0 -and -not (Shown 204)) ''
    Press $size 207; $a = Saved '*avoid_text = false*'; $b = (Name 207) -like '*关'; Press $size 207
    Check '“避开文字”开关有效' ($a -and $b -and (Saved '*avoid_text = true*') -and (Name 207) -like '*开') $text
    Press $size 466; $a = Saved '*hide_in_fullscreen = false*'; $b = (Name 466) -like '*关'; Click 'Fullscreen'
    Check '“全屏时自动隐藏”与菜单同步' ($a -and $b -and (Saved '*hide_in_fullscreen = true*') -and (Name 466) -like '*开') $text
    Press $size 467; $a = (Saved '*hide_in_capture = false*') -and [T]::Affinity($id) -eq 0; $b = (Name 467) -like '*关'; Click 'Capture'
    Check '“截图时隐藏”与菜单同步' ($a -and $b -and (Saved '*hide_in_capture = true*') -and (Name 467) -like '*开' -and [T]::Affinity($id) -eq 0x11) (Name 467)
    Check '隔离实例禁用开机启动' (-not [T]::IsWindowEnabled((Item 469))) ''
    Click 'Autostart'
    Check '托盘命令也不能启用开机启动' ((Name 469) -like '*关') (Name 469)
    Press $size 471; Press $size 481
    Check '靠下沿和不透明度生效' ((Name 471) -like '*已选*' -and (Name 481) -like '*已选*' -and (Saved '*roam = bottom; opacity = 75;*')) $text
    Press $size 470; Press $size 480
    Check '恢复自由游和不透明度' (Saved '*roam = free; opacity = 100;*') $text
    Press $size 404
    Check '切到“我的鱼”标签' ((Shown 500) -and (Shown 501) -and (Shown 502) -and (Shown 504) -and -not (Shown 461)) ''
    Press $size 503; $a = Saved '*day_cycle = true*'; Press $size 503
    Check '启用和关闭本地昼夜' ($a -and (Saved '*day_cycle = false*')) $text
    Press $size 401
    Check '切到“动作”标签' ((Shown 430) -and (Shown 446) -and -not (Shown 204) -and -not (Shown 500)) ''
    Check '预览区不随标签重建' ([T]::FindWindowEx($size, [IntPtr]::Zero, 'Static', '预览') -eq $stage -and (Shown 410) -and (Shown 411)) ''

    # 点播动作：按钮的名字随预览里的鱼变化
    [void][T]::PostMessage((Item 431), 0x00F5, [IntPtr]::Zero, [IntPtr]::Zero)
    Check '点动作格子，预览开始演示' (Until 600 { (Name 431) -like '*正在演示*' }) (Name 431)
    Press $size 424; $a = (Name 424) -like '*开'; Press $size 424
    Check '“循环演示”可以开关' ($a -and (Name 424) -like '*关') (Name 424)
    Press $size 425; $a = (Name 425) -like '停止随机*' -and -not [T]::IsWindowEnabled((Item 426)); Press $size 425
    Check '“随机播放”可以开关，播放时只有一个停止按钮能点' ($a -and (Name 425) -like '随机播放*') (Name 425)

    # 活跃度和动作池
    Press $size 420; $a = Saved '*random = false*'
    Check '关闭桌面自动动作时灰掉节奏和动作池，仍可点播' (-not [T]::IsWindowEnabled((Item 421)) -and -not [T]::IsWindowEnabled((Item 440)) -and [T]::IsWindowEnabled((Item 430))) ''
    Press $size 420
    Check '窗口里开关“自动做小动作”' ($a -and (Saved '*random = true*')) $text
    Press $size 421; $a = Saved '*pace = calm*'; Press $size 423; $b = Saved '*pace = lively*'; Press $size 422
    Check '三档活跃度' ($a -and $b -and (Saved '*pace = medium*')) $text
    Press $size 446; $a = Saved '*skip = doze'; Press $size 443; $b = Saved '*skip = flash,doze'
    Check '取消勾选的动作不参加随机播放' ($a -and $b -and (Name 446) -like '*否') $text
    Press $size 443; Press $size 446
    Press $size 425
    Check '随机预览立即演示已选动作' (@(430..436 | Where-Object { (Name $_) -like '*正在演示*' }).Count -eq 1) ''
    Press $size 425; [void][T]::PostMessage((Item 431), 0x00F5, [IntPtr]::Zero, [IntPtr]::Zero)
    $a = Until 600 { [T]::IsWindowEnabled((Item 426)) }; Press $size 426
    Check '可单独停止点播' ($a -and (Name 431) -notlike '*正在演示*' -and -not [T]::IsWindowEnabled((Item 426))) (Name 431)
    Press $size 425
    Check '重新勾选' (Saved '*skip = ') $text
    Snap $size 'actions'

    # 互动开关。总开关此时是关的
    Press $size 402
    Check '切到互动页时停止随机播放，关闭总开关时不自动试玩' ((Shown 450) -and -not (Shown 430) -and (Name 425) -like '随机播放*' -and (Name 411) -eq '仅在这里试玩') (Name 411)
    Press $size 411
    Check '仅在预览里试玩，桌面开关不变' ((Name 411) -like '停止试玩*' -and (Name 450) -like '*关' -and (Saved '*touch = false*')) (Name 411)
    Press $size 411
    Check '总开关关着时分项变灰' (-not [T]::IsWindowEnabled((Item 206)) -and -not [T]::IsWindowEnabled((Item 454)) -and -not [T]::IsWindowEnabled((Item 455))) ''
    Press $size 450
    Check '打开总开关' ((Saved '*touch = true*') -and [T]::IsWindowEnabled((Item 206)) -and $text -like '*shy = true*') $text
    Click 'Touch'; $a = Saved '*touch = false*'; $b = (Name 450) -like '*关'; Click 'Touch'
    Check '菜单与窗口的总开关同步' ($a -and $b -and (Saved '*touch = true*') -and (Name 450) -like '*开') $text
    foreach ($k in 206, 451, 452, 453, 454, 455) { Press $size $k }
    $a = Saved '*shy = false*grab = false*approach = false; nose = false; circle = false; stroke = false*'
    foreach ($k in 206, 451, 452, 453, 454, 455) { Press $size $k }
    Check '六个分项开关有效' ($a -and (Saved '*shy = true*grab = true*approach = true; nose = true; circle = true; stroke = true*')) $text

    # 两种预览模式
    foreach ($k in 1..40) { Point (0.3 + 0.01 * $k) 0.5 }
    $a = Face; Pump 300; $b = Face
    Check '逗一逗时移动光标，鱼照常在游' ($a.Area -gt 0.005 -and $a.Shape -ne $b.Shape -and -not $p.HasExited) ('占画面 {0:P1}' -f $a.Area)
    Snap $size 'touch'
    Press $size 410; $a = (Name 410) -like '*已选*'; Press $size 411
    Check '可以切换“转着看”和“逗一逗”' ($a -and (Name 411) -like '*已选*') ''
    Press $size 400
    Check '手动选过模式后换标签不改' ((Shown 204) -and (Name 411) -like '*已选*') (Name 411)
    Press $size 410
    Click 'Show'; $a = Face; Pump 300; $b = Face; Click 'Show'
    Check '鱼收起来时预览照常' ($a.Area -gt 0.02 -and $a.Shape -ne $b.Shape) ''
    Click 'Kohaku'
    Snap $size 'adjust'
    Press $size 200; Check '恢复默认' ((Position) -eq 100 -and (Saved 'length = 180; *')) $text
    Click 'Mini'; Check '选固定档位时滑块跟着动' ((Position) -eq 61) "$(Position)%"
    Press $size 2
    Check '× 关闭窗口，改动保留' (-not [T]::IsWindowVisible($size) -and (Saved 'length = 110; *')) $text
    Click 'Adjust'; $size = Panel '设置小鱼'; $track = [T]::FindWindowEx($size, [IntPtr]::Zero, 'msctls_trackbar32', [NullString]::Value)
    [void][T]::PostMessage($size, 0x0010, [IntPtr]::Zero, [IntPtr]::Zero); Pump 300
    # 图标的点击由系统转成 6002 号消息，这里直接发给托盘窗口
    [void][T]::PostMessage($tray, 6002, [IntPtr]::Zero, [IntPtr]0x0202); Pump 500; $size = Panel '设置小鱼'
    Check '左键点图标打开设置，不弹菜单' ([T]::IsWindowVisible($size) -and [T]::Window($script:id, '#32768', [NullString]::Value) -eq [IntPtr]::Zero) ''
    $track = [T]::FindWindowEx($size, [IntPtr]::Zero, 'msctls_trackbar32', [NullString]::Value)
    Key 0x1B; Check 'Esc 关闭' (-not [T]::IsWindowVisible($size)) ''
    Click 'Custom'; $size = Panel '设置小鱼'; Check '“自定义…”也能打开它' ([T]::IsWindowVisible($size)) ''
    [void][T]::PostMessage($size, 0x0010, [IntPtr]::Zero, [IntPtr]::Zero); Pump 200
    Check '关闭窗口后鱼还在' (-not [T]::IsWindowVisible($size) -and [T]::Overlays($id) -gt 0) ''
    # 反复开关设置窗口
    $p.Refresh(); $before = $p.PrivateMemorySize64; $opened = 0
    foreach ($k in 1..20) {
        Click 'Adjust'; $size = Panel '设置小鱼'; if ([T]::IsWindowVisible($size)) { $opened++ }
        [void][T]::PostMessage($size, 0x0010, [IntPtr]::Zero, [IntPtr]::Zero); Pump 200
    }
    Pump 2000; $p.Refresh(); $grew = ($p.PrivateMemorySize64 - $before) / 1MB
    Check '连续开关设置窗口 20 次，专用内存增加不到 10 MB' ($opened -eq 20 -and $grew -lt 10) ('打开 {0} 次，增加 {1:N1} MB' -f $opened, $grew)

    Click 'About'; $about = Panel '桌面鱼宠'; Check '关于与隐私' ([T]::IsWindowVisible($about)) ''
    Snap $about 'about'; Press $about 2
    Click 'Adjust'; $track = [T]::FindWindowEx((Panel '设置小鱼'), [IntPtr]::Zero, 'msctls_trackbar32', [NullString]::Value); Key 0x23
    Click 'Quit'
    $done = $p.WaitForExit(4000)
    Check '“退出”后正常结束' ($done -and $p.ExitCode -eq 0) $(if ($done) { "代码 $($p.ExitCode)" } else { '仍在运行' })
    Check '退出前的最后一次调节也保存了' (Saved 'length = 450; *') $text
    Check '图标已移除' (-not [T]::HasIcon($tray)) ''
    Get-Content $log -Encoding UTF8 | Select-String 'WARN|ERROR'

    # 一键清理
    $p = Start-Process @launch -RedirectStandardError $log; [void]$p.Handle; $id = [uint32]$p.Id
    [void](Until 5000 { [T]::Overlays($id) -gt 0 }); $tray = [T]::Find($id)
    Click 'Clean'; $clean = Panel '清除全部设置和收藏？'; Snap $clean 'clean'
    Press $clean 2; Check '取消后什么都没发生' (-not $p.HasExited -and (Test-Path $cfg)) ''
    Click 'Clean'; Press (Panel '清除全部设置和收藏？') 203
    Check '确认后删除设置并退出' ($p.WaitForExit(4000) -and $p.ExitCode -eq 0 -and -not (Test-Path $cfg)) ''

    # 启动失败
    $p = Start-Process $Exe -ArgumentList '--fail', '--settings', "`"$cfg`"" -PassThru -WindowStyle Hidden; [void]$p.Handle
    $id = [uint32]$p.Id
    $box = [IntPtr]::Zero
    [void](Until 5000 { $script:box = [T]::Window($script:id, '#32770', '桌面鱼宠'); $script:box -ne [IntPtr]::Zero })
    Check '启动失败时有提示' ($box -ne [IntPtr]::Zero) ''
    if ($box -ne [IntPtr]::Zero) { [void][T]::PostMessage($box, 0x0010, [IntPtr]::Zero, [IntPtr]::Zero) }
    Check '关闭提示后退出' ($p.WaitForExit(4000) -and $p.ExitCode -eq 1) ''
} finally {
    if ($form) { $form.Close() }
    $env:RUST_LOG = $oldLog
    if ($p -and -not $p.HasExited) { $p.Kill(); $p.WaitForExit() }
    Remove-Item -LiteralPath $log -ErrorAction SilentlyContinue
    if (Test-Path $cfg) { Remove-Item $cfg }
    if (Test-Path $dir) { Remove-Item $dir }
}
if ($bad) { "$bad 项失败"; exit 1 }
