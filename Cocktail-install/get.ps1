$installerArgs = $args
& {
    $ErrorActionPreference = 'Stop'
    if ($env:PROCESSOR_ARCHITECTURE -ne 'AMD64' -and $env:PROCESSOR_ARCHITEW6432 -ne 'AMD64') {
        throw 'Cocktail-install requires Windows x64.'
    }
    $url = 'https://github.com/CocktailMC/Cocktail/releases/download/v26Q4.08.AT.01/Cocktail-install.exe'
    $expected = '9fe6d2884ad6f997bec09360b5478d47acb1377b5526d0669bf2da204c5bdb82'
    $exe = Join-Path ([IO.Path]::GetTempPath()) ("Cocktail-install-" + [guid]::NewGuid() + ".exe")
    try {
        $ProgressPreference = 'SilentlyContinue'
        Invoke-WebRequest -UseBasicParsing -Uri $url -OutFile $exe
        if ((Get-FileHash -LiteralPath $exe -Algorithm SHA256).Hash -ne $expected) {
            throw 'Cocktail-install SHA-256 mismatch.'
        }
        & $exe @installerArgs
        if ($LASTEXITCODE -ne 0) { throw "Cocktail-install exited with code $LASTEXITCODE" }
    } finally {
        if (Test-Path -LiteralPath $exe) { Remove-Item -LiteralPath $exe -Force }
    }
}
