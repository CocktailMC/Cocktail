$installerArgs = $args
& {
    $ErrorActionPreference = 'Stop'
    $cpu = if ($env:PROCESSOR_ARCHITEW6432) { $env:PROCESSOR_ARCHITEW6432 } else { $env:PROCESSOR_ARCHITECTURE }
    $arch = switch ($cpu) {
        'AMD64' { 'x86_64' }
        'ARM64' { 'aarch64' }
        default { throw 'Cocktail-install requires Windows x64 or ARM64.' }
    }
    $tag = $env:COCKTAIL_RELEASE_TAG
    $expected = $env:COCKTAIL_INSTALLER_SHA256
    if ($tag -notmatch '^v[0-9][a-zA-Z0-9.+-]*$' -or $expected -notmatch '^[a-f0-9]{64}$') {
        throw 'Set COCKTAIL_RELEASE_TAG and COCKTAIL_INSTALLER_SHA256 from a trusted release.'
    }
    $url = "https://github.com/CocktailMC/Cocktail/releases/download/$tag/Cocktail.install.Windows.$arch.exe"
    $exe = Join-Path ([IO.Path]::GetTempPath()) ("Cocktail-install-" + [guid]::NewGuid() + ".exe")
    try {
        $ProgressPreference = 'SilentlyContinue'
        if ($env:COCKTAIL_GH_PROXY -eq '0') {
            Invoke-WebRequest -UseBasicParsing -Uri $url -OutFile $exe -TimeoutSec 180
        } else {
            try {
                $mirror = "https://gitee.com/cocktailmc/cocktail-panel/releases/download/$tag/Cocktail.install.Windows.$arch.exe"
                Invoke-WebRequest -UseBasicParsing -Uri $mirror -OutFile $exe -TimeoutSec 60
            } catch {
                try {
                    Invoke-WebRequest -UseBasicParsing -Uri "https://gh-proxy.com/$url" -OutFile $exe -TimeoutSec 60
                } catch {
                    Write-Warning 'Mirrors unavailable, retrying GitHub directly.'
                    Invoke-WebRequest -UseBasicParsing -Uri $url -OutFile $exe -TimeoutSec 180
                }
            }
        }
        if ((Get-FileHash -LiteralPath $exe -Algorithm SHA256).Hash -ne $expected) {
            throw 'Cocktail-install SHA-256 mismatch.'
        }
        & $exe @installerArgs
        if ($LASTEXITCODE -ne 0) { throw "Cocktail-install exited with code $LASTEXITCODE" }
    } finally {
        if (Test-Path -LiteralPath $exe) { Remove-Item -LiteralPath $exe -Force }
    }
}
