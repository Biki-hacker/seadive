#ifndef MyAppVersion
  #define MyAppVersion "0.2.0"
#endif
#ifndef StageDir
  #define StageDir "..\..\dist\seadive-v" + MyAppVersion + "-windows-x86_64"
#endif

[Setup]
AppId={{6D2B4C18-7F9A-4E33-9C4D-9B7A2C8E4F11}
AppName=Seadive
AppVersion={#MyAppVersion}
AppVerName=Seadive {#MyAppVersion}
AppPublisher=Seadive
LicenseFile={#StageDir}\LICENSE
DefaultDirName={autopf}\Seadive
DefaultGroupName=Seadive
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir=..\..\dist
OutputBaseFilename=SeadiveSetup-{#MyAppVersion}-x64
SetupIconFile=..\..\assets\seadive.ico
UninstallDisplayIcon={app}\seadive-gui.exe
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern dynamic
CloseApplications=yes
RestartApplications=no
ChangesEnvironment=yes
MinVersion=10.0.18362

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked
Name: "addtopath"; Description: "Add Seadive CLI (`seadive`) to your user PATH"; GroupDescription: "Command-line integration:"

[Files]
Source: "{#StageDir}\seadive-gui.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#StageDir}\seadive.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#StageDir}\seadive.ico"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#StageDir}\config.example.toml"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#StageDir}\README.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#StageDir}\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#StageDir}\SPEC.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#StageDir}\docs\*"; DestDir: "{app}\docs"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{autoprograms}\Seadive"; Filename: "{app}\seadive-gui.exe"; IconFilename: "{app}\seadive.ico"
Name: "{autoprograms}\Seadive Terminal (TUI)"; Filename: "{app}\seadive.exe"; Parameters: "ui"; IconFilename: "{app}\seadive.ico"
Name: "{autodesktop}\Seadive"; Filename: "{app}\seadive-gui.exe"; IconFilename: "{app}\seadive.ico"; Tasks: desktopicon

[Run]
Filename: "{app}\seadive-gui.exe"; Description: "{cm:LaunchProgram,Seadive}"; Flags: nowait postinstall skipifsilent

[Code]
const
  EnvironmentKey = 'Environment';

function NeedsAddPath(Dir: string): Boolean;
var
  OrigPath: string;
begin
  if not RegQueryStringValue(HKEY_CURRENT_USER, EnvironmentKey, 'Path', OrigPath) then
  begin
    Result := True;
    Exit;
  end;
  Result := Pos(';' + Uppercase(Dir) + ';', ';' + Uppercase(OrigPath) + ';') = 0;
end;

procedure AddDirToUserPath(Dir: string);
var
  OrigPath: string;
begin
  if not NeedsAddPath(Dir) then
    Exit;
  if not RegQueryStringValue(HKEY_CURRENT_USER, EnvironmentKey, 'Path', OrigPath) then
    OrigPath := '';
  if (OrigPath <> '') and (OrigPath[Length(OrigPath)] <> ';') then
    OrigPath := OrigPath + ';';
  RegWriteExpandStringValue(HKEY_CURRENT_USER, EnvironmentKey, 'Path', OrigPath + Dir);
end;

procedure RemoveDirFromUserPath(Dir: string);
var
  OrigPath: string;
  UpperOrig: string;
  UpperEntry: string;
  P: Integer;
begin
  if not RegQueryStringValue(HKEY_CURRENT_USER, EnvironmentKey, 'Path', OrigPath) then
    Exit;
  UpperOrig := ';' + Uppercase(OrigPath) + ';';
  UpperEntry := ';' + Uppercase(Dir) + ';';
  P := Pos(UpperEntry, UpperOrig);
  if P = 0 then
    Exit;
  Delete(OrigPath, P, Length(Dir));
  StringChangeEx(OrigPath, ';;', ';', True);
  if (Length(OrigPath) > 0) and (OrigPath[1] = ';') then
    Delete(OrigPath, 1, 1);
  if (Length(OrigPath) > 0) and (OrigPath[Length(OrigPath)] = ';') then
    Delete(OrigPath, Length(OrigPath), 1);
  RegWriteExpandStringValue(HKEY_CURRENT_USER, EnvironmentKey, 'Path', OrigPath);
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if (CurStep = ssPostInstall) and WizardIsTaskSelected('addtopath') then
    AddDirToUserPath(ExpandConstant('{app}'));
end;

procedure RemoveSeadiveUserDataIfRequested;
var
  RoamingDir: string;
  LocalDir: string;
  Labels: TArrayOfString;
  Choice: Integer;
  FailedDirs: string;
begin
  RoamingDir := ExpandConstant('{userappdata}\Seadive');
  LocalDir := ExpandConstant('{localappdata}\Seadive');
  if (not DirExists(RoamingDir)) and (not DirExists(LocalDir)) then
    Exit;

  SetArrayLength(Labels, 2);
  Labels[0] :=
    '&Keep user data (recommended)' + #13#10 +
    'Preserves API keys, settings, history, workflows, and downloaded models for a smoother reinstall.';
  Labels[1] :=
    '&Delete everything' + #13#10 +
    'Permanently deletes all Seadive files, API keys (keys.dpapi), history, profiles, and downloaded models.';

  Choice := SuppressibleTaskDialogMsgBox(
    'Remove Seadive user data?',
    'Seadive has been uninstalled. Choose whether to keep your user data or permanently delete everything from:' + #13#10 +
    RoamingDir + #13#10 + LocalDir,
    mbInformation,
    MB_YESNO,
    Labels,
    0,
    IDYES
  );

  if Choice = IDNO then
  begin
    FailedDirs := '';
    if DirExists(RoamingDir) and (not DelTree(RoamingDir, True, True, True)) then
      FailedDirs := FailedDirs + #13#10 + RoamingDir;
    if DirExists(LocalDir) and (not DelTree(LocalDir, True, True, True)) then
      FailedDirs := FailedDirs + #13#10 + LocalDir;
    if FailedDirs <> '' then
      SuppressibleMsgBox(
        'Some Seadive data could not be deleted (a file may still be in use):' + #13#10 + FailedDirs,
        mbError,
        MB_OK,
        IDOK
      );
  end;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if CurUninstallStep = usPostUninstall then
  begin
    RemoveDirFromUserPath(ExpandConstant('{app}'));
    RemoveSeadiveUserDataIfRequested;
  end;
end;
