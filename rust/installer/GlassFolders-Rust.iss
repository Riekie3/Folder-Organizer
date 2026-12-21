; GlassFolders (Rust preview) Inno Setup Installer Script
; Targets Windows 10/11 64-bit (Per-User Installation, No Administrator Privileges Required)
;
; Preview-only installer using the RustDev build identity so it installs cleanly
; alongside the C# v1.4.0 product without touching its AppId, install directory,
; Run key, mutex/exit event, or %APPDATA%\GlassFolders user data.

#ifndef MyAppVersion
  #define MyAppVersion "0.1.0"
#endif

#define MyAppName "GlassFolders (Rust preview)"
#define MyAppPublisher "Rie-Sources"
#define MyAppURL "https://rie-sources.com/"
#define MyAppExeName "GlassFolders.exe"
#define MyAppIcon "..\..\assets\app.ico"

[Setup]
AppId={{D7A3C1E4-9B26-4F18-A85E-7C1D42E903B6}
AppName={#MyAppName}
AppVersion={#MyAppVersion}
AppPublisher={#MyAppPublisher}
AppPublisherURL={#MyAppURL}
AppSupportURL={#MyAppURL}
AppUpdatesURL={#MyAppURL}
DefaultDirName={localappdata}\Programs\GlassFolders-RustPreview
DisableDirPage=auto
DisableProgramGroupPage=yes
UsePreviousAppDir=yes
UsePreviousTasks=yes
PrivilegesRequired=lowest
OutputDir=..\target\installer
OutputBaseFilename=GlassFolders-RustPreview-Setup-v{#MyAppVersion}
SetupIconFile={#MyAppIcon}
Compression=lzma2/ultra64
SolidCompression=yes
WizardStyle=modern
ArchitecturesInstallIn64BitMode=x64compatible
CloseApplications=yes
CloseApplicationsFilter=*.exe

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "startwithwindows"; Description: "&Start GlassFolders (Rust preview) when Windows starts (system tray)"; GroupDescription: "Additional settings:"; Flags: unchecked
Name: "desktopicon"; Description: "Create a &desktop shortcut"; GroupDescription: "Additional icons:"; Flags: unchecked

[Files]
Source: "..\target\release\{#MyAppExeName}"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"
Name: "{autodesktop}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; Tasks: desktopicon

[Registry]
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "GlassFolders-RustDev"; ValueData: """{app}\{#MyAppExeName}"" --tray"; Flags: uninsdeletevalue; Tasks: startwithwindows

[Run]
Filename: "{app}\{#MyAppExeName}"; Description: "{cm:LaunchProgram,{#StringChange(MyAppName, '&', '&&')}}"; Flags: nowait postinstall skipifsilent
; Supports silent /relaunch=1 in-place update flow once final-identity cutover happens.
Filename: "{app}\{#MyAppExeName}"; Parameters: "--tray"; Flags: nowait; Check: RelaunchRequested

[Code]
const
  AppMutexName = 'Local\GlassFolders.RustDev.SingleInstance';
  AppExitEventName = 'Local\GlassFolders.RustDev.Exit';
  EventModifyState = $0002;

function OpenEventW(DesiredAccess: Cardinal; InheritHandle: Boolean; EventName: String): THandle;
  external 'OpenEventW@kernel32.dll stdcall';
function SetEvent(EventHandle: THandle): Boolean;
  external 'SetEvent@kernel32.dll stdcall';
function CloseHandle(ObjectHandle: THandle): Boolean;
  external 'CloseHandle@kernel32.dll stdcall';

function RelaunchRequested(): Boolean;
begin
  Result := WizardSilent and (ExpandConstant('{param:relaunch|0}') = '1');
end;

function GlassFoldersRunning(): Boolean;
begin
  Result := CheckForMutexes(AppMutexName);
end;

procedure WaitForGlassFoldersToExit(TimeoutMs: Integer);
var
  Waited: Integer;
begin
  Waited := 0;
  while (Waited < TimeoutMs) and GlassFoldersRunning() do
  begin
    Sleep(100);
    Waited := Waited + 100;
  end;
end;

// Closes only the running RustDev preview instance via its named exit event.
// Never uses taskkill by image name so a running C# GlassFolders.exe is untouched.
procedure CloseRunningGlassFolders();
var
  ExitEvent: THandle;
begin
  if not GlassFoldersRunning() then
    Exit;

  ExitEvent := OpenEventW(EventModifyState, False, AppExitEventName);
  if ExitEvent <> 0 then
  begin
    SetEvent(ExitEvent);
    CloseHandle(ExitEvent);
    WaitForGlassFoldersToExit(5000);
  end;
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  NeedsRestart := False;
  CloseRunningGlassFolders();
  if GlassFoldersRunning() then
    Result := 'GlassFolders (Rust preview) could not be closed. Close it from the system tray, then click Install again.'
  else
    Result := '';
end;

// Asks on uninstall whether to remove ONLY the RustDev preview data subfolders.
procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  RoamingDir: String;
  LocalDir: String;
begin
  if CurUninstallStep = usPostUninstall then
  begin
    RoamingDir := ExpandConstant('{userappdata}\GlassFolders\RustDev');
    LocalDir := ExpandConstant('{localappdata}\GlassFolders\RustDev');
    if DirExists(RoamingDir) or DirExists(LocalDir) then
    begin
      if MsgBox('Do you also want to remove all Rust preview folders, layouts, caches, and backup settings?' + #13#10 +
                '(Your C# GlassFolders data and your actual applications and files will never be touched.)', mbConfirmation, MB_YESNO) = IDYES then
      begin
        if DirExists(RoamingDir) then
          DelTree(RoamingDir, True, True, True);
        if DirExists(LocalDir) then
          DelTree(LocalDir, True, True, True);
      end;
    end;
  end;
end;
