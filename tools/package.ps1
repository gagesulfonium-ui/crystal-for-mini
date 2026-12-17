# Packages crystal for mini v1.0.0 for Windows x64.
# Usage: powershell -NoProfile -File tools\package.ps1
param(
    [string]$Version = '1.0.0',
    [string]$Configuration = 'release',
    [switch]$SkipBuild
)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$cargo = Join-Path $env:USERPROFILE '.cargo\bin\cargo.exe'
if (-not $SkipBuild) {
    & $cargo build --manifest-path (Join-Path $root 'Cargo.toml') --release --bin crystal-for-mini
    if ($LASTEXITCODE -ne 0) { throw "release build failed ($LASTEXITCODE)" }
}
$exe = Join-Path $root "target\$Configuration\crystal-for-mini.exe"
if (-not (Test-Path -LiteralPath $exe)) { throw "missing release binary: $exe" }

$dist = Join-Path $root 'dist'
$name = "crystal-for-mini-v$Version-win64"
$bundle = Join-Path $dist $name
if (Test-Path -LiteralPath $bundle) { Remove-Item -LiteralPath $bundle -Recurse -Force }
New-Item -ItemType Directory -Force -Path $bundle | Out-Null
Copy-Item -LiteralPath $exe -Destination (Join-Path $bundle 'crystal-for-mini.exe')
foreach ($file in 'README.md', 'LICENSE', 'THIRD_PARTY_NOTICES.md', 'RELEASE.md') {
    $src = Join-Path $root $file
    if (Test-Path -LiteralPath $src) { Copy-Item -LiteralPath $src -Destination (Join-Path $bundle $file) }
}
$docs = Join-Path $root 'docs'
if (Test-Path -LiteralPath $docs) {
    New-Item -ItemType Directory -Force -Path (Join-Path $bundle 'docs') | Out-Null
    Get-ChildItem -LiteralPath $docs -File | Where-Object { $_.Extension -in '.md', '.tsv', '.txt' } | ForEach-Object {
        Copy-Item -LiteralPath $_.FullName -Destination (Join-Path $bundle 'docs')
    }
}
foreach ($file in 'CHANGELOG.md') {
    $src = Join-Path $root $file
    if (Test-Path -LiteralPath $src) { Copy-Item -LiteralPath $src -Destination (Join-Path $bundle $file) }
}
$shots = Join-Path $root 'screenshots'
if (Test-Path -LiteralPath $shots) {
    Copy-Item -LiteralPath $shots -Destination (Join-Path $bundle 'screenshots') -Recurse
} elseif (Test-Path -LiteralPath (Join-Path $root 'artifacts')) {
    New-Item -ItemType Directory -Force -Path (Join-Path $bundle 'screenshots') | Out-Null
    Get-ChildItem -LiteralPath (Join-Path $root 'artifacts') -Filter '*.png' | ForEach-Object {
        Copy-Item -LiteralPath $_.FullName -Destination (Join-Path $bundle 'screenshots')
    }
}
$samples = Join-Path $root 'samples'
if (Test-Path -LiteralPath $samples) {
    Copy-Item -LiteralPath $samples -Destination (Join-Path $bundle 'samples') -Recurse
}
$zip = Join-Path $dist "$name.zip"
if (Test-Path -LiteralPath $zip) { Remove-Item -LiteralPath $zip -Force }
Compress-Archive -Path (Join-Path $bundle '*') -DestinationPath $zip -CompressionLevel Optimal
$hash = (Get-FileHash -LiteralPath $zip -Algorithm SHA256).Hash.ToLower()
"$hash  $name.zip" | Set-Content -LiteralPath (Join-Path $dist "$name.zip.sha256") -Encoding ASCII

# Source archive (Rust workspace, assets, verification and audit docs; no build output).
$sourceStage = Join-Path $dist '_source'
if (Test-Path -LiteralPath $sourceStage) { Remove-Item -LiteralPath $sourceStage -Recurse -Force }
New-Item -ItemType Directory -Force -Path $sourceStage | Out-Null
foreach ($file in 'Cargo.toml', 'Cargo.lock', 'README.md', 'LICENSE', 'THIRD_PARTY_NOTICES.md', 'RELEASE.md', 'DESIGN.md', 'CHANGELOG.md', '.gitignore', '.gitattributes') {
    $src = Join-Path $root $file
    if (Test-Path -LiteralPath $src) { Copy-Item -LiteralPath $src -Destination (Join-Path $sourceStage $file) }
}
foreach ($dir in 'crates', 'tools', 'docs', 'screenshots', 'samples') {
    $src = Join-Path $root $dir
    if (Test-Path -LiteralPath $src) {
        Copy-Item -LiteralPath $src -Destination (Join-Path $sourceStage $dir) -Recurse
    }
}
$oracleBuild = Join-Path $sourceStage 'tools\oracle\build'
if (Test-Path -LiteralPath $oracleBuild) { Remove-Item -LiteralPath $oracleBuild -Recurse -Force }
Get-ChildItem -LiteralPath (Join-Path $sourceStage 'docs') -Filter '*.log' -ErrorAction SilentlyContinue | Remove-Item -Force
$sourceZip = Join-Path $dist "crystal-for-mini-v$Version-source.zip"
if (Test-Path -LiteralPath $sourceZip) { Remove-Item -LiteralPath $sourceZip -Force }
Compress-Archive -Path (Join-Path $sourceStage '*') -DestinationPath $sourceZip -CompressionLevel Optimal
Remove-Item -LiteralPath $sourceStage -Recurse -Force
$hashSrc = (Get-FileHash -LiteralPath $sourceZip -Algorithm SHA256).Hash.ToLower()
"$hashSrc  crystal-for-mini-v$Version-source.zip" | Set-Content -LiteralPath (Join-Path $dist "crystal-for-mini-v$Version-source.zip.sha256") -Encoding ASCII

Write-Host "binary: $exe ($([math]::Round((Get-Item $exe).Length/1MB,2)) MB)"
Write-Host "bundle: $zip ($([math]::Round((Get-Item $zip).Length/1MB,2)) MB) sha256=$hash"
Write-Host "source: $sourceZip ($([math]::Round((Get-Item $sourceZip).Length/1MB,2)) MB) sha256=$hashSrc"
