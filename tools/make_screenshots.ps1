# Regenerates the curated screenshots in screenshots/ from the final release binary.
# Usage: powershell -NoProfile -File tools\make_screenshots.ps1
# Optional: -NoResize keeps native 2x-DPI UI captures (2880x1800) instead of 1920x1200.
param(
    [string]$Exe = '',
    [switch]$NoResize,
    [string]$PythonExe = 'python'
)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
if (-not $Exe) { $Exe = Join-Path $root 'target\release\crystal-for-mini.exe' }
if (-not (Test-Path -LiteralPath $Exe)) { throw "release binary not found: $Exe (run cargo build --release first)" }
$lib = Join-Path $root 'crates\crystal-mini\assets\library'
$ex = Join-Path $root 'crates\crystal-mini\assets\examples'
$out = Join-Path $root 'screenshots'
New-Item -ItemType Directory -Force -Path $out | Out-Null

# Capture/smoke runs never write settings; remove any user settings so the shots are a clean profile.
$settings = Join-Path $env:APPDATA 'crystal-for-mini\settings.json'
if (Test-Path -LiteralPath $settings) {
    $full = [IO.Path]::GetFullPath($settings)
    $expected = [IO.Path]::GetFullPath((Join-Path $env:APPDATA 'crystal-for-mini\settings.json'))
    if ($full -eq $expected) { Remove-Item -LiteralPath $full -Force }
}

function Shot([string[]]$Arguments) {
    & $Exe @Arguments
    if ($LASTEXITCODE -ne 0) { throw "screenshot command failed ($LASTEXITCODE): $($Arguments -join ' ')" }
}

# Pure deterministic software renders (1600x1000)
Shot @('--scene', (Join-Path $lib 'halite.cif'), '--screenshot', (Join-Path $out '02-halite.png'), '--size', '1600x1000')
Shot @('--scene', (Join-Path $lib 'quartz.cif'), '--supercell', '2x2x2', '--screenshot', (Join-Path $out '03-quartz-2x2x2.png'), '--size', '1600x1000')
Shot @('--scene', (Join-Path $lib 'spinel.cif'), '--polyhedra', 'on', '--style', 'poly', '--screenshot', (Join-Path $out '04-spinel-polyhedra.png'), '--size', '1600x1000')
Shot @('--demo', 'topology7', '--screenshot', (Join-Path $out '05-topology7.png'), '--size', '1600x1000')

# Real-window UI captures (native 2x DPI on this machine)
Shot @('--shot-ui', '--scene', (Join-Path $lib 'halite.cif'), '--tab', 'structure', '--screenshot', (Join-Path $out '01-overview.png'))
Shot @('--shot-ui', '--scene', (Join-Path $lib 'spinel.cif'), '--style', 'poly', '--demo', 'polyhedra', '--tab', 'polyhedra', '--screenshot', (Join-Path $out '06-ui-spinel-polyhedra.png'))
Shot @('--shot-ui', '--scene', (Join-Path $ex 'topology\dia-c7-axial.cif'), '--demo', 'topology7', '--tab', 'analysis', '--screenshot', (Join-Path $out '07-ui-topology7.png'))
Shot @('--shot-ui', '--scene', (Join-Path $lib 'halite.cif'), '--demo', 'xrd', '--tab', 'analysis', '--screenshot', (Join-Path $out '08-ui-pxrd.png'))
Shot @('--shot-ui', '--scene', (Join-Path $lib 'quartz.cif'), '--library', '--tab', 'structure', '--screenshot', (Join-Path $out '09-ui-library.png'))
Shot @('--shot-ui', '--scene', (Join-Path $lib 'spinel.cif'), '--lang', 'en', '--tab', 'structure', '--screenshot', (Join-Path $out '10-ui-english.png'))
Shot @('--shot-ui', '--scene', (Join-Path $lib 'quartz.cif'), '--tab', 'settings', '--screenshot', (Join-Path $out '11-ui-settings.png'))
Shot @('--smoke-test', '--demo', 'guard', '--lang', 'zh', '--scene', (Join-Path $ex 'quartz.cif'), '--screenshot', (Join-Path $out '12-ui-guard.png'), '--size', '1400x860')
Shot @('--shot-ui', '--scene', (Join-Path $lib 'halite.cif'), '--tab', 'atoms', '--screenshot', (Join-Path $out '13-ui-atoms.png'))

if (-not $NoResize) {
    if (-not $PythonExe) { $PythonExe = 'python' }
    function Test-Pillow([string]$Candidate) {
        $old = $ErrorActionPreference
        $ErrorActionPreference = 'Continue'
        try { & $Candidate -c "import PIL" 2>$null | Out-Null; $ok = ($LASTEXITCODE -eq 0) } catch { $ok = $false }
        $ErrorActionPreference = $old
        return $ok
    }
    # Prefer the caller-provided interpreter; if Pillow is missing, try the
    # bundled DSH runtime used to produce the release screenshots.
    if (-not (Test-Pillow $PythonExe)) {
        $bundled = Join-Path $env:USERPROFILE '.dsh\dsh-runtimes\dsh-primary-runtime\dependencies\python\python.exe'
        if (Test-Path -LiteralPath $bundled) { $PythonExe = $bundled }
    }
    if (Test-Pillow $PythonExe) {
        $code = @'
import sys
from pathlib import Path
from PIL import Image
out = Path(sys.argv[1])
keep = {"02-halite.png", "03-quartz-2x2x2.png", "04-spinel-polyhedra.png", "05-topology7.png"}
for p in sorted(out.glob("*.png")):
    if p.name in keep:
        continue
    img = Image.open(p).convert("RGB")
    if img.width > 1920:
        h = round(img.height * 1920 / img.width)
        img = img.resize((1920, h), Image.Resampling.LANCZOS)
    img.save(p, format="PNG", optimize=True)
    print(f"resized {p.name} -> {img.width}x{img.height}")
'@
        $pyFile = Join-Path $env:TEMP 'crystal-mini-resize-screens.py'
        Set-Content -LiteralPath $pyFile -Value $code -Encoding UTF8
        & $PythonExe $pyFile $out
        if ($LASTEXITCODE -ne 0) { Write-Warning 'Pillow resize failed; keeping native-resolution screenshots' }
    } else {
        Write-Warning 'python/Pillow not found; keeping native-resolution screenshots'
    }
}

Get-ChildItem -LiteralPath $out -Filter '*.png' | Sort-Object Name | ForEach-Object {
    $h = (Get-FileHash -LiteralPath $_.FullName -Algorithm SHA256).Hash.ToLower()
    "{0}  {1}  {2}" -f $_.Name, $_.Length, $h
}
