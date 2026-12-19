param([string]$OutputDir = 'dist')
$ErrorActionPreference = 'Stop'
$old = @{}
foreach ($name in 'GOOS','GOARCH','CGO_ENABLED') {
    $old[$name] = [Environment]::GetEnvironmentVariable($name)
}
Push-Location $PSScriptRoot
try {
    $env:CGO_ENABLED = '0'
    go test ./...
    if ($LASTEXITCODE) { throw 'Tests failed' }
    go vet ./...
    if ($LASTEXITCODE) { throw 'go vet failed' }
    $env:GOARCH = 'amd64'
    New-Item -ItemType Directory -Path $OutputDir -Force | Out-Null
    $OutputDir = (Resolve-Path -LiteralPath $OutputDir).Path
    $lines = foreach ($os in 'windows','linux') {
        $env:GOOS = $os
        $file = if ($os -eq 'windows') { 'Cocktail-install.exe' } else { 'Cocktail-install' }
        go build -buildvcs=false -trimpath -ldflags="-s -w" -o (Join-Path $OutputDir $file) .
        if ($LASTEXITCODE) { throw "Build failed for $os" }
        $hash = (Get-FileHash (Join-Path $OutputDir $file) -Algorithm SHA256).Hash.ToLowerInvariant()
        "$hash  $file"
    }
    [IO.File]::WriteAllText((Join-Path $OutputDir 'SHA256SUMS'), ($lines -join "`n") + "`n", [Text.Encoding]::ASCII)
    Copy-Item -LiteralPath 'Cocktail-portable.cmd' -Destination "$OutputDir/Cocktail-portable.cmd"
    $lines
} finally {
    Pop-Location
    foreach ($name in $old.Keys) {
        [Environment]::SetEnvironmentVariable($name, $old[$name])
    }
}
