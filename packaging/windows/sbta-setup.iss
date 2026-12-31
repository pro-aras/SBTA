; SBTA Windows Setup Wizard (Inno Setup 6)
; Uses the exact same AppId as previous SBTA releases so upgrading replaces
; previous program files cleanly in place while removing obsolete V1 engine/model files.

#ifndef MyAppVersion
  #define MyAppVersion "4.2.0"
#endif

[Setup]
AppId={{8F9D4C21-3B7E-4A92-9D1A-5B6E2C0A4F11}
AppName=SBTA
AppVersion={#MyAppVersion}
AppPublisher=Pro-Aras
AppPublisherURL=https://www.proaras.app/products/sbta
AppSupportURL=https://github.com/pro-aras/SBTA
AppUpdatesURL=https://www.proaras.app/products/sbta
DefaultDirName={autopf}\SBTA
UsePreviousAppDir=yes
DefaultGroupName=SBTA
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=commandline dialog
OutputBaseFilename=SBTA-{#MyAppVersion}-Windows-x64-Setup
Compression=lzma2/normal
SolidCompression=no
WizardStyle=modern
SetupIconFile=..\..\assets\sbta-logo.ico
UninstallDisplayIcon={app}\sbta-logo.ico
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
CloseApplications=yes
CloseApplicationsFilter=*.exe,*.dll
RestartApplications=no

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"

[InstallDelete]
; Remove obsolete V1 engine and unused large static model files during upgrade.
Type: files; Name: "{app}\sbta-infer.exe"
Type: files; Name: "{app}\sbta-live.exe.old"
Type: files; Name: "{app}\API_CONTRACT.md"
Type: filesandordirs; Name: "{app}\models"

[Files]
Source: "..\..\target\release\sbta-live.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\assets\sbta-logo.png"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\assets\sbta-logo.ico"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\README.md"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{group}\SBTA"; Filename: "{app}\sbta-live.exe"; IconFilename: "{app}\sbta-logo.ico"
Name: "{group}\Uninstall SBTA"; Filename: "{uninstallexe}"; IconFilename: "{app}\sbta-logo.ico"
Name: "{autodesktop}\SBTA"; Filename: "{app}\sbta-live.exe"; IconFilename: "{app}\sbta-logo.ico"; Tasks: desktopicon

[Run]
Filename: "{app}\sbta-live.exe"; Description: "Launch SBTA"; Flags: nowait postinstall skipifsilent runasoriginaluser
Filename: "{app}\sbta-live.exe"; Flags: nowait skipifnotsilent runasoriginaluser
