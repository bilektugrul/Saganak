# Builds the release Windows app and packs it into target\Saganak-<version>.msi.
# Needs WiX Toolset 3 (candle.exe, light.exe): on PATH, or its folder in WIX_BIN.
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
Set-Location $root
$version = (Select-String -Path Cargo.toml -Pattern '^version = "(.+)"').Matches[0].Groups[1].Value
cargo build --release -p saganak-desktop -p saganak-nmhost
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
$wix = if ($env:WIX_BIN) { $env:WIX_BIN } else { Split-Path (Get-Command candle.exe).Source -Parent }
$obj = Join-Path $root 'target\wix'
New-Item -ItemType Directory -Force $obj | Out-Null
& "$wix\candle.exe" -nologo -arch x64 "-dVersion=$version" "-dBinDir=$root\target\release" `
    "-dAssets=$root\crates\saganak-desktop\assets" -out "$obj\main.wixobj" crates\saganak-desktop\wix\main.wxs
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
& "$wix\light.exe" -nologo -sval -out "target\Saganak-$version.msi" "$obj\main.wixobj"
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
Get-Item "target\Saganak-$version.msi"
