$installerArgs = $args
& {
    $ErrorActionPreference = 'Stop'
    if ($env:PROCESSOR_ARCHITECTURE -ne 'AMD64' -and $env:PROCESSOR_ARCHITEW6432 -ne 'AMD64') {
        throw 'Cocktail-install requires Windows x64.'
    }
    $url = 'https://github.com/CocktailMC/Cocktail/releases/download/v26Q4.08.AT.01/Cocktail-install-r2.exe'
    $expected = '6d0f3aec912c68b241001c2f2f114fbd49662380d5a457be40464dc9ee23e4c3'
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
