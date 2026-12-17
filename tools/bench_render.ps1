#requires -Version 5.1
<#
.SYNOPSIS
  Rendering benchmark for crystal for mini (software PNG export path).

.DESCRIPTION
  Measures the end-to-end time of `crystal-for-mini --scene <file> --screenshot <png>`
  (process start, parse, scene build, deterministic software render, PNG encode/write)
  for the standard round-2 cases, reports the median of N runs, and verifies that two
  independent runs produce byte-identical PNGs (determinism).

  Nothing is downloaded, installed or launched besides the built crystal-for-mini
  executable inside this repository. Output PNGs are written to target\bench-render.

.PARAMETER Runs
  Number of timed runs per case (default 5; at least 3 recommended).

.PARAMETER Size
  Screenshot size passed to --size (default 1600x1000).

.PARAMETER Exe
  Path to crystal-for-mini.exe (default: target\release\crystal-for-mini.exe).

.PARAMETER OutDir
  Directory for benchmark PNGs and bench-render.json (default: target\bench-render).

.EXAMPLE
  powershell.exe -NoProfile -File tools\bench_render.ps1
  powershell.exe -NoProfile -File tools\bench_render.ps1 -Runs 7 -Size 1600x1000
#>
param(
    [int]$Runs = 5,
    [string]$Size = "1600x1000",
    [string]$Exe = "",
    [string]$OutDir = ""
)

$ErrorActionPreference = "Stop"

$root = Split-Path -Parent $PSScriptRoot
if (-not $Exe) { $Exe = Join-Path $root "target\release\crystal-for-mini.exe" }
if (-not $OutDir) { $OutDir = Join-Path $root "target\bench-render" }
$Exe = [System.IO.Path]::GetFullPath($Exe)
$OutDir = [System.IO.Path]::GetFullPath($OutDir)

if ($Runs -lt 1) { throw "Runs must be >= 1" }
if (-not (Test-Path -LiteralPath $Exe)) {
    throw "release executable not found: $Exe (build it with: cargo build --release -p crystal-for-mini)"
}
if (-not (Test-Path -LiteralPath $OutDir)) { New-Item -ItemType Directory -Path $OutDir | Out-Null }

$assets = Join-Path $root "crates\crystal-mini\assets"
$cases = @(
    @{ Name = "halite"; Args = @("--scene", (Join-Path $assets "library\halite.cif")) },
    @{ Name = "spinel-poly"; Args = @("--scene", (Join-Path $assets "library\spinel.cif"), "--style", "poly", "--polyhedra", "on") },
    @{ Name = "zsm5-2x2x2"; Args = @("--scene", (Join-Path $assets "library\zsm-5.cif"), "--supercell", "2x2x2", "--boundary", "on") },
    @{ Name = "faujasite-2x2x2"; Args = @("--scene", (Join-Path $assets "library\faujasite.cif"), "--supercell", "2x2x2") }
)

function Get-Median {
    param([double[]]$Values)
    $sorted = @($Values | Sort-Object)
    $n = $sorted.Count
    if ($n -eq 0) { return 0.0 }
    if ($n % 2 -eq 1) { return [double]$sorted[($n - 1) / 2] }
    return ([double]$sorted[$n / 2 - 1] + [double]$sorted[$n / 2]) / 2.0
}

function Invoke-Shot {
    param([string[]]$CaseArgs, [string]$Png)
    $all = @($CaseArgs) + @("--screenshot", $Png, "--size", $Size)
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    $output = & $Exe @all 2>&1
    $code = $LASTEXITCODE
    $sw.Stop()
    if ($code -ne 0) {
        throw "crystal-for-mini exited with code $code for $($all -join ' '): $($output -join ' ')"
    }
    return @{ Ms = $sw.Elapsed.TotalMilliseconds; Text = ($output | Out-String).Trim() }
}

Write-Host "crystal for mini - render benchmark"
Write-Host "  exe     : $Exe"
Write-Host "  size    : $Size"
Write-Host "  runs    : $Runs (median reported; 1 warm-up run discarded)"
Write-Host "  out dir : $OutDir"
Write-Host ""

$results = @()
foreach ($case in $cases) {
    $name = $case.Name
    $png = Join-Path $OutDir ("{0}.png" -f $name)
    $png2 = Join-Path $OutDir ("{0}-run2.png" -f $name)

    # Warm-up (caches, page-in, antivirus scanning); not timed.
    $warm = Invoke-Shot -CaseArgs $case.Args -Png $png
    $atoms = ""
    if ($warm.Text -match "scene atoms=(\d+), bonds=(\d+), polyhedra=(\d+)") {
        $atoms = "atoms=$($Matches[1]) bonds=$($Matches[2]) poly=$($Matches[3])"
    }

    $times = New-Object System.Collections.Generic.List[double]
    for ($i = 0; $i -lt $Runs; $i++) {
        $r = Invoke-Shot -CaseArgs $case.Args -Png $png
        [void]$times.Add([double]$r.Ms)
    }
    # Second independent run for the determinism hash (not timed).
    [void](Invoke-Shot -CaseArgs $case.Args -Png $png2)
    $h1 = (Get-FileHash -LiteralPath $png -Algorithm SHA256).Hash
    $h2 = (Get-FileHash -LiteralPath $png2 -Algorithm SHA256).Hash
    $deterministic = ($h1 -eq $h2)
    $bytes = (Get-Item -LiteralPath $png).Length
    Remove-Item -LiteralPath $png2 -ErrorAction SilentlyContinue

    $median = Get-Median -Values $times.ToArray()
    $min = ($times | Measure-Object -Minimum).Minimum
    $max = ($times | Measure-Object -Maximum).Maximum
    $results += [pscustomobject]@{
        case          = $name
        detail        = $atoms
        runs          = $Runs
        median_ms     = [math]::Round($median, 1)
        min_ms        = [math]::Round([double]$min, 1)
        max_ms        = [math]::Round([double]$max, 1)
        png_bytes     = $bytes
        sha256        = $h1
        deterministic = $deterministic
    }
    Write-Host ("{0,-16} {1,-34} median {2,8:n1} ms  (min {3,8:n1}, max {4,8:n1})  {5}  {6} bytes  deterministic={7}" -f `
            $name, $atoms, $median, [double]$min, [double]$max, $h1.Substring(0, 12), $bytes, $deterministic)
}

Write-Host ""
Write-Host "Summary (median of $Runs end-to-end runs, size $Size):"
$results | Format-Table -AutoSize case, median_ms, min_ms, max_ms, png_bytes, deterministic

$report = [pscustomobject]@{
    tool          = "tools/bench_render.ps1"
    timestamp     = (Get-Date).ToString("o")
    exe           = $Exe
    exe_sha256    = (Get-FileHash -LiteralPath $Exe -Algorithm SHA256).Hash
    size          = $Size
    runs          = $Runs
    warmup_runs   = 1
    results       = $results
}
$jsonPath = Join-Path $OutDir "bench-render.json"
$report | ConvertTo-Json -Depth 5 | Set-Content -LiteralPath $jsonPath -Encoding UTF8
Write-Host "Saved $jsonPath"
