# Instala en esta máquina el paquete de la Microsoft Store, como lo haría Windows, y usa Stem en él.
# Solo para máquinas de usar y tirar: acepta un certificado de prueba y teclea en el escritorio. Sigue al de Leaf.
param([string]$Output = "$PSScriptRoot/../dist/store")
$ErrorActionPreference = 'Stop'
$Output = (Resolve-Path $Output).Path
$info = Get-Content "$Output/package.json" -Raw | ConvertFrom-Json
$logs = (New-Item "$Output/logs" -ItemType Directory -Force).FullName
$kit = (Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin\10.*\x64\signtool.exe" |
    Sort-Object { [version]$_.Directory.Parent.Name } | Select-Object -Last 1).FullName

# Se firma una copia: el paquete para la tienda va sin firmar.
$signed = Join-Path $env:RUNNER_TEMP 'stem-signed.msix'
Copy-Item "$Output/$($info.file)" $signed -Force
$certificate = New-SelfSignedCertificate -Type Custom -Subject $info.publisher -KeyUsage DigitalSignature `
    -CertStoreLocation Cert:\CurrentUser\My -TextExtension @('2.5.29.37={text}1.3.6.1.5.5.7.3.3', '2.5.29.19={text}')
$public = Join-Path $env:RUNNER_TEMP 'stem-test.cer'
Export-Certificate -Cert $certificate -FilePath $public | Out-Null
Import-Certificate -FilePath $public -CertStoreLocation Cert:\LocalMachine\TrustedPeople | Out-Null
& $kit sign /fd SHA256 /sha1 $certificate.Thumbprint $signed
if ($LASTEXITCODE -ne 0) { throw 'Test signature failed' }

Import-Module Appx -UseWindowsPowerShell -WarningAction SilentlyContinue
Add-AppxPackage $signed
$installed = Get-AppxPackage $info.identityName
if (!$installed) { throw 'The package is not installed' }
$family = $installed.PackageFamilyName
$private = Join-Path $env:LOCALAPPDATA "Packages\$family\LocalCache"
Write-Output "Installed $($installed.PackageFullName)"

Add-Type -AssemblyName System.Windows.Forms, System.Drawing
function Save-Screen([string]$Name) {
    $bounds = [Windows.Forms.Screen]::PrimaryScreen.Bounds
    $image = [Drawing.Bitmap]::new($bounds.Width, $bounds.Height)
    [Drawing.Graphics]::FromImage($image).CopyFromScreen($bounds.Location, [Drawing.Point]::Empty, $bounds.Size)
    $image.Save("$logs/$Name.png")
}
function Wait-For([scriptblock]$Condition, [string]$What, [int]$Seconds = 60) {
    $end = (Get-Date).AddSeconds($Seconds)
    while ((Get-Date) -lt $end) { $value = & $Condition; if ($value) { return $value }; Start-Sleep -Milliseconds 500 }
    Save-Screen 'failure'
    throw "Timed out: $What"
}

# 1. La comprobación propia de Stem, con la identidad y las carpetas del paquete.
$program = Join-Path $installed.InstallLocation 'bin\stem.exe'
foreach ($language in 'en_US', 'es_ES') {
    $folder = (New-Item "$logs/$language" -ItemType Directory -Force).FullName
    $script = Join-Path $env:RUNNER_TEMP "$language.cmd"
    Set-Content $script -Encoding ascii @"
@echo off
set PATH=%SystemRoot%\system32;%SystemRoot%
set LC_ALL=$language.UTF-8
set LANGUAGE=$language
set STEM_CHECK_PACKAGE=$folder
"$program" > "$logs\$language.log" 2>&1
> "$logs\$language.exit" echo exit=%ERRORLEVEL%
"@
    Invoke-CommandInDesktopPackage -PackageFamilyName $family -AppId Stem -Command cmd.exe -Args "/c `"$script`"" -PreventBreakaway
    [void](Wait-For { Test-Path "$logs\$language.exit" } "check in $language" 120)
    Start-Sleep 1
    $text = Get-Content "$logs\$language.log" -Raw -Encoding utf8
    $text
    $spanish = if ($language -eq 'es_ES') { 'true' } else { 'false' }
    if (!$text.Contains('PAQUETE_BIEN') -or !$text.Contains(" $spanish, regi")) { throw "Failed inside the package: $language" }
}
if (!(Test-Path "$private\Local\stem\settings.ini")) { throw 'The settings are not in the private folder of the package' }
Write-Output 'The settings are in the private folder of the package'

# 2. Como la usa la gente: Windows la abre, y luego le pasa un libro.
Add-Type -TypeDefinition @'
using System; using System.ComponentModel; using System.Runtime.InteropServices;
public static class StemShell {
  [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
  struct Info {
    public int size; public uint mask; public IntPtr window; public string verb, file, parameters, directory;
    public int show; public IntPtr instance, list; public string type; public IntPtr key; public uint hotkey;
    public IntPtr icon, process;
  }
  [DllImport("shell32.dll", CharSet = CharSet.Unicode, SetLastError = true)] static extern bool ShellExecuteExW(ref Info info);
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr window);
  // Lo mismo que elegir el programa en «Abrir con».
  public static void OpenWith(string type, string path) {
    Info info = new Info { mask = 1, verb = "open", file = path, type = type, show = 1 };
    info.size = Marshal.SizeOf(info);
    if (!ShellExecuteExW(ref info)) throw new Win32Exception();
  }
}
'@
$app = "$family!Stem"
Start-Process "shell:AppsFolder\$app"
$stem = Wait-For { Get-Process stem -ErrorAction SilentlyContinue | Where-Object MainWindowHandle -ne 0 | Select-Object -First 1 } 'first window'
if (!$stem.Path.StartsWith($installed.InstallLocation)) { throw "Another Stem was started: $($stem.Path)" }
Start-Sleep 5
Save-Screen '1-start'
$types = @{}
foreach ($extension in '.xlsx', '.xlsm', '.xls', '.xlsb', '.ods', '.csv') {
    $names = (Get-Item "HKCU:\Software\Classes\$extension\OpenWithProgids" -ErrorAction SilentlyContinue).Property
    $types[$extension] = $names | Where-Object {
        (Get-ItemProperty "HKCU:\Software\Classes\$_\Application" -ErrorAction SilentlyContinue).AppUserModelID -eq $app } | Select-Object -First 1
    if (!$types[$extension]) { throw "Windows does not offer Stem for $extension (found: $names)" }
}
Write-Output "Offered for: $($types.Keys -join ' ')"
$documents = New-Item (Join-Path ([Environment]::GetFolderPath('MyDocuments')) 'Stem prueba ñ') -ItemType Directory -Force
$book = Join-Path $documents.FullName 'Cuentas.xlsx'
Copy-Item (Get-ChildItem "$logs/es_ES/*.xlsx").FullName $book
[StemShell]::OpenWith($types['.xlsx'], $book)
$window = Wait-For { Get-Process stem | Where-Object MainWindowTitle -like '*Cuentas*' | Select-Object -First 1 } 'window of the workbook'
Start-Sleep 3
Save-Screen '2-opened'

# 3. Escribir, esperar la copia de recuperación, guardar e imprimir.
[void][StemShell]::SetForegroundWindow($window.MainWindowHandle)
Start-Sleep 1
[Windows.Forms.SendKeys]::SendWait('=6*7{ENTER}')
[void](Wait-For { Get-ChildItem "$private\Local\stem\recovery" -Recurse -File -ErrorAction SilentlyContinue } 'recovery copy in the private folder' 90)
Write-Output 'The recovery copy is in the private folder of the package'
[Windows.Forms.SendKeys]::SendWait('^s')
Start-Sleep 3
Save-Screen '3-saved'
# Los paquetes anteriores a AccessKit no los ve ningún lector de pantalla.
$build = Get-Content "$($installed.InstallLocation)/BUILD.json" -Raw | ConvertFrom-Json
if ($build.accesskit) {
    $reader = & "$PSScriptRoot/test_reader.ps1" $window.MainWindowHandle '^[A-Z]+\d+, '
    Write-Output "Screen reader, with $($build.accesskit): $($reader.All)"
} else { Write-Output 'This package has no AccessKit' }
Copy-Item $book "$env:RUNNER_TEMP/book.zip"
Expand-Archive "$env:RUNNER_TEMP/book.zip" "$env:RUNNER_TEMP/book"
$inside = Get-ChildItem "$env:RUNNER_TEMP/book/xl" -Recurse -Filter '*.xml' | Get-Content -Raw -Encoding utf8
if (!($inside -match '>6\*7<')) { throw 'The formula is not in the saved file' }
if (Get-ChildItem $documents -Force -Filter '*.tmp') { throw 'A temporary file was left behind' }
[Windows.Forms.SendKeys]::SendWait('^p')
Start-Sleep 8
Save-Screen '4-print'
# El lector de PDF no está en el paquete: tiene que ver el archivo donde Stem dice que está.
$seen = Get-ChildItem "$env:TEMP\stem-print" -Recurse -Filter '*.pdf' -ErrorAction SilentlyContinue
$hidden = Get-ChildItem $private -Recurse -Filter '*.pdf' -ErrorAction SilentlyContinue
Write-Output "Printed copy: seen by other programs '$($seen.FullName)', private '$($hidden.FullName)'"
if (!$seen) { throw 'Other programs cannot open the printed copy' }
Get-Process msedge -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue

# 4. Al desinstalar se van el programa y sus datos, y los libros se quedan.
Get-Process stem | Stop-Process -Force
Start-Sleep 2
Remove-AppxPackage $installed.PackageFullName
[void](Wait-For { !(Get-AppxPackage $info.identityName) } 'removal')
if (Test-Path "$private\Local\stem") { throw 'Private data remains after the removal' }
if (!(Test-Path $book)) { throw 'The removal deleted a workbook' }
Write-Output 'MSIX_TEST_OK'
