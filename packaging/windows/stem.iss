; Instalador por usuario, sin permisos de administrador. Envuelve la misma carpeta que el ZIP.
#ifndef StemVersion
  #error StemVersion must identify the tested package
#endif
[Setup]
AppId=io.github.frandavid100.stem.windows
AppName=Stem
AppVersion={#StemVersion}
AppPublisher=David Prieto
AppPublisherURL=https://github.com/frandavid100/stem
DefaultDirName={localappdata}\Programs\Stem
DefaultGroupName=Stem
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
OutputDir=..\..\dist\windows
OutputBaseFilename=Stem-{#StemVersion}-x86_64-setup
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
SetupIconFile=stem.ico
UninstallDisplayIcon={app}\bin\stem.exe
CloseApplications=yes
ChangesAssociations=yes
LicenseFile=..\..\LICENSE
[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"
Name: "spanish"; MessagesFile: "compiler:Languages\Spanish.isl"
[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked
[InstallDelete]
; Lo de una versión anterior que ya no hace falta no se queda mezclado con lo nuevo.
Type: filesandordirs; Name: "{app}\bin"
Type: filesandordirs; Name: "{app}\lib"
Type: filesandordirs; Name: "{app}\share"
[Files]
Source: "..\..\dist\windows\Stem-{#StemVersion}-x86_64\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs
[Icons]
Name: "{group}\Stem"; Filename: "{app}\bin\stem.exe"
Name: "{autodesktop}\Stem"; Filename: "{app}\bin\stem.exe"; Tasks: desktopicon
[Registry]
; Stem sale en «Abrir con», pero no se queda con ningún tipo de archivo.
Root: HKCU; Subkey: "Software\Classes\Applications\stem.exe"; ValueType: string; ValueName: "FriendlyAppName"; ValueData: "Stem"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\Applications\stem.exe\shell\open\command"; ValueType: string; ValueData: """{app}\bin\stem.exe"" ""%1"""
#define Type(str Extension) 'Root: HKCU; Subkey: "Software\Classes\Applications\stem.exe\SupportedTypes"; ValueType: string; ValueName: "' + Extension + '"; ValueData: ""'
#emit Type(".xlsx")
#emit Type(".xlsm")
#emit Type(".xltx")
#emit Type(".xltm")
#emit Type(".xls")
#emit Type(".xlsb")
#emit Type(".ods")
#emit Type(".ots")
#emit Type(".csv")
#emit Type(".tsv")
[Run]
Filename: "{app}\bin\stem.exe"; Description: "{cm:LaunchProgram,Stem}"; Flags: nowait postinstall skipifsilent
