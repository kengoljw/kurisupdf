param(
    [switch]$SkipSelftest,
    [switch]$SkipZip,
    [switch]$SkipDistShot
)
$ErrorActionPreference = 'Continue'
$args2 = @()
if ($SkipSelftest) { $args2 += '--skip-selftest' }
if ($SkipZip) { $args2 += '--skip-zip' }
if ($SkipDistShot) { $args2 += '--skip-dist-shot' }
& python (Join-Path $PSScriptRoot 'package.py') @args2
exit $LASTEXITCODE
