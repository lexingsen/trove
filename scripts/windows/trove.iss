; Trove installer. Build with:
;   iscc /DAppVersion=<version> scripts\windows\trove.iss
; The directory page stays enabled so users can choose where to install.

#define AppName "Trove"
#define AppPublisher "Trove"
#ifndef AppVersion
  #define AppVersion "0.1.0"
#endif

[Setup]
AppId={{B7A1D4E2-6C3F-4E8A-9F21-7D5B2C8E4A10}
AppName={#AppName}
AppVersion={#AppVersion}
AppPublisher={#AppPublisher}
DefaultDirName={autopf}\Trove
DisableDirPage=no
DefaultGroupName=Trove
OutputDir=..\..\dist
OutputBaseFilename=Trove-Setup-{#AppVersion}
SetupIconFile=..\..\assets\icon.ico
UninstallDisplayIcon={app}\trove.exe
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
PrivilegesRequired=admin
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
LicenseFile=..\..\LICENSE

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "..\..\target\release\trove.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{group}\Trove"; Filename: "{app}\trove.exe"
Name: "{autodesktop}\Trove"; Filename: "{app}\trove.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\trove.exe"; Description: "{cm:LaunchProgram,Trove}"; Flags: nowait postinstall skipifsilent
