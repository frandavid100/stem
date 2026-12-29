# Prueba el paquete en un Windows sin GTK ni MSYS2: el ZIP o, con -Installer, el instalador.
param([switch]$Installer)
$ErrorActionPreference = 'Stop'
$output = Join-Path (Split-Path $PSScriptRoot -Parent) 'dist/windows'
$version = (Get-Content "$output/version.txt").Trim()
$kind = if ($Installer) { 'installed' } else { 'portable' }
$logs = New-Item "$output/logs/$kind" -ItemType Directory -Force
$stage = Join-Path $env:RUNNER_TEMP "Stem ñ $kind"
if ($Installer) {
    $p = Start-Process "$output/Stem-$version-x86_64-setup.exe" -ArgumentList '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART', "/DIR=`"$stage`"" -PassThru -Wait
    if ($p.ExitCode -ne 0) { throw "Installer exit code: $($p.ExitCode)" }
    $types = (Get-Item 'HKCU:\Software\Classes\Applications\stem.exe\SupportedTypes').GetValueNames()
    if ('.xlsx' -notin $types) { throw 'Stem is missing from Open with' }
} else {
    Expand-Archive "$output/Stem-$version-x86_64-portable.zip" $stage
    $stage = Join-Path $stage "Stem-$version-x86_64"
}
$env:PATH = "$env:SystemRoot\system32;$env:SystemRoot"
$exe = Join-Path $stage 'bin/stem.exe'

Add-Type -AssemblyName System.Windows.Forms, System.Drawing
Add-Type -Namespace Win -Name Api -MemberDefinition @'
[DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr window);
[DllImport("user32.dll")] public static extern void keybd_event(byte key, byte scan, uint flags, UIntPtr extra);
[DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
'@
[Win.Api]::SetProcessDPIAware() | Out-Null
function Save-Screen([string]$Name) {
    $size = [System.Windows.Forms.SystemInformation]::PrimaryMonitorSize
    $image = [System.Drawing.Bitmap]::new($size.Width, $size.Height)
    [System.Drawing.Graphics]::FromImage($image).CopyFromScreen(0, 0, 0, 0, $size)
    $image.Save("$logs/$Name.png")
}
function Wait-Marker($Process, [string]$Name) {
    for ($i = 0; $i -lt 120; $i++) {
        Start-Sleep -Milliseconds 500
        $text = (Get-Content "$logs/$Name.out.log" -Raw -ErrorAction SilentlyContinue) + ''
        if ($text.Contains('PAQUETE_BIEN')) { return $text }
        if ($Process.HasExited) { break }
    }
    Save-Screen "$Name-failed"
    Get-Content "$logs/$Name.out.log", "$logs/$Name.err.log" | Out-Host
    throw "$Name did not finish"
}
foreach ($language in 'en_US', 'es_ES') {
    $env:LANGUAGE = $language
    $env:LC_ALL = "$language.UTF-8"
    $env:STEM_CHECK_PACKAGE = (New-Item "$logs/$language ñ" -ItemType Directory -Force).FullName
    $p = Start-Process $exe -RedirectStandardOutput "$logs/$language.out.log" -RedirectStandardError "$logs/$language.err.log" -PassThru
    $text = Wait-Marker $p $language
    if (!$p.WaitForExit(20000)) { $p.Kill(); throw 'Stem did not close' }
    Get-Content "$logs/$language.out.log", "$logs/$language.err.log" -Encoding utf8
    $spanish = if ($language -eq 'es_ES') { 'true' } else { 'false' }
    if (!$text.Contains(" $spanish, regi")) { throw "Wrong language with $language" }
}
# Sin variables, como al abrirla desde el menú: región e idioma salen de Windows.
Remove-Item Env:LANGUAGE, Env:LC_ALL
$env:STEM_CHECK_STAY = '1'
$env:STEM_CHECK_PACKAGE = (New-Item "$logs/system" -ItemType Directory -Force).FullName
$p = Start-Process $exe -RedirectStandardOutput "$logs/system.out.log" -RedirectStandardError "$logs/system.err.log" -PassThru
Wait-Marker $p 'system'
Start-Sleep 2
$p.Refresh()
[Win.Api]::SetForegroundWindow($p.MainWindowHandle) | Out-Null
Start-Sleep 1
Save-Screen 'window'
# Teclas de verdad: una fórmula en A1, y Ctrl+S sobre el libro que ha abierto la comprobación.
[System.Windows.Forms.SendKeys]::SendWait('=6*7{ENTER}')
Start-Sleep 1
Save-Screen 'typed'
$book = (Get-ChildItem "$logs/system/*.xlsx").FullName
$before = (Get-FileHash $book).Hash
[System.Windows.Forms.SendKeys]::SendWait('^s')
Start-Sleep 2
Save-Screen 'saved'
if ((Get-FileHash $book).Hash -eq $before) { throw 'Typing and Ctrl+S did not change the file' }
if (Get-ChildItem "$logs/system" -Force -Filter '*.tmp') { throw 'A temporary file was left behind' }
if ($p.HasExited) { throw 'Stem closed by itself' }
$p.CloseMainWindow() | Out-Null
if (!$p.WaitForExit(20000)) { Save-Screen 'not-closed'; $p.Kill(); throw 'Stem did not close its window' }
Get-Content "$logs/system.err.log"
if ($Installer) {
    $p = Start-Process "$stage/unins000.exe" -ArgumentList '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART' -PassThru -Wait
    Start-Sleep 2
    if ($p.ExitCode -ne 0 -or (Test-Path $exe)) { throw 'Uninstall failed' }
    if (Test-Path 'HKCU:\Software\Classes\Applications\stem.exe') { throw 'The uninstaller left registry entries' }
}
Write-Output "WINDOWS_${kind}_OK"
