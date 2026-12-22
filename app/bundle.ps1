# Build the board and put it together with all it needs, so it runs away from
# this checkout. `skbd ui` opens this copy when it exists.
$ErrorActionPreference = 'Stop'
Set-Location $PSScriptRoot

cargo build --release -p skeinboard -p skbd-cli
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

$built = Join-Path $PSScriptRoot 'target\Skeinboard'
if (Test-Path $built) { Remove-Item -Recurse -Force $built }
New-Item -ItemType Directory $built | Out-Null
$programs = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { 'target' }
Copy-Item "$programs\release\skeinboard.exe", "$programs\release\skbd.exe", icon\icon.png $built
Copy-Item -Recurse ..\themes "$built\themes"
Write-Output "built $built"
