# Windows entry point for the cross-platform installer.
$ErrorActionPreference = 'Stop'
$python = $null
foreach ($name in 'py.exe', 'python.exe', 'python3.exe') {
    $candidate = Get-Command $name -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1
    if (-not $candidate) { continue }
    $options = @()
    if ($name -eq 'py.exe') { $options = @('-3') }
    & $candidate.Source @options -c 'import sys; sys.exit(sys.version_info < (3, 11))'
    if ($LASTEXITCODE -eq 0) {
        $python = $candidate.Source
        break
    }
}
if (-not $python) {
    throw 'Python 3.11+ is required. Run winget install -e --id Python.Python.3.12 and reopen PowerShell.'
}

$installer = $null
$temporary = $null
try {
    if ($PSCommandPath) {
        $installer = Join-Path $PSScriptRoot 'install.py'
    }
    if (-not $installer -or -not (Test-Path -LiteralPath $installer -PathType Leaf)) {
        $temporary = (New-Item -ItemType Directory -Path (Join-Path ([IO.Path]::GetTempPath()) ([guid]::NewGuid().ToString('N')))).FullName
        $installer = Join-Path $temporary 'install.py'
        $signer = Join-Path $temporary 'sign-components.mjs'
        $url = 'https://raw.githubusercontent.com/CocktailMC/Cocktail/main/scripts'
        Invoke-WebRequest -UseBasicParsing -Uri "$url/install.py" -OutFile $installer -TimeoutSec 90
        Invoke-WebRequest -UseBasicParsing -Uri "$url/sign-components.mjs" -OutFile $signer -TimeoutSec 90
        if ((Get-Item -LiteralPath $installer).Length -eq 0) {
            throw 'GitHub returned an empty installer.'
        }
    }
    & $python @options $installer @args
    $result = $LASTEXITCODE
} finally {
    if ($temporary) {
        Remove-Item -LiteralPath $installer,$signer -Force -ErrorAction SilentlyContinue
        [IO.Directory]::Delete($temporary)
    }
}
if ($PSCommandPath) { exit $result }
if ($result -ne 0) { throw "Cocktail installer exited with code $result." }
