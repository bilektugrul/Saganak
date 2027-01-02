# Installs 0.9.0, updates it with the MSI in target, then with a copy of that under another product code,
# and checks that the second update leaves the shortcuts alone and that the data goes into the app's folder. Then
# installs it into another folder and uninstalls it, once keeping the data and once deleting it, and uses the setup
# program for a new install, an update, the same version again and as the app starts it to update itself. Leaves pictures of the windows in target\pictures. Changes the user's installed Sağanak: only for GitHub's machines.
param([switch]$OnlyCopy)
$ErrorActionPreference = 'Stop'
if (-not $OnlyCopy -and -not $env:GITHUB_ACTIONS) { throw 'Only for GitHub Actions' }
$root = Split-Path $PSScriptRoot -Parent
$new = @(Get-Item "$root\target\Saganak-*.msi")[0].FullName
$program = "$root\target\$(Split-Path $new -Leaf)" -replace '\\Saganak-([^\\]+)\.msi$', '\Saganak-Setup-$1.exe'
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
# The last release that came as an MSI.
gh release download v0.9.0 --repo $env:GITHUB_REPOSITORY --pattern 'Saganak-*-x86_64.msi' --dir "$root\target\old"
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
$old = @(Get-Item "$root\target\old\*.msi")[0].FullName
$folder = "$env:LOCALAPPDATA\Saganak"
$exe = "$folder\Saganak.exe"
$earlier = "$env:APPDATA\Saganak"
$links = 'Desktop', 'Programs' | ForEach-Object { Join-Path ([Environment]::GetFolderPath($_)) "Sa$([char]0x11F)anak.lnk" }
$installed = ''
$runtime = 'msvcp140.dll', 'vcruntime140.dll', 'vcruntime140_1.dll'

# This machine has the Visual C++ runtime of its own, so a program starts here without the files it should bring.
function Assert-Runtime($place, $process) {
    foreach ($name in $runtime) { if (-not (Test-Path "$place\$name")) { throw "$place has no $name" } }
    if (-not $process) { return }
    $used = @($process.Modules | Where-Object ModuleName -eq 'vcruntime140.dll').FileName
    # Only the last folder, as the one for temporary files has a short name here too.
    if ("$used" -notlike "*\$(Split-Path $place -Leaf)\vcruntime140.dll") { throw "$($process.Path) uses '$used'" }
}

function Install-Msi($msi, $more = @(), $brings = $true) {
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
    if ($brings) { Assert-Runtime $folder }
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

$entry = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Saganak'

function Wait-For($what, $seconds, $test) {
    foreach ($try in 1..($seconds * 4)) {
        $found = & $test
        if ($found) { return $found }
        Start-Sleep -Milliseconds 250
    }
    Save-Screen 'stuck'
    Copy-Item "$env:TEMP\Saganak-*.log" "$root\target"
    throw "Waited $seconds seconds for $what"
}

function Send-Keys($keys) {
    foreach ($key in $keys) {
        [Windows.Forms.SendKeys]::SendWait($key)
        Start-Sleep -Milliseconds 300
    }
}

# As Windows does it from the list of installed apps.
function Uninstall-App($keys, $name) {
    $listed = Get-ItemProperty $entry
    "$($listed.DisplayName) $($listed.DisplayVersion), $($listed.EstimatedSize) KB: $($listed.UninstallString)"
    if ($listed.UninstallString -ne "`"$exe`" --uninstall") { throw 'The entry starts something else' }
    Start-Process $exe -ArgumentList '--uninstall'
    $asking = Wait-For 'the uninstall window' 60 {
        Get-Process Saganak -ErrorAction SilentlyContinue | Where-Object { $_.MainWindowHandle -ne 0 -and $_.Path -like '*Saganak-uninstall-*' }
    }
    $copy = Split-Path $asking.Path
    Start-Sleep 2
    Assert-Runtime $copy $asking
    $null = $shell.AppActivate($asking.Id)
    Send-Keys $keys
    Save-Screen "$name-1"
    Send-Keys '{TAB}', '{TAB}', '{ENTER}'
    Start-Sleep -Milliseconds 700
    Save-Screen "$name-2"
    $null = Wait-For 'the end of the uninstall' 90 { -not (Test-Path $entry) -and -not (Test-Path $exe) }
    Start-Sleep 3
    Save-Screen "$name-3"
    $null = $shell.AppActivate($asking.Id)
    Send-Keys '{ENTER}'
    if (-not $asking.WaitForExit(15000)) { Save-Screen "$name-stuck"; throw 'The window did not close' }
    $null = Wait-For 'the copy to go' 20 { -not (Test-Path $copy) }
    if (@($installer.RelatedProducts('{118c6827-548b-415d-b37f-7cf07d4f5857}')).Count) { throw 'It is still installed' }
    foreach ($path in @($exe) + $links + ($runtime | ForEach-Object { "$folder\$_" })) { if (Test-Path $path) { throw "$path is still there" } }
    foreach ($key in 'Software\Classes\CLSID\{4F131E27-CA75-464B-A8CD-D09CA2E26532}', 'Software\Mozilla\NativeMessagingHosts\dev.saganak') {
        if (Test-Path "HKCU:\$key") { throw "$key is still there" }
    }
}

# The program people download only brings the real setup, which it starts from a new folder.
function Start-Setup($options) {
    $starter = if ($options) { Start-Process $program -ArgumentList $options -PassThru } else { Start-Process $program -PassThru }
    # Without it Windows forgets the exit code.
    $null = $starter.Handle
    $starter
}

function Get-Setup($starter) {
    Get-CimInstance Win32_Process -Filter "ParentProcessId = $($starter.Id)" |
        ForEach-Object { Get-Process -Id $_.ProcessId -ErrorAction SilentlyContinue } | Where-Object { $_.MainWindowHandle -ne 0 }
}

function Assert-Ended($starter) {
    if ($starter.ExitCode -ne 0) { throw "The setup ended with $($starter.ExitCode)" }
    $left = @(Get-Item "$env:TEMP\Saganak-setup-*")
    if ($left.Count) { throw "The setup left $left" }
}

# Goes through the setup program: $keys on its first page, then Enter there and on its last one.
function Use-Setup($name, $keys = @()) {
    $starter = Start-Setup
    $setup = Wait-For 'the setup window' 60 { Get-Setup $starter }
    Start-Sleep 2
    Assert-Runtime (Split-Path $setup.Path) $setup
    $null = $shell.AppActivate($setup.Id)
    Send-Keys $keys
    Save-Screen "$name-1"
    $since = Get-Date
    Send-Keys '{ENTER}'
    foreach ($shot in 2..4) { Start-Sleep -Milliseconds 600; Save-Screen "$name-$shot" }
    $null = Wait-For 'the end of the setup' 120 {
        $log = Get-Item "$env:TEMP\Saganak-setup.log" -ErrorAction SilentlyContinue
        $log -and $log.LastWriteTime -gt $since -and -not (Test-Path "$env:TEMP\Saganak-setup-$($setup.Id)")
    }
    Start-Sleep 3
    Save-Screen "$name-5"
    if (-not (Test-Path $exe)) { throw 'The setup installed nothing' }
    $null = $shell.AppActivate($setup.Id)
    Send-Keys '{ENTER}'
    if (-not $starter.WaitForExit(15000)) { Save-Screen "$name-stuck"; throw 'The setup did not close' }
    Assert-Ended $starter
    # The box to open the app was left ticked.
    $null = Wait-For 'the app' 30 { Get-Process Saganak -ErrorAction SilentlyContinue | Where-Object { $_.MainWindowHandle -ne 0 } }
    $codes = @($installer.RelatedProducts('{118c6827-548b-415d-b37f-7cf07d4f5857}'))
    if ($codes.Count -ne 1) { throw "$($codes.Count) versions are installed" }
    $script:installed = $codes[0]
}

function Get-Marks {
    foreach ($link in $links) { "$((Get-FileHash $link).Hash) $((Get-Item $link).LastWriteTimeUtc.Ticks)" }
}

Show-Installer $new 'install'
Install-Msi $old -brings $false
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

Uninstall-App @('{TAB}', '{TAB}', '{TAB}', '{TAB}') 'uninstall-kept'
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

$desktop = $links[0]
# Past the folder and its button, then on to Install: no shortcut on the desktop, but a start with Windows.
Use-Setup 'setup-new' @('{TAB}', '{TAB}', '{TAB}', ' ', '{TAB}', ' ', '{TAB}')
if (Test-Path $desktop) { throw 'The shortcut nobody wanted is there' }
if (-not (Test-Path $links[1])) { throw 'The start menu has no shortcut' }
$run = (Get-ItemProperty HKCU:\Software\Microsoft\Windows\CurrentVersion\Run)."Sa$([char]0x11F)anak"
if ($run -ne "`"$exe`" --background") { throw "Windows starts $run" }
'The setup installed it, without a shortcut on the desktop'

$first = $installed
$open = Get-Process Saganak | Where-Object { $_.Path -eq $exe }
Use-Setup 'setup-same'
if ($installed -ne $first) { throw 'The same version became another product' }
if (-not $open.HasExited) { throw 'The setup left the old copy running' }
'The same version was installed again'

Get-Process Saganak | Where-Object { $_.Path -eq $exe } | Stop-Process -Force
Start-Sleep 2
$other = "$root\target\other.msi"
New-Update $new $other
$setup = Start-Process msiexec -ArgumentList '/i', "`"$other`"", '/qn' -Wait -PassThru
if ($setup.ExitCode -ne 0) { throw "The update ended with $($setup.ExitCode)" }
if (Test-Path $desktop) { throw 'An update brought the shortcut back' }
Start-Process $exe
Start-Sleep 8
Use-Setup 'setup-update'
if ($installed -ne $first) { throw 'The setup did not replace the other build' }
if (Test-Path $desktop) { throw 'The setup brought the shortcut back in an update' }
if (-not (Test-Path "$folder\UserData\saganak.db")) { throw 'The data is gone' }
'The setup updated a running Saganak'

Get-Process Saganak | Where-Object { $_.Path -eq $exe } | Stop-Process -Force
Start-Sleep 2
New-Update $new $other
$setup = Start-Process msiexec -ArgumentList '/i', "`"$other`"", '/qn' -Wait -PassThru
if ($setup.ExitCode -ne 0) { throw "The update ended with $($setup.ExitCode)" }
$running = Start-Process $exe -PassThru
Start-Sleep 8
$starter = Start-Setup '--update', 'tr', 'AMOLED'
$null = Wait-For 'the setup window' 60 { $starter.HasExited -or (Get-Setup $starter) }
foreach ($shot in 1..4) { Start-Sleep -Milliseconds 600; Save-Screen "self-update-$shot" }
if (-not $starter.WaitForExit(120000)) { Save-Screen 'self-update-stuck'; throw 'The setup did not go by itself' }
Assert-Ended $starter
if (-not $running.HasExited) { throw 'The old copy is still running' }
$null = Wait-For 'the app' 30 { Get-Process Saganak -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $exe -and $_.MainWindowHandle -ne 0 } }
Save-Screen 'self-update-5'
$codes = @($installer.RelatedProducts('{118c6827-548b-415d-b37f-7cf07d4f5857}'))
if ("$codes" -ne $first) { throw "Installed after the update: $codes" }
if (-not (Test-Path "$folder\UserData\saganak.db")) { throw 'The data is gone' }
'The setup updated by itself and opened Saganak again'
