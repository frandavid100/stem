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
[DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr LoadKeyboardLayout(string id, uint flags);
[DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr window, int how);
[DllImport("user32.dll")] public static extern bool IsZoomed(IntPtr window);
[StructLayout(LayoutKind.Sequential)] public struct Box { public int Left, Top, Right, Bottom; }
[DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr window, out Box box);
[DllImport("user32.dll")] public static extern bool PostMessage(IntPtr window, uint message, IntPtr w, IntPtr l);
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
        # Antes de leer: si acaba justo después, queda otra vuelta para ver lo último que escribió.
        $ended = $Process.HasExited
        $text = (Get-Content "$logs/$Name.out.log" -Raw -ErrorAction SilentlyContinue) + ''
        if ($text.Contains('PAQUETE_BIEN')) { return $text }
        if ($ended) { break }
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
    $paper = if ($language -eq 'es_ES') { 'papel A4' } else { 'papel Letter' }
    if (!$text.Contains($paper)) { throw "Wrong paper with $language" }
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
# Con el teclado español, AltGr y E escriben un euro en A2: no es un atajo con Control y Alt.
$spanish = [Win.Api]::LoadKeyboardLayout('0000040a', 0)
[Win.Api]::PostMessage($p.MainWindowHandle, 0x50, [IntPtr]::Zero, $spanish) | Out-Null
Start-Sleep 1
[Win.Api]::keybd_event(0xA5, 0x38, 1, [UIntPtr]::Zero)
[Win.Api]::keybd_event(0x45, 0x12, 0, [UIntPtr]::Zero)
[Win.Api]::keybd_event(0x45, 0x12, 2, [UIntPtr]::Zero)
[Win.Api]::keybd_event(0xA5, 0x38, 3, [UIntPtr]::Zero)
Start-Sleep 1
[System.Windows.Forms.SendKeys]::SendWait('{ENTER}')
Start-Sleep 1
Save-Screen 'typed'
# Lo que dice un lector de pantalla: la celda elegida, también al moverse.
$reader = & "$PSScriptRoot/test_reader.ps1" $p.MainWindowHandle '^A\d+, '
Write-Output "Screen reader: $($reader.All)"
[System.Windows.Forms.SendKeys]::SendWait('{RIGHT}')
$row = [regex]::Match($reader.Found, '\d+').Value
Write-Output "After moving: $((& "$PSScriptRoot/test_reader.ps1" $p.MainWindowHandle "^B$row, ").Found)"
Get-Content "$logs/system.out.log" -Encoding utf8 | Where-Object { $_ -like 'tecla*' }
$book = (Get-ChildItem "$logs/system/*.xlsx").FullName
$before = (Get-FileHash $book).Hash
[System.Windows.Forms.SendKeys]::SendWait('^s')
Start-Sleep 2
Save-Screen 'saved'
if ((Get-FileHash $book).Hash -eq $before) { throw 'Typing and Ctrl+S did not change the file' }
Copy-Item $book "$env:RUNNER_TEMP/$kind.zip"
Expand-Archive "$env:RUNNER_TEMP/$kind.zip" "$env:RUNNER_TEMP/$kind-book"
$inside = Get-ChildItem "$env:RUNNER_TEMP/$kind-book/xl" -Recurse -Filter '*.xml' | Get-Content -Raw -Encoding utf8
if (!($inside -match '>6\*7<')) { throw 'The formula is not in the saved file' }
if (!($inside -match '>€<')) { throw 'AltGr+E did not write a euro sign' }
if (Get-ChildItem "$logs/system" -Force -Filter '*.tmp') { throw 'A temporary file was left behind' }
# Maximizar desde fuera, como con la barra de tareas, y ocultar el panel: sigue maximizada.
function Get-Size {
    $box = [Win.Api+Box]::new()
    [Win.Api]::GetWindowRect($p.MainWindowHandle, [ref]$box) | Out-Null
    "$($box.Right - $box.Left)x$($box.Bottom - $box.Top)"
}
$normal = Get-Size
[Win.Api]::ShowWindow($p.MainWindowHandle, 3) | Out-Null
Start-Sleep 1
$large = Get-Size
foreach ($i in 1..2) {
    [System.Windows.Forms.SendKeys]::SendWait('{F9}')
    Start-Sleep 1
    Write-Output "maximized: normal $normal, large $large, after F9 $(Get-Size), zoomed $([Win.Api]::IsZoomed($p.MainWindowHandle))"
    if ((Get-Size) -ne $large) { throw 'The window did not stay maximized' }
}
Save-Screen 'maximized'
[Win.Api]::ShowWindow($p.MainWindowHandle, 9) | Out-Null
Start-Sleep 1
Write-Output "restored: $(Get-Size)"
if ((Get-Size) -eq $large) { throw 'The window did not go back to its size' }
# La revisión ortográfica, con su tecla.
[System.Windows.Forms.SendKeys]::SendWait('{F7}')
Start-Sleep 3
Save-Screen 'spelling'
[System.Windows.Forms.SendKeys]::SendWait('^p')
Start-Sleep 5
Save-Screen 'print'
if (!(Get-ChildItem "$env:TEMP/stem-print" -Recurse -Filter '*.pdf')) { throw 'Print did not prepare the PDF' }
if ($p.HasExited) { throw 'Stem closed by itself' }
# El navegador que ha abierto el PDF taparía la prueba siguiente.
if ($env:CI) { Get-Process msedge -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue }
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
