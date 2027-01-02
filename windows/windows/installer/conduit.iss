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
LicenseFile={#SourceDir}\LICENSE.txt

[Tasks]
Name: "desktopicon"; Description: "Create a desktop shortcut"; Flags: unchecked

[Files]
Source: "{#SourceDir}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
; The same id as in windows\runner\main.cpp and rust\host\src\shell\mod.rs.
Name: "{group}\Conduit"; Filename: "{app}\conduit_windows.exe"; AppUserModelID: "Conduit.Windows"
Name: "{autodesktop}\Conduit"; Filename: "{app}\conduit_windows.exe"; AppUserModelID: "Conduit.Windows"; Tasks: desktopicon

[Registry]
; Written by the app: where its window was, and its name for notifications.
Root: HKCU; Subkey: "Software\Conduit\Windows"; Flags: dontcreatekey uninsdeletekey
Root: HKCU; Subkey: "Software\Conduit"; Flags: dontcreatekey uninsdeletekeyifempty
Root: HKCU; Subkey: "Software\Classes\AppUserModelId\Conduit.Windows"; Flags: dontcreatekey uninsdeletekey

[Run]
Filename: "{app}\conduit_windows.exe"; Description: "Launch Conduit"; Flags: nowait postinstall skipifsilent

[Code]
{ "Start with Windows" is a switch in Conduit's settings; setup does not ask for it. }

function ConduitRuns: Boolean;
begin
  Result := FindWindowByClassName('ConduitShell') <> 0;
end;

{ Closing its window only hides it, so the user quits it. False when they would rather stop here. }
function WaitForQuit: Boolean;
begin
  Result := True;
  while Result and ConduitRuns do
    Result := SuppressibleMsgBox('Conduit is running. Quit it first: right-click its icon next to the clock and choose "Quit Conduit".',
      mbInformation, MB_RETRYCANCEL, IDCANCEL) = IDRETRY;
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  if not WaitForQuit then
    Result := 'Conduit is still running.';
end;

function InitializeUninstall: Boolean;
begin
  Result := WaitForQuit;
end;

{ Sign-in, Send to and the taskbar always; paired phones and settings only when the user wants that. }
procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  Arguments: String;
  Code: Integer;
begin
  if CurUninstallStep <> usUninstall then
    exit;
  Arguments := 'cleanup';
  if SuppressibleMsgBox('Also remove your paired phones and Conduit''s settings from this PC?' + #13#10 +
    'Choose No to stay paired if you install Conduit again. On the phone, tap Unpair yourself.',
    mbConfirmation, MB_YESNO or MB_DEFBUTTON2, IDNO) = IDYES then
    Arguments := 'cleanup --data';
  if not Exec(ExpandConstant('{app}\conduit-cli.exe'), Arguments, '', SW_HIDE, ewWaitUntilTerminated, Code) or (Code <> 0) then
    SuppressibleMsgBox('Some of Conduit''s entries could not be removed. README.md names them.', mbError, MB_OK, IDOK);
end;
