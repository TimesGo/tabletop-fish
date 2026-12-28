# 保留本次构建所有依赖（包括构建工具）的许可、版权和附加声明原文。
param([Parameter(Mandatory)][string[]]$Manifests, [Parameter(Mandatory)][string]$OutputFile)
$ErrorActionPreference = 'Stop'
$notices = [Text.StringBuilder]::new("Tabletop Fish - third-party licenses (including build tools)")
foreach ($manifest in $Manifests) {
    $dir = Split-Path $manifest
    $crate = Split-Path $dir -Leaf
    $spec = Get-Content -LiteralPath $manifest -Raw -Encoding UTF8
    $license = [regex]::Match($spec, '(?m)^license = "([^"]+)"').Groups[1].Value
    if (!$license) { throw "请人工核对许可 $crate" }
    [void]$notices.AppendLine().AppendLine().AppendLine("===== $crate ($license) =====")
    $files = [IO.Directory]::EnumerateFiles($dir, '*', 'AllDirectories') |
        Where-Object { [IO.Path]::GetFileName($_) -match '^(licen[sc]e|copying|notices?|copyright)([-._]|$)' } |
        Sort-Object
    if ($crate -eq 'profiling-1.0.18' -and $license -eq 'MIT OR Apache-2.0') {
        # 该 crate 未打包许可证文件，选用 Apache 2.0，沿用 winit 随附的全文。
        [void]$notices.AppendLine('Apache-2.0 selected. See the Apache License in the winit section.')
        continue
    }
    if (!$files) { throw "缺少许可文本 $crate" }
    foreach ($file in $files) {
        $body = [IO.File]::ReadAllText($file)
        if ([string]::IsNullOrWhiteSpace($body)) { throw "空许可文本 $crate" }
        [void]$notices.AppendLine($file.Substring($dir.Length + 1)).AppendLine($body)
    }
}
if (!$notices.ToString().Contains('===== winit-') -or !$notices.ToString().Contains('Version 2.0, January 2004')) {
    throw '缺少 winit 或 Apache 2.0 许可文本'
}
[IO.File]::WriteAllText($OutputFile, $notices.ToString(), [Text.Encoding]::UTF8)
"已收集 $($Manifests.Count) 个构建依赖的许可"
