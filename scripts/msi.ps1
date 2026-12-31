# Builds the optimised Windows app and packs it into target\Saganak-<version>-<arch>.msi; -Quick uses the quick
# profile. -Arch is x86_64 (the default), arm64 or x86.
# Without SAGANAK_RELEASE it is a development build, named after the commit.
# Needs WiX Toolset 3 (candle.exe, light.exe): on PATH, or its folder in WIX_BIN.
param([switch]$Quick, [ValidateSet('x86_64', 'arm64', 'x86')][string]$Arch = 'x86_64')
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
Set-Location $root
$version = (Select-String -Path Cargo.toml -Pattern '^version = "(.+)"').Matches[0].Groups[1].Value
$name = $version
$file = "Saganak-$version-$Arch"
$marks = @()
if (-not $env:SAGANAK_RELEASE) {
    $name = git rev-parse --short HEAD
    if (git status --porcelain --untracked-files=no) { $name += '-dirty' }
    $file = "Saganak-dev-$name"
    if ($Arch -ne 'x86_64') { $file += "-$Arch" }
    $marks = @("-dCommit=$name")
}
$env:SAGANAK_VERSION = $name
$env:SAGANAK_BUILD = if ((git rev-parse --is-shallow-repository) -eq 'false') { git rev-list --count HEAD } else { '' }
$profileName = if ($Quick) { 'quick' } else { 'release' }
$target = @{ x86_64 = 'x86_64-pc-windows-msvc'; arm64 = 'aarch64-pc-windows-msvc'; x86 = 'i686-pc-windows-msvc' }[$Arch]
$output = if ($Arch -eq 'x86_64') { "$root\target\$profileName" } else { "$root\target\$target\$profileName" }
$cross = if ($Arch -eq 'x86_64') { @() } else { @('--target', $target) }
cargo build --profile $profileName @cross -p saganak-desktop -p saganak-nmhost
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
$wix = if ($env:WIX_BIN) { $env:WIX_BIN } else { Split-Path (Get-Command candle.exe).Source -Parent }
$obj = Join-Path $root 'target\wix'
New-Item -ItemType Directory -Force $obj | Out-Null
& "$wix\candle.exe" -nologo -arch ($Arch -replace 'x86_64', 'x64') "-dVersion=$version" "-dBinDir=$output" $marks `
    "-dAssets=$root\crates\saganak-desktop\assets" "-dPictures=$root\crates\saganak-desktop\wix" -out "$obj\main.wixobj" crates\saganak-desktop\wix\main.wxs
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
& "$wix\light.exe" -nologo -sval -ext WixUIExtension -cultures:en-us -loc crates\saganak-desktop\wix\en-us.wxl `
    -out "target\$file.msi" "$obj\main.wixobj"
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
Get-Item "target\$file.msi"
