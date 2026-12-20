param([string]$OutputDir = 'dist')
$ErrorActionPreference = 'Stop'
$old = @{}
foreach ($name in 'GOOS','GOARCH','CGO_ENABLED','COCKTAIL_SIGNING_KEY_FILE','COCKTAIL_SIGNING_KEY_PEM') {
    $old[$name] = [Environment]::GetEnvironmentVariable($name)
}
Push-Location $PSScriptRoot
try {
    $env:COCKTAIL_SIGNING_KEY_PEM = $null
    $env:COCKTAIL_SIGNING_KEY_FILE = $null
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
        if ($env:COCKTAIL_SIGNING_PUBLIC_KEY -cnotmatch '^[a-f0-9]{64}$') { throw 'Missing signing public key' }
        go build -buildvcs=false -trimpath -ldflags="-s -w -X main.signingPublicKey=$env:COCKTAIL_SIGNING_PUBLIC_KEY" -o (Join-Path $OutputDir $file) .
        if ($LASTEXITCODE) { throw "Build failed for $os" }
        $env:COCKTAIL_SIGNING_KEY_PEM = $old['COCKTAIL_SIGNING_KEY_PEM']
        $env:COCKTAIL_SIGNING_KEY_FILE = $old['COCKTAIL_SIGNING_KEY_FILE']
        node ../scripts/sign-components.mjs installer (Join-Path $OutputDir $file)
        $env:COCKTAIL_SIGNING_KEY_PEM = $null
        $env:COCKTAIL_SIGNING_KEY_FILE = $null
        if ($LASTEXITCODE) { throw "Signing failed for $os" }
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
