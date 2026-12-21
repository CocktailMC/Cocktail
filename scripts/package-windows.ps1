# Build Windows MSI (and portable zip) for Cocktail Manager.
# Requires: cargo, npm
# Optional: WiX Toolset v3 (candle.exe + light.exe) for MSI
param(
  [string]$Version = "",
  [ValidateSet("x86_64", "aarch64")]
  [string]$Arch = $(if ([Runtime.InteropServices.RuntimeInformation]::OSArchitecture -eq 'Arm64') { 'aarch64' } else { 'x86_64' })
)

$ErrorActionPreference = "Stop"
$Root = Split-Path -Parent $PSScriptRoot
Set-Location $Root

if (-not $Version) {
  $m = Select-String -Path "Cargo.toml" -Pattern 'version\s*=\s*"([^"]+)"' | Select-Object -First 1
  $Version = $m.Matches[0].Groups[1].Value
}
Write-Host "==> version=$Version"

if ($env:COCKTAIL_SIGNING_PUBLIC_KEY -cnotmatch '^[a-f0-9]{64}$') { throw 'Missing signing public key' }
$signingPem = $env:COCKTAIL_SIGNING_KEY_PEM
$signingFile = $env:COCKTAIL_SIGNING_KEY_FILE
$env:COCKTAIL_SIGNING_KEY_PEM = $null
$env:COCKTAIL_SIGNING_KEY_FILE = $null
try {
Write-Host "==> cargo build --release"
cargo build --locked -p cocktail-control -p cocktail-init --release --bins
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

Write-Host "==> admin npm build"
Push-Location admin
$npmOk = $false
if (Test-Path package-lock.json) {
  npm ci
  if ($LASTEXITCODE -eq 0) { $npmOk = $true }
  else { Write-Host "==> npm ci failed (often file lock from vite). Retrying npm install ..." }
}
if (-not $npmOk) {
  npm install
  if ($LASTEXITCODE -ne 0) { Pop-Location; exit $LASTEXITCODE }
}
npm run build
if ($LASTEXITCODE -ne 0) { Pop-Location; exit $LASTEXITCODE }
Pop-Location

$Stage = Join-Path $Root "dist\stage-win"
$Out = Join-Path $Root "dist"
Remove-Item -Recurse -Force $Stage -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force -Path $Stage | Out-Null
New-Item -ItemType Directory -Force -Path (Join-Path $Stage "web") | Out-Null
New-Item -ItemType Directory -Force -Path $Out | Out-Null

Copy-Item "target\release\cocktail-control.exe" (Join-Path $Stage "cocktail-control.exe")
if (Test-Path "target\release\cocktail-init.exe") {
  Copy-Item "target\release\cocktail-init.exe" (Join-Path $Stage "cocktail-init.exe")
} else {
  Write-Error "cocktail-init.exe missing from release build"
  exit 1
}
if (Test-Path "target\release\cocktail-runtime.exe") {
  Copy-Item "target\release\cocktail-runtime.exe" (Join-Path $Stage "cocktail-runtime.exe")
}
if (Test-Path "target\release\cocktail-agent.exe") {
  Copy-Item "target\release\cocktail-agent.exe" (Join-Path $Stage "cocktail-agent.exe")
}
Copy-Item -Recurse -Force "admin\dist\*" (Join-Path $Stage "web")
Copy-Item "packaging\env\cocktail.env" (Join-Path $Stage "cocktail.env.example")
Copy-Item "packaging\windows\Start-Cocktail.cmd" (Join-Path $Stage "Start-Cocktail.cmd")

$readme = @"
Cocktail Manager $Version (Windows)
===================================
1. Double-click Start-Cocktail.cmd (keeps the console for logs).
2. Open http://127.0.0.1:11011
3. Data defaults to data\ next to the exe unless COCKTAIL_DATA_DIR is set.

Before upgrading, check both data\ and %ProgramData%\Cocktail\data\ for
existing data. Older ZIP launchers could use the shared folder. Back up
your data and confirm the location before starting. No files are migrated.

COCKTAIL_WEB_ROOT is auto-set to the web\ folder beside the exe.
Java/JRE is downloaded from Adoptium when missing (stored in data\java\).
"@
$utf8 = New-Object System.Text.UTF8Encoding $false
[System.IO.File]::WriteAllText((Join-Path $Stage "README.txt"), $readme, $utf8)

} finally {
  $env:COCKTAIL_SIGNING_KEY_PEM = $signingPem
  $env:COCKTAIL_SIGNING_KEY_FILE = $signingFile
}
foreach ($binary in Get-ChildItem -LiteralPath $Stage -Filter 'cocktail-*.exe') {
  $reader = [IO.BinaryReader]::new([IO.File]::OpenRead($binary.FullName))
  try {
    $reader.BaseStream.Position = 0x3c
    $reader.BaseStream.Position = $reader.ReadUInt32()
    $machine = if ($Arch -eq 'aarch64') { 0xaa64 } else { 0x8664 }
    if ($reader.ReadUInt32() -ne 0x4550 -or $reader.ReadUInt16() -ne $machine) {
      throw "Expected $Arch PE file: $binary"
    }
  } finally { $reader.Dispose() }
}
node scripts/sign-components.mjs bundle $Stage
if ($LASTEXITCODE) { throw 'Bundle signing failed' }

# Portable zip always
$zipArch = if ($Arch -eq 'aarch64') { 'arm64' } else { 'x64' }
$Zip = Join-Path $Out "cocktail-$Version-windows-$zipArch.zip"
if (Test-Path $Zip) { Remove-Item $Zip }
Compress-Archive -Path (Join-Path $Stage "*") -DestinationPath $Zip -Force
Write-Host "==> zip: $Zip"

if ($Arch -eq "aarch64") { return } # WiX template is x64 only

# MSI via WiX if available
$candle = Get-Command candle.exe -ErrorAction SilentlyContinue
$light = Get-Command light.exe -ErrorAction SilentlyContinue
$heat = Get-Command heat.exe -ErrorAction SilentlyContinue

if (-not $candle -or -not $light -or -not $heat) {
  Write-Host @"
==> WiX Toolset not found (candle/light/heat). MSI skipped.
    Install WiX v3: https://wixtoolset.org/
    Or: winget install WiXToolset.WiXToolset
    Portable zip is ready: $Zip
"@
  exit 0
}

$MsiVersion = ($Version -replace '[^0-9.]', '').TrimEnd('.')
$MsiParts = @($MsiVersion.Split('.') | Where-Object { $_ -ne '' })
while ($MsiParts.Count -lt 3) { $MsiParts += '0' }
if ($MsiParts.Count -lt 4) { $MsiParts += '0' }
$MsiVersion = ($MsiParts[0..3] -join '.')
Write-Host "==> msi version=$MsiVersion (from $Version)"
$WixOut = Join-Path $Out "wix"
New-Item -ItemType Directory -Force -Path $WixOut | Out-Null
$WebHarvest = Join-Path $WixOut "WebComponents.wxs"
$WebWixobj = Join-Path $WixOut "WebComponents.wixobj"
$MainWixobj = Join-Path $WixOut "Cocktail.wixobj"

& heat.exe dir (Join-Path $Stage "web") -cg WebComponents -gg -sfrag -srd -dr WebFolder -var var.WebDir -platform x64 -out $WebHarvest
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

& candle.exe -nologo `
  "-dProductVersion=$MsiVersion" `
  "-dStageDir=$Stage" `
  "-dWebDir=$(Join-Path $Stage 'web')" `
  "packaging\windows\Cocktail.wxs" `
  $WebHarvest `
  -o "$WixOut\"
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

$Msi = Join-Path $Out "cocktail-$Version-windows-x64.msi"
& light.exe -nologo -ext WixUIExtension -sice:ICE80 `
  (Join-Path $WixOut "Cocktail.wixobj") `
  $WebWixobj `
  -o $Msi
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

Write-Host "==> msi: $Msi"
