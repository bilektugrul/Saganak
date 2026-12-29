# Builds the optimised Windows app and packs it into target\Saganak-<version>.msi; -Quick uses the quick profile.
# Without SAGANAK_RELEASE it is a development build, named after the commit.
# Needs WiX Toolset 3 (candle.exe, light.exe): on PATH, or its folder in WIX_BIN.
param([switch]$Quick)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
Set-Location $root
$version = (Select-String -Path Cargo.toml -Pattern '^version = "(.+)"').Matches[0].Groups[1].Value
$name = $version
$file = "Saganak-$version"
$marks = @()
if (-not $env:SAGANAK_RELEASE) {
    $name = git rev-parse --short HEAD
    if (git status --porcelain --untracked-files=no) { $name += '-dirty' }
    $file = "Saganak-dev-$name"
    $marks = @("-dCommit=$name")
}
$env:SAGANAK_VERSION = $name
$env:SAGANAK_BUILD = if ((git rev-parse --is-shallow-repository) -eq 'false') { git rev-list --count HEAD } else { '' }
$profileName = if ($Quick) { 'quick' } else { 'release' }
cargo build --profile $profileName -p saganak-desktop -p saganak-nmhost
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
$wix = if ($env:WIX_BIN) { $env:WIX_BIN } else { Split-Path (Get-Command candle.exe).Source -Parent }
$obj = Join-Path $root 'target\wix'
New-Item -ItemType Directory -Force $obj | Out-Null
& "$wix\candle.exe" -nologo -arch x64 "-dVersion=$version" "-dBinDir=$root\target\$profileName" $marks `
    "-dAssets=$root\crates\saganak-desktop\assets" -out "$obj\main.wixobj" crates\saganak-desktop\wix\main.wxs
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
& "$wix\light.exe" -nologo -sval -out "target\$file.msi" "$obj\main.wixobj"
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
Get-Item "target\$file.msi"
