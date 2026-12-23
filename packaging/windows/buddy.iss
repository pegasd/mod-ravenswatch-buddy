[Setup]
AppId={{AD860892-56E4-4382-BCED-86E0A72A158D}
AppName=Ravenswatch Buddy
AppVersion={#AppVersion}
VersionInfoVersion={#AppVersion}
AppPublisher=pegasd
AppPublisherURL=https://github.com/pegasd/mod-ravenswatch-buddy
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
DefaultDirName={localappdata}\Programs\Ravenswatch Buddy
DefaultGroupName=Ravenswatch Buddy
DisableProgramGroupPage=yes
SetupIconFile=buddy.ico
UninstallDisplayIcon={app}\ravenswatch-buddy.exe
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
DisableReadyPage=no
AlwaysShowComponentsList=yes

[Types]
Name: "viewer"; Description: "Desktop Buddy only"
Name: "both"; Description: "Desktop Buddy and in-game overlay"
Name: "overlay"; Description: "In-game overlay and recording only"
Name: "custom"; Description: "Custom installation"; Flags: iscustom

[Components]
Name: "viewer"; Description: "Desktop Buddy - browse local or remote runs and saves"; Types: viewer both
Name: "overlay"; Description: "Overlay - get suggestions and record runs (downloads RSMM CLI if needed)"; Types: overlay both

[Files]
Source: "..\..\target\python-3.14.4\*"; DestDir: "{app}\overlay"; Components: overlay; Flags: ignoreversion; Excludes: "*.cat"
Source: "..\linux\rsmm_setup.py"; DestDir: "{app}\overlay"; Components: overlay; Flags: ignoreversion
Source: "overlay.py"; DestDir: "{app}\overlay"; Components: overlay; Flags: ignoreversion
Source: "{#SourceDir}\BuddyViewer.exe"; DestDir: "{app}"; Components: viewer; Flags: ignoreversion
Source: "{#SourceDir}\ravenswatch-buddy.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\target\ThirdPartyNotices.txt"; DestDir: "{app}\licenses"; Flags: ignoreversion
Source: "..\..\data\germania-one\OFL.txt"; DestDir: "{app}\licenses"; DestName: "GermaniaOne-OFL.txt"; Flags: ignoreversion
Source: "..\..\target\RavenswatchOverlay.zip"; DestDir: "{app}\overlay"; Components: overlay; Flags: dontcopy
Source: "{tmp}\install.json"; DestDir: "{app}\overlay"; Components: overlay; Flags: external ignoreversion

[Icons]
Name: "{group}\Ravenswatch Buddy"; Filename: "{app}\BuddyViewer.exe"; Components: viewer; Comment: "Browse recorded runs and saves"
Name: "{group}\Ravenswatch with Buddy"; Filename: "{app}\overlay\pythonw.exe"; Comment: "Play Ravenswatch with the overlay and automatic run recording"; Parameters: "-B overlay.py launch"; WorkingDir: "{app}\overlay"; IconFilename: "{app}\ravenswatch-buddy.exe"; Components: overlay

[Run]
Filename: "{app}\overlay\pythonw.exe"; Parameters: "-B overlay.py launch"; WorkingDir: "{app}\overlay"; Description: "Play Ravenswatch with Buddy and record runs"; Components: overlay; Flags: nowait postinstall skipifsilent unchecked
Filename: "{app}\BuddyViewer.exe"; Description: "Open Desktop Buddy to browse recordings"; Components: viewer; Flags: nowait postinstall skipifsilent

[Code]
var
  Paths: TInputDirWizardPage;
  Tools: String;
  Pending: Boolean;

function RunHelper(Dir, Args: String): String;
var
  Code: Integer;
  Detail: AnsiString;
  ErrorFile: String;
  Ran: Boolean;
begin
  Result := '';
  ErrorFile := ExpandConstant('{tmp}\buddy-error.txt');
  DeleteFile(ErrorFile);
  Ran := Exec(Dir + '\pythonw.exe', '-B overlay.py ' + Args + ' "' + ErrorFile + '"',
              Dir, SW_HIDE, ewWaitUntilTerminated, Code);
  if Ran and (Code = 0) then exit;
  Result := 'Buddy could not run the overlay helper. Check RSMM and the selected folders.';
  if LoadStringFromFile(ErrorFile, Detail) then Result := UTF8Decode(Detail);
  Log(Result);
  if Ran and (Args = 'remove') and (Code = 20) then begin
    if ExpandConstant('{param:LOCALONLY|0}') <> '1' then
      if SuppressibleMsgBox(Result + #13#10#13#10 +
        'Remove only the Buddy application and shortcuts? The mod may remain active. ' +
        'Remove Ravenswatch Buddy from the original profile in RSMM when available.',
        mbConfirmation, MB_YESNO or MB_DEFBUTTON2, IDNO) <> IDYES then Abort;
    Log('Leaving game and profile files untouched because an overlay dependency is missing.');
    Result := '';
  end;
end;

function RecommendOverlay: Boolean;
var
  Cli: String;
begin
  Result := False;
  if WizardSilent or
     RegKeyExists(HKCU, 'Software\Microsoft\Windows\CurrentVersion\Uninstall\{AD860892-56E4-4382-BCED-86E0A72A158D}_is1') or
     (ExpandConstant('{param:TYPE}') <> '') or
     (ExpandConstant('{param:COMPONENTS}') <> '') or
     (ExpandConstant('{param:LOADINF}') <> '') then exit;
  Cli := GetEnv('RSMM_CLI');
  if Cli <> '' then
    Result := FileExists(Cli) and (Lowercase(ExtractFileExt(Cli)) = '.exe')
  else
    Result := FileExists(ExpandConstant('{localappdata}\dev.rsmm.desktop\cli\current\rsmm.exe')) or
              FileExists(ExpandConstant('{localappdata}\Ravenswatch Mod Manager\rsmm.exe'));
end;

procedure InitializeWizard;
begin
  if RecommendOverlay then begin
    WizardSelectComponents('viewer,overlay');
    WizardForm.TypesCombo.ItemIndex := 1;  { both }
  end;
  Paths := CreateInputDirPage(wpSelectComponents, 'Set up the in-game overlay',
    'Close the game and Ravenswatch Mod Manager (RSMM) before installing.',
    'Keep the default for a new profile or select the active one. Setup downloads the signed RSMM CLI if missing, applies enabled mods and checks the loader.',
    False, '');
  Paths.Add('Game folder containing Ravenswatch.exe');
  Paths.Add('Active RSMM profile folder');
end;

function ShouldSkipPage(PageID: Integer): Boolean;
begin
  Result := (PageID = Paths.ID) and not WizardIsComponentSelected('overlay');
end;

function NextButtonClick(CurPageID: Integer): Boolean;
var
  Ini, Error: String;
begin
  Result := True;
  if CurPageID <> wpSelectComponents then exit;
  if not WizardIsComponentSelected('overlay') then begin
    Result := WizardIsComponentSelected('viewer') and
              not FileExists(ExpandConstant('{app}\overlay\install.json'));
    if not Result then SuppressibleMsgBox('Select at least one component. To remove an existing overlay, uninstall Buddy first.', mbError, MB_OK, IDOK);
    exit;
  end;
  if Tools <> '' then exit;
  ExtractTemporaryFiles('{app}\overlay\*');
  ExtractTemporaryFile('ravenswatch-buddy.exe');
  Tools := ExpandConstant('{tmp}\') + '{app}\overlay';
  Ini := ExpandConstant('{tmp}\paths.ini');
  Error := RunHelper(Tools, 'defaults "' + ExpandConstant('{app}') + '" "' + Ini + '"');
  if Error <> '' then RaiseException(Error);
  Paths.Values[0] := ExpandConstant('{param:GAME}');
  Paths.Values[1] := ExpandConstant('{param:PROFILE}');
  if Paths.Values[0] = '' then Paths.Values[0] := GetIniString('paths', 'game', '', Ini);
  if Paths.Values[1] = '' then Paths.Values[1] := GetIniString('paths', 'profile', '', Ini);
end;

function Directories: String;
begin
  Result := ' "' + RemoveBackslashUnlessRoot(Paths.Values[0]) + '" "' +
            RemoveBackslashUnlessRoot(Paths.Values[1]) + '"';
end;

function UpdateReadyMemo(Space, NewLine, UserInfo, Dir, InstallType, Components,
  Group, Tasks: String): String;
begin
  Result := Dir + NewLine + NewLine + Components;
  if WizardIsComponentSelected('overlay') then
    Result := Result + NewLine + NewLine + 'Apply enabled mods and check the RSMM loader and game data' +
      NewLine + Space + 'Game: ' + Paths.Values[0] +
      NewLine + Space + 'Profile: ' + Paths.Values[1];
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  Result := '';
  if WizardIsComponentSelected('overlay') then begin
    Result := RunHelper(Tools, 'install' + Directories + ' "' + ExpandConstant('{app}') +
      '" "' + ExpandConstant('{tmp}') + '"');
    Pending := Result = '';
  end;
end;

procedure CurStepChanged(Step: TSetupStep);
begin
  if Step = ssPostInstall then Pending := False;
end;

procedure DeinitializeSetup;
begin
  if Pending then RunHelper(Tools, 'rollback');
end;

procedure CurUninstallStepChanged(Step: TUninstallStep);
var
  Error: String;
begin
  if (Step = usUninstall) and FileExists(ExpandConstant('{app}\overlay\install.json')) then begin
    Error := RunHelper(ExpandConstant('{app}\overlay'), 'remove');
    if Error <> '' then begin
      SuppressibleMsgBox(Error, mbError, MB_OK, IDOK);
      Abort;
    end;
  end;
end;
