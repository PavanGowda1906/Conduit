; Inno Setup script for Conduit for Windows (per-user install, no admin rights).
; Build with scripts\build-windows.ps1 -Installer, or:
;   iscc /DAppVersion=0.1.0 /DSourceDir=..\..\build\windows\x64\runner\Release windows\installer\conduit.iss

#ifndef AppVersion
  #define AppVersion "0.1.0"
#endif
#ifndef OutputDir
  #define OutputDir "..\..\build\installer"
#endif
#ifndef SourceDir
  #define SourceDir "..\..\build\windows\x64\runner\Release"
#endif

[Setup]
AppId={{6F0C2B1E-8C55-4C1B-9E7A-2D6C3B7A9F41}
AppName=Conduit
AppVersion={#AppVersion}
AppPublisher=Conduit
DefaultDirName={localappdata}\Programs\Conduit
DefaultGroupName=Conduit
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir={#OutputDir}
OutputBaseFilename=Conduit-Setup-{#AppVersion}
SetupIconFile=..\runner\resources\app_icon.ico
UninstallDisplayIcon={app}\conduit_windows.exe
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
CloseApplications=yes

[Tasks]
Name: "desktopicon"; Description: "Create a desktop shortcut"; Flags: unchecked
Name: "startup"; Description: "Start Conduit when I sign in"; Flags: unchecked

[Files]
Source: "{#SourceDir}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{group}\Conduit"; Filename: "{app}\conduit_windows.exe"
Name: "{autodesktop}\Conduit"; Filename: "{app}\conduit_windows.exe"; Tasks: desktopicon
Name: "{userstartup}\Conduit"; Filename: "{app}\conduit_windows.exe"; Tasks: startup

[Run]
Filename: "{app}\conduit_windows.exe"; Description: "Launch Conduit"; Flags: nowait postinstall skipifsilent

; Pairing lives in Credential Manager and settings in %APPDATA%\Conduit; both are kept on
; uninstall so a reinstall stays paired. Unpair in Settings first to remove them.
