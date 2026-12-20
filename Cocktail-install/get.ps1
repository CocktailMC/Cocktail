$installerArgs = $args
& {
    $ErrorActionPreference = 'Stop'
    if ($env:PROCESSOR_ARCHITECTURE -ne 'AMD64' -and $env:PROCESSOR_ARCHITEW6432 -ne 'AMD64') {
        throw 'Cocktail-install requires Windows x64.'
    }
    $url = 'https://github.com/CocktailMC/Cocktail/releases/download/v26Q4.09.BT-D.02/Cocktail-install-r4.exe'
    $expected = 'f27c2f03ba4692a6e8e2841b95b42032ae4a790586945a5293e76b18e4bfc0a3'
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
