# kurisupdf 自验收：构建、单测、系统边界自检、外部独立核对剪贴板/截图。
# 用法： powershell -ExecutionPolicy Bypass -File scripts/selftest.ps1（退出码 0 = 通过）

$ErrorActionPreference = 'Continue'
$root = Split-Path -Parent $PSScriptRoot
$exe = Join-Path $root 'target\debug\kurisupdf.exe'
$marker = 'KURISU_SELFTEST_OK'
$failed = @()

Write-Host '== 1. 构建 =='
$build = (cmd /c "cargo build --manifest-path `"$root\Cargo.toml`" 2>&1" | Out-String)
Write-Host ($build.TrimEnd() -split "`n" | Select-Object -Last 1)
if (-not (Test-Path $exe)) { Write-Host '构建产物缺失'; exit 1 }

Write-Host '== 2. 单元测试 =='
$tests = (cmd /c "cargo test --manifest-path `"$root\Cargo.toml`" 2>&1" | Out-String)
($tests -split "`n" | Where-Object { $_ -match 'test result:' }) | ForEach-Object { Write-Host "   $($_.Trim())" }
if ($tests -notmatch 'test result: ok') { $failed += 'cargo test' }

Write-Host '== 3. 自检（真实系统边界）=='
# 屏幕锁定时剪贴板不可访问：标成跳过，避免误判。
$clipUsable = $false
try {
    $prevClip = Get-Clipboard -Raw -ErrorAction Stop
    Set-Clipboard -Value 'SELFTEST_PROBE' -ErrorAction Stop
    $clipUsable = ((Get-Clipboard -Raw) -eq 'SELFTEST_PROBE')
} catch {
    $clipUsable = $false
}
if ($clipUsable) {
    Set-Clipboard -Value 'SELFTEST_SENTINEL'
} else {
    Write-Host '   [跳过] 系统剪贴板当前不可访问（屏幕锁定或被其他程序独占）'
}

$out = & $exe --selftest 2>&1 | Out-String
Write-Host ($out.TrimEnd() -replace '(?m)^', '   ')
if ($LASTEXITCODE -ne 0) { $failed += 'exe --selftest 退出码非 0' }
if ($out -notmatch 'SELFTEST PASS') { $failed += '--selftest 未输出 PASS' }

# 用外部工具读剪贴板，确认写入生效
if ($clipUsable) {
    $clip = Get-Clipboard -Raw
    if ($clip -ne $marker) {
        $failed += "剪贴板没有收到标记（实际：'$clip'）"
    } else {
        Write-Host "   剪贴板核对通过：$clip"
    }
    # 恢复原剪贴板（空内容需单独清空）
    if ($prevClip) {
        Set-Clipboard -Value $prevClip
    } else {
        try {
            Add-Type -AssemblyName System.Windows.Forms -ErrorAction Stop
            [System.Windows.Forms.Clipboard]::Clear()
        } catch {
            Set-Clipboard -Value ' '
        }
    }
} else {
    Write-Host '   剪贴板核对已跳过'
}

Write-Host '== 4. 回归截图（屏幕外、自动退出）=='
$shot = Join-Path $root 'target\selftest_snapshot.png'
if (Test-Path $shot) { Remove-Item $shot -Force }
$env:KURISU_SNAPSHOT = $shot
$pdf = Join-Path $root 'test_bookmarks.pdf'
if (Test-Path $pdf) {
    # exe 会移到屏幕外拍完即退
    $p = Start-Process -FilePath $exe -ArgumentList @($pdf) -PassThru -Wait
    if (Test-Path $shot) {
        $size = (Get-Item $shot).Length
        Write-Host "   截图已生成：$shot（$size 字节）"
        if ($size -lt 5000) { $failed += '截图文件过小，疑似空白' }
    } else {
        Write-Host '   未能生成截图（GUI 可能起不来）'
        $failed += '没有生成回归截图'
    }
} else {
    Write-Host '   跳过：没有测试用 PDF'
}
Remove-Item Env:KURISU_SNAPSHOT -ErrorAction SilentlyContinue

Write-Host ''
if ($failed.Count -eq 0) {
    Write-Host '[OK] 自验收全部通过'
    exit 0
}
Write-Host '[FAIL] 自验收失败：'
$failed | ForEach-Object { Write-Host "   - $_" }
exit 1
