# Windows entry point for the cross-platform installer.
$ErrorActionPreference = 'Stop'
$installer = Join-Path $PSScriptRoot 'install.py'
$pythonLauncher = Get-Command py.exe -ErrorAction SilentlyContinue
if ($pythonLauncher) {
    & $pythonLauncher.Source -3 $installer @args
    exit $LASTEXITCODE
}
$python = Get-Command python.exe -ErrorAction SilentlyContinue
if (-not $python) {
    $python = Get-Command python3.exe -ErrorAction SilentlyContinue
}
if (-not $python) {
    Write-Error 'Python 3.11+ is required. Install Python from python.org or with winget install -e --id Python.Python.3.12.'
    exit 1
}
& $python.Source $installer @args
exit $LASTEXITCODE
