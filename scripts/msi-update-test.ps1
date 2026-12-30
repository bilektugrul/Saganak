# Installs the latest release, updates it with the MSI in target twice and checks that the second update leaves the
# shortcuts alone. Changes the user's installed Sağanak: only for GitHub's machines.
$ErrorActionPreference = 'Stop'
if (-not $env:GITHUB_ACTIONS) { throw 'Only for GitHub Actions' }
$root = Split-Path $PSScriptRoot -Parent
$new = (Get-Item "$root\target\Saganak-*.msi")[0].FullName
$again = "$root\target\wix\again.msi"
& "$env:WIX_BIN\light.exe" -nologo -sval -out $again "$root\target\wix\main.wixobj"
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
gh release download --repo $env:GITHUB_REPOSITORY --pattern 'Saganak-*-x86_64.msi' --dir "$root\target\old"
$old = (Get-Item "$root\target\old\*.msi")[0].FullName
$exe = "$env:LOCALAPPDATA\Saganak\Saganak.exe"
$links = 'Desktop', 'Programs' | ForEach-Object { Join-Path ([Environment]::GetFolderPath($_)) "Sa$([char]0x11F)anak.lnk" }

$installed = ''
function Install-Msi($msi) {
    $setup = Start-Process msiexec -ArgumentList '/i', "`"$msi`"", '/qn' -Wait -PassThru
    if ($setup.ExitCode -ne 0) { throw "$msi ended with $($setup.ExitCode)" }
    $kept = Get-ChildItem HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall |
        Get-ItemProperty | Where-Object { $_.Publisher -eq 'Saganak' }
    "$(Split-Path $msi -Leaf): $(@($kept).Count) installed, $($kept.DisplayName)"
    if (@($kept).Count -ne 1) { throw 'The old version is still there' }
    if ($kept.PSChildName -eq $script:installed) { throw 'It is the same product, not an update' }
    $script:installed = $kept.PSChildName
    foreach ($path in @($exe, "$env:LOCALAPPDATA\Saganak\saganak-nmhost.exe") + $links) {
        if (-not (Test-Path $path)) { throw "$path is gone" }
    }
}

function Get-Icons {
    $shell = New-Object -ComObject WScript.Shell
    foreach ($link in $links) { $shell.CreateShortcut($link).IconLocation }
}

Install-Msi $old
Install-Msi $new
Get-Icons
$app = Start-Process $exe -ArgumentList '--background' -PassThru
Start-Sleep 10
if ($app.HasExited) { throw "Saganak ended with $($app.ExitCode)" }
$app.Kill()
$app.WaitForExit()
$icons = Get-Icons
$icons
if (@($icons | Where-Object { $_ -notlike '*Saganak.exe,0' }).Count) { throw 'A shortcut still has the old icon' }
$before = $links | ForEach-Object { (Get-FileHash $_).Hash + (Get-Item $_).LastWriteTimeUtc.Ticks }
Install-Msi $again
$after = $links | ForEach-Object { (Get-FileHash $_).Hash + (Get-Item $_).LastWriteTimeUtc.Ticks }
if (Compare-Object $before $after) { throw 'The update wrote the shortcuts again' }
