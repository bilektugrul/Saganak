# Installs the latest release, updates it with the MSI in target, then with a copy of that under another product code,
# and checks that the second update leaves the shortcuts alone and that the data goes into the app's folder. Then
# installs it into another folder and uninstalls it, once keeping the data and once deleting it. Leaves pictures of the
# windows in target\pictures. Changes the user's installed Sağanak: only for GitHub's machines.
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
$folder = "$env:LOCALAPPDATA\Saganak"
$exe = "$folder\Saganak.exe"
$earlier = "$env:APPDATA\Saganak"
$links = 'Desktop', 'Programs' | ForEach-Object { Join-Path ([Environment]::GetFolderPath($_)) "Sa$([char]0x11F)anak.lnk" }
$installed = ''

function Install-Msi($msi, $more = @()) {
    $log = "$root\target\msi.log"
    $options = @('/i', "`"$msi`"", '/qn', '/l*v', "`"$log`"") + $more
    $setup = Start-Process msiexec -ArgumentList $options -Wait -PassThru
    if ($setup.ExitCode -ne 0) {
        Get-Content $log -Tail 60
        throw "$msi ended with $($setup.ExitCode)"
    }
    $codes = @($installer.RelatedProducts('{118c6827-548b-415d-b37f-7cf07d4f5857}'))
    "$(Split-Path $msi -Leaf): $codes $($codes | ForEach-Object { $installer.ProductInfo($_, 'InstalledProductName') })"
    if ($codes.Count -ne 1) { throw "$($codes.Count) versions are installed" }
    if ($codes[0] -eq $script:installed) { throw 'It is the same product, not an update' }
    $script:installed = $codes[0]
    foreach ($path in @($exe, "$folder\saganak-nmhost.exe") + $links) {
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

function Start-App {
    $app = Start-Process $exe -ArgumentList '--background' -PassThru
    Start-Sleep 10
    if ($app.HasExited) { throw "Saganak ended with $($app.ExitCode)" }
    $app.Kill()
    $app.WaitForExit()
}

Add-Type -AssemblyName System.Windows.Forms, System.Drawing
$shell = New-Object -ComObject WScript.Shell
New-Item -ItemType Directory -Force "$root\target\pictures" | Out-Null

function Save-Screen($name) {
    $area = [Windows.Forms.Screen]::PrimaryScreen.Bounds
    $picture = New-Object Drawing.Bitmap $area.Width, $area.Height
    $graphics = [Drawing.Graphics]::FromImage($picture)
    $graphics.CopyFromScreen($area.Location, [Drawing.Point]::Empty, $area.Size)
    $picture.Save("$root\target\pictures\$name.png")
    $graphics.Dispose()
    $picture.Dispose()
}

# The pages of the installer up to the one with the folder.
function Show-Installer($msi, $name) {
    $setup = Start-Process msiexec -ArgumentList '/i', "`"$msi`"" -PassThru
    Start-Sleep 8
    $null = $shell.AppActivate($setup.Id)
    Save-Screen "$name-1"
    [Windows.Forms.SendKeys]::SendWait('{ENTER}')
    Start-Sleep 2
    Save-Screen "$name-2"
    if (-not $setup.HasExited) { $setup.Kill() }
    $setup.WaitForExit()
}

function Uninstall-App($keys, $name) {
    $setup = Start-Process msiexec -ArgumentList '/x', $installed, '/qb!-', '/l*v', "`"$root\target\uninstall.log`"" -PassThru
    $asking = $null
    foreach ($try in 1..60) {
        $asking = Get-Process Saganak -ErrorAction SilentlyContinue | Where-Object { $_.MainWindowHandle -ne 0 }
        if ($asking) { break }
        Start-Sleep 1
    }
    if (-not $asking) { Get-Content "$root\target\uninstall.log" -Tail 60; throw 'Nothing was asked' }
    Start-Sleep 2
    $null = $shell.AppActivate($asking.Id)
    foreach ($key in $keys) {
        [Windows.Forms.SendKeys]::SendWait($key)
        Start-Sleep -Milliseconds 300
    }
    Save-Screen $name
    if ($keys) { [Windows.Forms.SendKeys]::SendWait('{TAB}{ENTER}') } else { $null = $asking.CloseMainWindow() }
    if (-not $setup.WaitForExit(90000)) { Save-Screen "$name-stuck"; throw 'The uninstall did not end' }
    if ($setup.ExitCode -ne 0) { throw "The uninstall ended with $($setup.ExitCode)" }
    foreach ($path in @($exe) + $links) { if (Test-Path $path) { throw "$path is still there" } }
    foreach ($key in 'Software\Classes\CLSID\{4F131E27-CA75-464B-A8CD-D09CA2E26532}', 'Software\Mozilla\NativeMessagingHosts\dev.saganak') {
        if (Test-Path "HKCU:\$key") { throw "$key is still there" }
    }
}

function Get-Marks {
    foreach ($link in $links) { "$((Get-FileHash $link).Hash) $((Get-Item $link).LastWriteTimeUtc.Ticks)" }
}

Show-Installer $new 'install'
Install-Msi $old
Get-Icons
Start-App
if (-not (Test-Path "$earlier\saganak.db")) { throw 'The old version kept no data' }
Set-Content "$earlier\devices-test.json" 'mine'
New-Item -ItemType Directory -Force "$earlier\extension\chromium" | Out-Null
Install-Msi $new
$version = (Get-FileHash $exe).Hash
Get-Icons
Start-App
foreach ($file in 'saganak.db', 'devices-test.json') {
    if (-not (Test-Path "$folder\UserData\$file")) { throw "$file did not come along" }
}
$stayed = @(Get-ChildItem $earlier -Force | ForEach-Object Name)
if ("$stayed" -ne 'extension') { throw "Left in the old place: $stayed" }
$icons = @(Get-Icons)
$icons
if (@($icons | Where-Object { $_ -notlike '*Saganak.exe,0' }).Count) { throw 'A shortcut still has the old icon' }
$before = @(Get-Marks)
Install-Msi $again
if (Compare-Object $before @(Get-Marks)) { throw 'The update wrote the shortcuts again' }
if ((Get-FileHash $exe).Hash -ne $version) { throw 'The program changed' }
'The shortcuts stayed as they were'

$third = "$root\target\third.msi"
New-Update $new $third
$before = $folder
$folder = "$(if (Test-Path D:\) { 'D:' } else { 'C:' })\Another place\Saganak"
$exe = "$folder\Saganak.exe"
Install-Msi $third "INSTALLDIR=`"$folder`""
if (Test-Path "$before\Saganak.exe") { throw 'The old program is still there' }
foreach ($link in $links) {
    $copy = "$root\target\link.lnk"
    Copy-Item $link $copy -Force
    $target = $shell.CreateShortcut($copy).TargetPath
    if ($target -ne $exe) { throw "$link starts $target" }
}
Start-App
if (-not (Test-Path "$folder\UserData\devices-test.json")) { throw 'The data did not follow' }
if (Test-Path $before) { throw "$before is still there: $(Get-ChildItem $before -Recurse -Name)" }
'The program and its data went to another folder'

$fourth = "$root\target\fourth.msi"
New-Update $new $fourth
Show-Installer $fourth 'update'
Install-Msi $fourth
'An update stayed in that folder'

Uninstall-App @() 'uninstall-kept'
if (-not (Test-Path "$folder\UserData\saganak.db")) { throw 'The data was deleted without a word' }
'The data was kept'

$folder = "$env:LOCALAPPDATA\Saganak"
$exe = "$folder\Saganak.exe"
Install-Msi $new
Start-App
if (-not (Test-Path "$folder\UserData\devices-test.json")) { throw 'The kept data was not found again' }
Remove-Item "$folder\UserData\devices-test.json"
Uninstall-App @('{TAB}', ' ', '{TAB}', ' ', '{TAB}', ' ', '{TAB}', ' ') 'uninstall-deleted'
foreach ($path in $folder, $earlier) {
    if (Test-Path $path) { throw "$path is still there: $(Get-ChildItem $path -Recurse -Name)" }
}
if (Get-ItemProperty HKCU:\Software\Saganak -Name DataDir -ErrorAction SilentlyContinue) { throw 'The data folder is still named' }
'Nothing was left'
