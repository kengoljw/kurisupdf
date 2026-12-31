param(
    [switch]$SkipUiSnapshot
)
$ErrorActionPreference = 'Continue'
$args2 = @()
if ($SkipUiSnapshot) { $args2 += '--skip-ui-snapshot' }
& python (Join-Path $PSScriptRoot 'selftest.py') @args2
exit $LASTEXITCODE
