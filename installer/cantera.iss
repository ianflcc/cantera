; Inno Setup script for the Windows installer. Built by .github/workflows/release.yml:
;   iscc /DAppVersion=0.2.0 /DOutputName=cantera-v0.2.0-windows-x64-setup installer\cantera.iss
; It expects the release build in ..\target\release.

#ifndef AppVersion
  #define AppVersion "0.0.0"
#endif
#ifndef OutputName
  #define OutputName "cantera-setup"
#endif

[Setup]
AppId={{6B0E2F7C-8D4A-4F67-9B1E-CA17E4A0C001}
AppName=cantera
AppVersion={#AppVersion}
AppPublisher=cantera
DefaultDirName={autopf}\cantera
DefaultGroupName=cantera
OutputBaseFilename={#OutputName}
Compression=lzma2
SolidCompression=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
PrivilegesRequiredOverridesAllowed=dialog
LicenseFile=..\LICENSE-MIT
UninstallDisplayIcon={app}\cantera-gui.exe

[Tasks]
Name: "desktopicon"; Description: "Create a desktop shortcut"; Flags: unchecked
Name: "addtopath"; Description: "Add the cantera command to PATH"; Flags: unchecked

[Files]
Source: "..\target\release\cantera-gui.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\target\release\cantera.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\README.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE-MIT"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE-APACHE"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{group}\cantera"; Filename: "{app}\cantera-gui.exe"
Name: "{autodesktop}\cantera"; Filename: "{app}\cantera-gui.exe"; Tasks: desktopicon

[Registry]
Root: HKCU; Subkey: "Environment"; ValueType: expandsz; ValueName: "Path"; ValueData: "{olddata};{app}"; Tasks: addtopath; Check: NeedsPath(ExpandConstant('{app}'))

[Run]
Filename: "{app}\cantera-gui.exe"; Description: "Start cantera"; Flags: nowait postinstall skipifsilent

[Code]
function NeedsPath(Dir: string): Boolean;
var
  Paths: string;
begin
  if not RegQueryStringValue(HKCU, 'Environment', 'Path', Paths) then
  begin
    Result := True;
    exit;
  end;
  Result := Pos(';' + Uppercase(Dir) + ';', ';' + Uppercase(Paths) + ';') = 0;
end;
