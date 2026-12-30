# Installs the latest release, updates it with the MSI in target, then with a copy of that under another product code,
# and checks that the second update leaves the shortcuts alone. Changes the user's installed Sağanak: only for GitHub's
# machines.
param([switch]$OnlyCopy)
$ErrorActionPreference = 'Stop'
if (-not $OnlyCopy -and -not $env:GITHUB_ACTIONS) { throw 'Only for GitHub Actions' }
$root = Split-Path $PSScriptRoot -Parent
$new = @(Get-Item "$root\target\Saganak-*.msi")[0].FullName
$again = "$root\target\again.msi"
$installer = New-Object -ComObject WindowsInstaller.Installer

function New-Update($from, $to) {
    Copy-Item $from $to -Force
    $database = $installer.OpenDatabase($to, 1)
    $code = [guid]::NewGuid().ToString().ToUpper()
    $view = $database.OpenView("UPDATE ``Property`` SET ``Value`` = '{$code}' WHERE ``Property`` = 'ProductCode'")
    $null = $view.Execute()
    $null = $view.Close()
    $summary = $database.SummaryInformation(1)
    $summary.Property(9) = "{$([guid]::NewGuid().ToString().ToUpper())}"
    $summary.Persist()
    $database.Commit()
    foreach ($object in $view, $summary, $database) {
        $null = [Runtime.InteropServices.Marshal]::FinalReleaseComObject($object)
    }
}

New-Update $new $again
if ($OnlyCopy) { return }
gh release download --repo $env:GITHUB_REPOSITORY --pattern 'Saganak-*-x86_64.msi' --dir "$root\target\old"
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
$old = @(Get-Item "$root\target\old\*.msi")[0].FullName
$exe = "$env:LOCALAPPDATA\Saganak\Saganak.exe"
$links = 'Desktop', 'Programs' | ForEach-Object { Join-Path ([Environment]::GetFolderPath($_)) "Sa$([char]0x11F)anak.lnk" }
$installed = ''

function Install-Msi($msi) {
    $log = "$root\target\msi.log"
    $setup = Start-Process msiexec -ArgumentList '/i', "`"$msi`"", '/qn', '/l*v', "`"$log`"" -Wait -PassThru
    if ($setup.ExitCode -ne 0) {
        Get-Content $log -Tail 60
        throw "$msi ended with $($setup.ExitCode)"
    }
    $codes = @($installer.RelatedProducts('{118c6827-548b-415d-b37f-7cf07d4f5857}'))
    "$(Split-Path $msi -Leaf): $codes $($codes | ForEach-Object { $installer.ProductInfo($_, 'InstalledProductName') })"
    if ($codes.Count -ne 1) { throw "$($codes.Count) versions are installed" }
    if ($codes[0] -eq $script:installed) { throw 'It is the same product, not an update' }
    $script:installed = $codes[0]
    foreach ($path in @($exe, "$env:LOCALAPPDATA\Saganak\saganak-nmhost.exe") + $links) {
        if (-not (Test-Path $path)) { throw "$path is gone" }
    }
}

function Get-Icons {
    $shell = New-Object -ComObject WScript.Shell
    # It can't open a name with letters outside the system's code page.
    $copy = "$root\target\link.lnk"
    foreach ($link in $links) {
        Copy-Item $link $copy -Force
        $shell.CreateShortcut($copy).IconLocation
    }
}

function Get-Marks {
    foreach ($link in $links) { "$((Get-FileHash $link).Hash) $((Get-Item $link).LastWriteTimeUtc.Ticks)" }
}

Install-Msi $old
Get-Icons
Install-Msi $new
$version = (Get-FileHash $exe).Hash
Get-Icons
$app = Start-Process $exe -ArgumentList '--background' -PassThru
Start-Sleep 10
if ($app.HasExited) { throw "Saganak ended with $($app.ExitCode)" }
$app.Kill()
$app.WaitForExit()
$icons = @(Get-Icons)
$icons
if (@($icons | Where-Object { $_ -notlike '*Saganak.exe,0' }).Count) { throw 'A shortcut still has the old icon' }
$before = @(Get-Marks)
Install-Msi $again
if (Compare-Object $before @(Get-Marks)) { throw 'The update wrote the shortcuts again' }
if ((Get-FileHash $exe).Hash -ne $version) { throw 'The program changed' }
'The shortcuts stayed as they were'
