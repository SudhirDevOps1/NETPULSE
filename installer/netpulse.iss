; ============================================================================
; NetPulse Windows Installer — Inno Setup 6 script
; ----------------------------------------------------------------------------
; Build (from the repository root):
;   "C:\Program Files (x86)\Inno Setup 6\ISCC.exe" installer\netpulse.iss
;
; All relative paths below are resolved relative to THIS file's directory
; (installer\), hence the leading "..\".
;
; Design:
;   * Per-user install (PrivilegesRequired=lowest) into
;     %LOCALAPPDATA%\Programs\NetPulse — no UAC, no administrator.
;   * Fixed AppId so future versions upgrade in place.
;   * CloseApplications=force plus explicit taskkill hooks in
;     PrepareToInstall / InitializeUninstall so a running netpulse.exe can
;     never lock the binary during an update or uninstall.
;   * The optional HKCU Run auto-start task is unchecked by default; the app's
;     own Settings toggle manages the same value afterwards.
;   * The [Run] entry has no skipifsilent flag, so the silent updater flow
;     (/SILENT /CLOSEAPPLICATIONS /RESTARTAPPLICATIONS) relaunches NetPulse.
; ============================================================================

#define MyAppName "NetPulse"
#define MyAppVersion "1.1.0"
#define MyAppPublisher "NetPulse Contributors"
#define MyAppExeName "netpulse.exe"
#define MyAppURL "https://github.com/SudhirDevOps1/NETPULSE"

[Setup]
AppId={{8A7B1F3E-2C4D-4E9A-B6F1-3D2C5A9E7B01}
AppName={#MyAppName}
AppVersion={#MyAppVersion}
AppVerName={#MyAppName} {#MyAppVersion}
AppPublisher={#MyAppPublisher}
AppPublisherURL={#MyAppURL}
AppSupportURL={#MyAppURL}/issues
AppUpdatesURL={#MyAppURL}/releases
DefaultDirName={localappdata}\Programs\{#MyAppName}
DefaultGroupName={#MyAppName}
DisableProgramGroupPage=yes
LicenseFile=..\LICENSE
OutputDir=..\dist
OutputBaseFilename=NetPulse-Setup-{#MyAppVersion}-x64
SetupIconFile=..\assets\netpulse.ico
UninstallDisplayIcon={app}\{#MyAppExeName}
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
ArchitecturesInstallIn64BitMode=x64compatible
PrivilegesRequired=lowest
CloseApplications=force
CloseApplicationsFilter=netpulse.exe
RestartApplications=yes
Uninstallable=yes
CreateUninstallRegKey=yes

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked
Name: "autostart"; Description: "Start NetPulse automatically when Windows starts"; GroupDescription: "Additional options:"; Flags: unchecked

[Files]
Source: "..\target\release\{#MyAppExeName}"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\README.md"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{group}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; IconFilename: "{app}\{#MyAppExeName}"
Name: "{group}\{cm:UninstallProgram,{#MyAppName}}"; Filename: "{uninstallexe}"
Name: "{autodesktop}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; IconFilename: "{app}\{#MyAppExeName}"; Tasks: desktopicon

[Registry]
; Optional per-user auto-start (only when the user opts into the task).
; The application itself owns this exact value through Settings and keeps
; it in sync, including the --minimized tray startup flag.
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "NetPulse"; ValueData: """{app}\{#MyAppExeName}"" --minimized"; Flags: uninsdeletevalue; Tasks: autostart

[Run]
; postinstall without skipifsilent -> also launches after a silent upgrade.
Filename: "{app}\{#MyAppExeName}"; Description: "{cm:LaunchProgram,{#MyAppName}}"; Flags: nowait postinstall

[Code]
// Force-stop every running NetPulse process tree before files are replaced.
// SW_HIDE keeps the taskkill console window invisible; the short sleep lets
// the kernel release the executable's file locks.
function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  ResultCode: Integer;
begin
  Exec(ExpandConstant('{sys}\taskkill.exe'), '/F /T /IM netpulse.exe', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
  Sleep(400);
  Result := '';
end;

// Same cleanup when the user uninstalls while NetPulse is still running.
function InitializeUninstall(): Boolean;
var
  ResultCode: Integer;
begin
  Exec(ExpandConstant('{sys}\taskkill.exe'), '/F /T /IM netpulse.exe', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
  Sleep(400);
  Result := True;
end;
