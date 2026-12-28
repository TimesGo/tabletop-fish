# 从 Cargo 的构建结果取得本次 EXE 和依赖，独立暂存，不碰解压后的同名目录。
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
Push-Location -LiteralPath $root
$temp = $null
try {
    $target = 'x86_64-pc-windows-msvc'
    $cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { "$env:USERPROFILE\.cargo" }
    $flags = @('-C', 'target-feature=+crt-static',
        "--remap-path-prefix=$env:USERPROFILE=~", "--remap-path-prefix=$cargoHome=cargo", "--remap-path-prefix=$root=tabletop-fish")
    $old = $env:CARGO_ENCODED_RUSTFLAGS
    $encoding = [Console]::OutputEncoding
    try {
        $env:CARGO_ENCODED_RUSTFLAGS = $flags -join [char]0x1f
        [Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
        $artifacts = cargo build --release --locked --target $target --target-dir target\package --message-format=json-render-diagnostics |
            ForEach-Object { $_ | ConvertFrom-Json } | Where-Object { $_.reason -eq 'compiler-artifact' }
        if ($LASTEXITCODE) { throw '编译失败' }
    } finally {
        [Console]::OutputEncoding = $encoding
        $env:CARGO_ENCODED_RUSTFLAGS = $old
    }
    $exe = ($artifacts | Where-Object { $_.target.name -eq 'tabletop-fish' -and $_.executable }).executable
    if ($exe -ne (Join-Path $root "target\package\$target\release\tabletop-fish.exe")) { throw '未找到本次 x64 构建产物' }
    $version = (Get-Item -LiteralPath $exe).VersionInfo.ProductVersion
    if ($version -notmatch '^\d+\.\d+\.\d+$' -or (Get-Content Cargo.toml) -notcontains "version = ""$version""") { throw '程序版本与 Cargo.toml 不符' }
    $bytes = [IO.File]::ReadAllBytes($exe)
    if ([BitConverter]::ToUInt16($bytes, [BitConverter]::ToInt32($bytes, 60) + 4) -ne 0x8664) { throw '程序不是 x64' }
    $latin = [Text.Encoding]::GetEncoding(28591)
    $text = $latin.GetString($bytes)
    $paths = @($env:USERPROFILE, $root, $cargoHome, 'vcruntime140.dll')
    if ($env:USERNAME.Length -ge 5) { $paths += $env:USERNAME }
    foreach ($path in $paths) {
        foreach ($value in $path, $path.Replace('\', '/')) {
            foreach ($enc in [Text.Encoding]::UTF8, [Text.Encoding]::Unicode) {
                if ($text.IndexOf($latin.GetString($enc.GetBytes($value)), [StringComparison]::OrdinalIgnoreCase) -ge 0) {
                    throw '程序中检测到本机路径、用户名或动态运行库'
                }
            }
        }
    }

    $name = "TabletopFish-$version-windows-x64"
    $dist = [IO.Directory]::CreateDirectory((Join-Path $root 'dist')).FullName
    $temp = (New-Item -ItemType Directory -Path (Join-Path $dist ([IO.Path]::GetRandomFileName()))).FullName
    $stage = (New-Item -ItemType Directory -Path (Join-Path $temp $name)).FullName
    Copy-Item -LiteralPath $exe, 'docs\使用说明.txt', 'LICENSE' -Destination $stage
    $manifests = $artifacts.manifest_path | Sort-Object -Unique | Where-Object { $_ -ne (Join-Path $root 'Cargo.toml') }
    & "$PSScriptRoot\licenses.ps1" -Manifests $manifests -OutputFile (Join-Path $stage 'THIRD-PARTY-LICENSES.txt')

    Add-Type -AssemblyName System.IO.Compression, System.IO.Compression.FileSystem
    $zip = Join-Path $temp "$name.zip"
    $archive = [IO.Compression.ZipFile]::Open($zip, 'Create', [Text.Encoding]::UTF8)
    try {
        foreach ($item in Get-ChildItem -LiteralPath $stage) {
            [void][IO.Compression.ZipFileExtensions]::CreateEntryFromFile($archive, $item.FullName, "$name/$($item.Name)")
        }
    } finally { $archive.Dispose() }
    $archive = [IO.Compression.ZipFile]::OpenRead($zip)
    try {
        foreach ($item in Get-ChildItem -LiteralPath $stage) {
            $entry = $archive.GetEntry("$name/$($item.Name)")
            if (!$entry -or !$entry.Length -or $entry.Length -ne $item.Length) { throw "压缩包校验失败 $($item.Name)" }
        }
    } finally { $archive.Dispose() }
    $hash = (Get-FileHash -LiteralPath $zip -Algorithm SHA256).Hash.ToLowerInvariant()
    "$hash  $name.zip" | Set-Content -LiteralPath (Join-Path $temp "$name.zip.sha256") -Encoding ascii
    foreach ($file in "$name.zip", "$name.zip.sha256") {
        [IO.File]::Copy((Join-Path $temp $file), (Join-Path $dist $file), $true)
    }
    Join-Path $dist "$name.zip"
    "SHA256 $hash"
} finally {
    Pop-Location
    if ($temp -and (Split-Path $temp -Parent) -eq $dist) { Remove-Item -LiteralPath $temp -Recurse -Force }
}
