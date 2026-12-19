$ErrorActionPreference = 'Stop'
Push-Location $PSScriptRoot
try {
    cargo build --locked --release
    if ($LASTEXITCODE -ne 0) {
        throw "cargo build failed with exit code $LASTEXITCODE"
    }
    $exe = Join-Path $PSScriptRoot 'target\release\arcad.exe'
    Write-Host ""
    Write-Host "OK: $exe" -ForegroundColor Green
    Write-Host "Distribution: copy the exe alone into an empty folder."
}
finally {
    Pop-Location
}
