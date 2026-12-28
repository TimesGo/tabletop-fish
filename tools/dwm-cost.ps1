# 对比鱼运行前后系统合成器（DWM）与本程序的占用。每组约 10 秒，顺序执行以免互相干扰。
param([string]$Exe = "$PSScriptRoot\..\target\release\tabletop-fish.exe", [int]$Samples = 8)
$ErrorActionPreference = 'Stop'
if ([version](Get-Item -LiteralPath $Exe).VersionInfo.ProductVersion -lt [version]'0.12.2') {
    throw '请先编译 0.12.2 或更新版本，旧版测试实例可能改动真实启动项。'
}
$dwm = (Get-Process dwm | Sort-Object Id | Select-Object -First 1).Id
function Gpu($id) {
    try { ((Get-Counter "\GPU Engine(pid_$($id)_*engtype_3D)\Utilization Percentage" -SampleInterval 1 -MaxSamples $Samples).CounterSamples |
        Group-Object Timestamp | ForEach-Object { ($_.Group | Measure-Object CookedValue -Sum).Sum } | Measure-Object -Average).Average } catch { [double]::NaN }
}
foreach ($c in @(@('不运行', $null), @('60 帧', 60), @('30 帧', 30), @('不运行（复测）', $null))) {
    $p = $null
    $cfg = $null
    try {
        if ($c[1]) {
            $cfg = [IO.Path]::GetTempFileName()
            Set-Content $cfg "hotkey = false"
            $p = Start-Process $Exe -ArgumentList '--settings', "`"$cfg`"", '--fps', $c[1], '--seconds', '40' -PassThru -WindowStyle Hidden
            [void]$p.Handle; Start-Sleep 2; $p.Refresh(); $t = $p.TotalProcessorTime.TotalMilliseconds
        }
        $w = [Diagnostics.Stopwatch]::StartNew(); $g = Gpu $dwm
        $line = '{0}：DWM 的 GPU 3D {1:N2}%' -f $c[0], $g
        if ($p) {
            $p.Refresh(); if ($p.HasExited) { throw '程序提前退出' }
            $line += '；本程序 CPU {0:N1}% 单核，工作集 {1:N0} MB，专用内存 {2:N0} MB' -f (($p.TotalProcessorTime.TotalMilliseconds - $t) / $w.ElapsedMilliseconds * 100), ($p.WorkingSet64 / 1MB), ($p.PrivateMemorySize64 / 1MB)
        }
        $line
    } finally {
        if ($p -and -not $p.HasExited) { $p.Kill(); $p.WaitForExit() }
        if ($cfg) { Remove-Item -LiteralPath $cfg }
    }
}
