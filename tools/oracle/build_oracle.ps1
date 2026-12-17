# Builds the local-only C++ parity oracle with the Visual Studio toolchain.
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$vs = $env:VSINSTALLDIR
if (-not $vs) { throw 'Run from a Visual Studio Developer PowerShell.' }
$vcvars = Join-Path $vs 'VC\Auxiliary\Build\vcvars64.bat'
$cmake = Join-Path $vs 'Common7\IDE\CommonExtensions\Microsoft\CMake\CMake\bin\cmake.exe'
$ninja = Join-Path $vs 'Common7\IDE\CommonExtensions\Microsoft\CMake\Ninja\ninja.exe'
$build = Join-Path $PSScriptRoot 'build'
$src = Join-Path $PSScriptRoot 'CMakeLists.txt'
New-Item -ItemType Directory -Force -Path $build | Out-Null
$bat = Join-Path $build 'build.bat'
@"
@echo off
call "$vcvars" >nul 2>&1
if errorlevel 1 exit /b 1
"$cmake" -S "$PSScriptRoot" -B "$build" -G Ninja -DCMAKE_MAKE_PROGRAM="$ninja" -DCMAKE_BUILD_TYPE=Release
if errorlevel 1 exit /b 1
"$cmake" --build "$build"
exit /b %errorlevel%
"@ | Set-Content -LiteralPath $bat -Encoding ASCII
cmd /c "`"$bat`" > `"$build\oracle-build.log`" 2>&1"
if ($LASTEXITCODE -ne 0) { Get-Content (Join-Path $build 'oracle-build.log') -Tail 40; exit 1 }
$exe = Join-Path $build 'CrystalOracle.exe'
$library = Join-Path $root 'source\crystalpp-1.7.0\library'
$out = Join-Path $root 'docs\baseline-library.tsv'
& $exe $library $out
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
Write-Host "oracle baseline written: $out"
