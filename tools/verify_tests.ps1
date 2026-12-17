#requires -Version 5.1
<#
.SYNOPSIS
    Reproducible test runner for crystal for mini v1.0.0 (QA-owned).

.DESCRIPTION
    Runs the Rust test suites and the C++ oracle comparisons:
      * crystal-core integration tests (C++ parity tests + security hardening
        tests + the 263-CIF library corpus / baseline-library.tsv oracle)
      * optionally the whole workspace (crystal-mini UI/CLI tests) and a
        release build

    The script only reads the workspace and writes build artifacts under
    target/; it never edits source files or the C++ reference tree.

.PARAMETER Suite
    core      -> only `cargo test -p crystal-core` (kernel parity/security)
    workspace -> `cargo test --workspace` (default)
    all       -> core suite, workspace suite and `cargo build --release`

.PARAMETER Release
    Run the tests against the release profile (`--release`).

.PARAMETER LibraryOracle
    Also print a diff hint for the library oracle TSV parity test.

.EXAMPLE
    powershell -NoProfile -File tools/verify_tests.ps1
    powershell -NoProfile -File tools/verify_tests.ps1 -Suite core
    powershell -NoProfile -File tools/verify_tests.ps1 -Suite all -Release
#>
param(
    [ValidateSet('core', 'workspace', 'all')]
    [string]$Suite = 'workspace',
    [switch]$Release,
    [switch]$LibraryOracle
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

$cargo = Join-Path $env:USERPROFILE '.cargo\bin\cargo.exe'
if (-not (Test-Path -LiteralPath $cargo)) { $cargo = 'cargo' }

$profileArgs = @()
if ($Release) { $profileArgs += '--release' }

$failures = New-Object System.Collections.Generic.List[string]
$summary = New-Object System.Collections.Generic.List[string]

function Invoke-Cargo {
    param([string]$Label, [string[]]$Arguments)
    Write-Host ""
    Write-Host "=== $Label" -ForegroundColor Cyan
    Write-Host "    cargo $($Arguments -join ' ')"
    $stopwatch = [System.Diagnostics.Stopwatch]::StartNew()
    & $cargo @Arguments
    $code = $LASTEXITCODE
    $stopwatch.Stop()
    $seconds = [math]::Round($stopwatch.Elapsed.TotalSeconds, 1)
    if ($code -eq 0) {
        Write-Host "=== PASS $Label (${seconds}s)" -ForegroundColor Green
        $summary.Add("PASS  $Label (${seconds}s)")
    } else {
        Write-Host "=== FAIL $Label (exit $code, ${seconds}s)" -ForegroundColor Red
        $summary.Add("FAIL  $Label (exit $code, ${seconds}s)")
        $failures.Add($Label)
    }
    return $code
}

Write-Host "crystal for mini v1.0.0 - verify_tests"
Write-Host "workspace: $root"
Write-Host "cargo:     $cargo"
Write-Host "profile:   $(if ($Release) { 'release' } else { 'dev' })"
Write-Host "suite:     $Suite"

if ($Suite -eq 'all') {
    Invoke-Cargo 'crystal-core test suite (unit + parity + security)' (@('test', '-p', 'crystal-core') + $profileArgs) | Out-Null
    Invoke-Cargo 'workspace tests' (@('test', '--workspace') + $profileArgs) | Out-Null
    Invoke-Cargo 'release build' @('build', '--release') | Out-Null
} elseif ($Suite -eq 'core') {
    Invoke-Cargo 'crystal-core test suite (unit + parity + security)' (@('test', '-p', 'crystal-core') + $profileArgs) | Out-Null
} else {
    Invoke-Cargo 'workspace tests' (@('test', '--workspace') + $profileArgs) | Out-Null
}

if ($LibraryOracle) {
    Write-Host ""
    Write-Host "Library oracle: comparing 263 rows against docs/baseline-library.tsv"
    Invoke-Cargo 'library oracle parity' (@('test', '-p', 'crystal-core', '--test', 'parity_library', '--', '--nocapture', 'library_oracle_tsv_parity') + $profileArgs) | Out-Null
}

Write-Host ""
Write-Host "================ summary ================"
foreach ($line in $summary) { Write-Host $line }
if ($failures.Count -gt 0) {
    Write-Host "RESULT: FAILED ($($failures.Count) step(s))" -ForegroundColor Red
    exit 1
}
Write-Host "RESULT: PASSED" -ForegroundColor Green
exit 0
