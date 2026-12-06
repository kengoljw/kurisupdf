﻿# kurisupdf 打包脚本（绿色软件）
#
# 产出：dist/KURISUpdf/
#   kurisupdf.exe + pdfium.dll + fonts/ + annot_defaults.conf(可选)
#
# 用法： powershell -ExecutionPolicy Bypass -File scripts/package.ps1

$ErrorActionPreference = 'Continue'
$root = Split-Path -Parent $PSScriptRoot
$dist = Join-Path $root 'dist\KURISUpdf'
$exe = Join-Path $root 'target\release\kurisupdf.exe'

Write-Host '[0/5] 发布前自验收'
cmd /c "powershell -NoProfile -ExecutionPolicy Bypass -File `"$PSScriptRoot\selftest.ps1`" 2>&1" | Select-Object -Last 3
if ($LASTEXITCODE -ne 0) {
    Write-Host '自验收未通过，停止打包'
    exit 1
}

Write-Host '[1/5] release 构建'
cmd /c "cargo build --release --manifest-path `"$root\Cargo.toml`" 2>&1" | Select-Object -Last 2
if (-not (Test-Path $exe)) { Write-Host '构建失败：找不到 exe'; exit 1 }

Write-Host '[2/5] 准备目录'
if (Test-Path $dist) { Remove-Item $dist -Recurse -Force }
New-Item -ItemType Directory -Path $dist | Out-Null

Write-Host '[3/5] 拷贝程序与依赖'
Copy-Item $exe (Join-Path $dist 'kurisupdf.exe')
# 图标也单独放一份：做快捷方式 / 固定到任务栏时可以手动指定
$ico = Join-Path $root 'assets\icon.ico'
if (Test-Path $ico) { Copy-Item $ico (Join-Path $dist 'kurisupdf.ico') }
$dll = Join-Path $root 'lib\bin\pdfium.dll'
if (Test-Path $dll) {
    Copy-Item $dll (Join-Path $dist 'pdfium.dll')
    Write-Host '   已包含 pdfium.dll'
} else {
    Write-Host '   警告：lib\bin\pdfium.dll 不存在，打包后将无法渲染（README 有下载命令）'
}
$fonts = Join-Path $root 'fonts'
if (Test-Path $fonts) {
    Copy-Item $fonts (Join-Path $dist 'fonts') -Recurse
    Write-Host '   已包含 fonts/'
}

# 许可与第三方声明：BSD-3（PDFium）与 OFL（Noto）都要求随二进制附带
foreach ($f in @('LICENSE', 'NOTICE', 'THIRD-PARTY-NOTICES.md')) {
    $src2 = Join-Path $root $f
    if (Test-Path $src2) { Copy-Item $src2 (Join-Path $dist $f) }
}
Write-Host '   已包含 LICENSE / NOTICE / THIRD-PARTY-NOTICES.md'

Write-Host '[4/5] 自验收（截图 + 系统边界）'
$shot = Join-Path $dist 'selftest.png'
$env:KURISU_SNAPSHOT = $shot
$pdf = Join-Path $root 'test_bookmarks.pdf'
if (Test-Path $pdf) {
    # 屏幕外截图、自己退出：打包过程不弹窗口
    $p = Start-Process -FilePath (Join-Path $dist 'kurisupdf.exe') -ArgumentList @($pdf) -PassThru -Wait
    if (Test-Path $shot) {
        Write-Host ("   截图 OK（{0} 字节）" -f (Get-Item $shot).Length)
        Remove-Item $shot -Force
    } else {
        Write-Host '   打包后的程序没有生成截图，停止打包（先手动跑一遍 dist\KURISUpdf\kurisupdf.exe）'
        exit 1
    }
}
Remove-Item Env:KURISU_SNAPSHOT -ErrorAction SilentlyContinue

Write-Host '[5/5] 生成 zip'
$zip = Join-Path $root 'dist\KURISUpdf-win-x64.zip'
if (Test-Path $zip) { Remove-Item $zip -Force }
Compress-Archive -Path (Join-Path $dist '*') -DestinationPath $zip
$size = [math]::Round((Get-Item $zip).Length / 1MB, 1)
Write-Host ("完成：{0}（{1} MB）" -f $zip, $size)
