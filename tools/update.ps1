# 开发时更新程序：鱼开着就先正常退出，编译完再重新打开；原本没开就只编译。
# 编译失败时也会把原来的版本重新打开。
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
$exe = Join-Path $root 'target\release\tabletop-fish.exe'
Add-Type @'
using System; using System.Text; using System.Runtime.InteropServices;
public static class U {
  delegate bool EnumProc(IntPtr h, IntPtr l);
  [DllImport("user32.dll")] static extern bool EnumWindows(EnumProc p, IntPtr l);
  [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern int GetClassName(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll")] static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
  // 相当于点托盘菜单里的“退出”（命令编号 1000）
  public static void Quit(uint pid) { EnumWindows((h, l) => { uint p; GetWindowThreadProcessId(h, out p); if (p == pid) { var s = new StringBuilder(200); GetClassName(h, s, 200); if (s.ToString().Contains("tray_icon")) PostMessage(h, 0x0111, (IntPtr)1000, IntPtr.Zero); } return true; }, IntPtr.Zero); }
}
'@
# 只管这个位置的程序，不碰从别处打开的
$running = @(Get-Process tabletop-fish -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $exe })
foreach ($p in $running) {
    [U]::Quit([uint32]$p.Id)
    if ($p.WaitForExit(5000)) { '鱼已正常退出' }
    else { $p.Kill(); [void]$p.WaitForExit(3000); '鱼没有响应，已强制关闭' }
}
Push-Location $root
try {
    cargo build --release --locked
    if ($LASTEXITCODE) { throw '编译失败' }
} finally {
    Pop-Location
    # 交给资源管理器打开，不受当前命令行窗口影响
    if ($running) { explorer.exe $exe; '鱼已重新打开' }
}
$exe
