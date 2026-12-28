# P-P4 性能基线门禁：跑 KURISU_BENCH 测帧，解析 BENCH 行，对比阈值。
# 用法： powershell -ExecutionPolicy Bypass -File scripts/bench_gate.ps1 [-Pdf <path>] [-MaxAvgMs <f>] [-MaxMaxMs <f>]
# 退出码 0 = 通过；非 0 = 超阈值或 bench 未产出数据。
param(
    [string]$Pdf = "test_bookmarks.pdf",
    [double]$MaxAvgMs = 20.0,
    [double]$MaxMaxMs = 100.0
)
$ErrorActionPreference = 'Continue'
$root = Split-Path -Parent $PSScriptRoot
$exe = Join-Path $root 'target\debug\kurisupdf.exe'
$pdfPath = Join-Path $root $Pdf
if (-not (Test-Path $pdfPath)) { $pdfPath = $Pdf }
if (-not (Test-Path $exe)) { Write-Host "构建产物缺失：$exe"; exit 2 }
if (-not (Test-Path $pdfPath)) { Write-Host "测试 PDF 不存在：$pdfPath"; exit 2 }

$env:KURISU_BENCH = '1'
$env:KURISU_NO_RESTORE = '1'
$env:KURISU_SNAPSHOT_ONSCREEN = '1'
$errFile = Join-Path $env:TEMP "kurisu_bench_$PID.err"
$outFile = Join-Path $env:TEMP "kurisu_bench_$PID.out"
try {
    $p = Start-Process -FilePath $exe -ArgumentList $pdfPath `
        -PassThru -Wait -NoNewWindow `
        -RedirectStandardError $errFile -RedirectStandardOutput $outFile
} finally {
    Remove-Item Env:KURISU_BENCH -ErrorAction SilentlyContinue
    Remove-Item Env:KURISU_NO_RESTORE -ErrorAction SilentlyContinue
    Remove-Item Env:KURISU_SNAPSHOT_ONSCREEN -ErrorAction SilentlyContinue
}

$benchLines = Get-Content $errFile -ErrorAction SilentlyContinue | Select-String 'BENCH:'
Remove-Item $errFile, $outFile -ErrorAction SilentlyContinue
if (-not $benchLines) { Write-Host 'FAIL: bench 未产出 BENCH 行（GUI 可能起不来）'; exit 3 }

# 取最后一行（frames 最大、统计最稳）
$last = $benchLines[-1].Line
if ($last -notmatch 'avg_ms=([\d.]+)\s+max_ms=([\d.]+)') {
    Write-Host "FAIL: 无法解析 BENCH 行：$last"; exit 3
}
$avg = [double]$Matches[1]
$max = [double]$Matches[2]
Write-Host ("BENCH {0}: avg={1}ms max={2}ms (阈值 avg<={3} max<={4})" -f $pdfPath, $avg, $max, $MaxAvgMs, $MaxMaxMs)

$fail = @()
if ($avg -gt $MaxAvgMs) { $fail += "avg_ms $avg > $MaxAvgMs" }
if ($max -gt $MaxMaxMs) { $fail += "max_ms $max > $MaxMaxMs" }
if ($fail.Count -gt 0) {
    Write-Host ('FAIL: ' + ($fail -join '; '))
    exit 1
}
Write-Host 'PASS'
exit 0
