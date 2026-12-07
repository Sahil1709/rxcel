; Windows installer for rxcel (Inno Setup 6).
;
; Build:  "C:\Program Files (x86)\Inno Setup 6\ISCC.exe" installer\rxcel.iss
;         (after `cargo build --release -p rxcel`; pass /DAppVersion=x.y.z to override)
; Output: dist\rxcel-setup-<version>-windows-x64.exe
;
; Installs per-user by default (no admin prompt) or for all users, adds Start
; Menu / optional desktop shortcuts, an uninstaller in Apps & Features, and
; offers rxcel under "Open with" for spreadsheet files without taking over the
; user's default app.

#ifndef AppVersion
  #define AppVersion "0.2.0"
#endif

[Setup]
AppId={{6F1C3B52-8D4E-4A7B-9C21-5E0A7D3B9F48}
AppName=rxcel
AppVersion={#AppVersion}
AppVerName=rxcel {#AppVersion}
AppPublisher=rxcel
AppPublisherURL=https://github.com/Sahil1709/rxcel
DefaultDirName={autopf}\rxcel
DefaultGroupName=rxcel
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir=..\dist
OutputBaseFilename=rxcel-setup-{#AppVersion}-windows-x64
SetupIconFile=..\assets\rxcel.ico
UninstallDisplayIcon={app}\rxcel.exe
UninstallDisplayName=rxcel
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
ChangesAssociations=yes
CloseApplications=yes

[Tasks]
Name: "desktopicon"; Description: "Create a &desktop shortcut"; GroupDescription: "Shortcuts:"; Flags: unchecked
Name: "openwith"; Description: "Add rxcel to ""Open with"" for CSV, TSV and Excel files"; GroupDescription: "File types:"

[Files]
Source: "..\target\release\rxcel.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\README.md"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\rxcel"; Filename: "{app}\rxcel.exe"
Name: "{autodesktop}\rxcel"; Filename: "{app}\rxcel.exe"; Tasks: desktopicon

[Registry]
; A ProgID describing rxcel documents.
Root: HKA; Subkey: "Software\Classes\rxcel.Spreadsheet"; ValueType: string; ValueData: "rxcel Spreadsheet"; Flags: uninsdeletekey; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\rxcel.Spreadsheet\DefaultIcon"; ValueType: string; ValueData: "{app}\rxcel.exe,0"; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\rxcel.Spreadsheet\shell\open\command"; ValueType: string; ValueData: """{app}\rxcel.exe"" ""%1"""; Tasks: openwith
; The application itself (shown in "Open with" and "Choose another app").
Root: HKA; Subkey: "Software\Classes\Applications\rxcel.exe"; ValueType: string; ValueName: "FriendlyAppName"; ValueData: "rxcel"; Flags: uninsdeletekey; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\Applications\rxcel.exe\shell\open\command"; ValueType: string; ValueData: """{app}\rxcel.exe"" ""%1"""; Tasks: openwith
; Offer rxcel for these extensions (does not change the default app).
Root: HKA; Subkey: "Software\Classes\.csv\OpenWithProgids"; ValueType: string; ValueName: "rxcel.Spreadsheet"; ValueData: ""; Flags: uninsdeletevalue; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\.tsv\OpenWithProgids"; ValueType: string; ValueName: "rxcel.Spreadsheet"; ValueData: ""; Flags: uninsdeletevalue; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\.xlsx\OpenWithProgids"; ValueType: string; ValueName: "rxcel.Spreadsheet"; ValueData: ""; Flags: uninsdeletevalue; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\.xlsm\OpenWithProgids"; ValueType: string; ValueName: "rxcel.Spreadsheet"; ValueData: ""; Flags: uninsdeletevalue; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\.xls\OpenWithProgids"; ValueType: string; ValueName: "rxcel.Spreadsheet"; ValueData: ""; Flags: uninsdeletevalue; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\.ods\OpenWithProgids"; ValueType: string; ValueName: "rxcel.Spreadsheet"; ValueData: ""; Flags: uninsdeletevalue; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\Applications\rxcel.exe\SupportedTypes"; ValueType: string; ValueName: ".csv"; ValueData: ""; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\Applications\rxcel.exe\SupportedTypes"; ValueType: string; ValueName: ".tsv"; ValueData: ""; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\Applications\rxcel.exe\SupportedTypes"; ValueType: string; ValueName: ".xlsx"; ValueData: ""; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\Applications\rxcel.exe\SupportedTypes"; ValueType: string; ValueName: ".xlsm"; ValueData: ""; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\Applications\rxcel.exe\SupportedTypes"; ValueType: string; ValueName: ".xls"; ValueData: ""; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\Applications\rxcel.exe\SupportedTypes"; ValueType: string; ValueName: ".ods"; ValueData: ""; Tasks: openwith

[Run]
Filename: "{app}\rxcel.exe"; Description: "Launch rxcel"; Flags: nowait postinstall skipifsilent
