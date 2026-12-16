; Sora Aura Windows Installer Script (Inno Setup 6)
; Per-user installation by default (ZERO UAC Admin prompt!) with optional
; system-wide override dialog via PrivilegesRequiredOverridesAllowed=dialog.
;
; Build directly with:
;   iscc /DMyAppVersion=1.0.0 /DSourceDir="..\dist\SoraAura-v1.0.0-win64-portable" /DOutputDir="..\dist" packaging\SoraAura.iss

#ifndef MyAppVersion
  #define MyAppVersion "1.0.0"
#endif

#ifndef SourceDir
  #define SourceDir "..\dist\SoraAura-v" + MyAppVersion + "-win64-portable"
#endif

#ifndef OutputDir
  #define OutputDir "..\dist"
#endif

#define MyAppName "Sora Aura"
#define MyAppShortName "SoraAura"
#define MyAppPublisher "NhsPhu"
#define MyAppURL "https://github.com/NhsPhu/Sora-Aura"
#define MyAppExeName "bin\SoraAura.exe"
#define MyDaemonExeName "bin\SoraAuraDaemon.exe"
#define MyCliExeName "bin\SoraAuraCli.exe"

[Setup]
AppId={{8F6C2B54-3C7A-4D89-B2E1-9A74C8F1E205}
AppName={#MyAppName}
AppVersion={#MyAppVersion}
AppVerName={#MyAppName} {#MyAppVersion}
AppPublisher={#MyAppPublisher}
AppPublisherURL={#MyAppURL}
AppSupportURL={#MyAppURL}/issues
AppUpdatesURL={#MyAppURL}/releases
; Installs per-user into %LOCALAPPDATA%\Programs\SoraAura by default (zero UAC prompt).
DefaultDirName={localappdata}\Programs\SoraAura
DefaultGroupName={#MyAppName}
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.19041
SetupIconFile=..\assets\icons\SoraAura.ico
UninstallDisplayIcon={app}\{#MyAppExeName}
UninstallDisplayName={#MyAppName}
LicenseFile=..\LICENSE-MIT
OutputDir={#OutputDir}
OutputBaseFilename=SoraAura-v{#MyAppVersion}-win64-setup
Compression=lzma2/ultra64
SolidCompression=yes
WizardStyle=modern
CloseApplications=yes
RestartApplications=no

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked
Name: "autostart"; Description: "Start Sora Aura with Windows"; GroupDescription: "Startup:"

[Files]
Source: "{#SourceDir}\bin\SoraAura.exe"; DestDir: "{app}\bin"; Flags: ignoreversion
Source: "{#SourceDir}\bin\SoraAuraDaemon.exe"; DestDir: "{app}\bin"; Flags: ignoreversion
Source: "{#SourceDir}\bin\SoraAuraCli.exe"; DestDir: "{app}\bin"; Flags: ignoreversion
Source: "{#SourceDir}\ext\sora_taskbar_tap.dll"; DestDir: "{app}\ext"; Flags: ignoreversion
Source: "{#SourceDir}\assets\shaders\*.wgsl"; DestDir: "{app}\assets\shaders"; Flags: ignoreversion
Source: "{#SourceDir}\assets\widgets\*"; DestDir: "{app}\assets\widgets"; Flags: ignoreversion recursesubdirs createallsubdirs
Source: "{#SourceDir}\licenses\LICENSE-MIT"; DestDir: "{app}\licenses"; Flags: ignoreversion
Source: "{#SourceDir}\licenses\LICENSE-APACHE"; DestDir: "{app}\licenses"; Flags: ignoreversion
Source: "{#SourceDir}\licenses\THIRD-PARTY-NOTICES.txt"; DestDir: "{app}\licenses"; Flags: ignoreversion
Source: "{#SourceDir}\README.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#SourceDir}\CHANGELOG.md"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
; Start Menu launches bin\SoraAura.exe, which automatically starts bin\SoraAuraDaemon.exe if needed.
Name: "{autoprograms}\{#MyAppName}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; Comment: "Launch Sora Aura"
Name: "{autoprograms}\{#MyAppName}\Uninstall {#MyAppName}"; Filename: "{uninstallexe}"
Name: "{autodesktop}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; Tasks: desktopicon; Comment: "Launch Sora Aura"

[Registry]
; Clean up legacy autostart keys if upgrading from an older version.
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueName: "RustWallpaperEngine"; Flags: deletevalue
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueName: "AuraEngine"; Flags: deletevalue
; Optional HKCU Run entry (requires zero Admin privileges and cleans up cleanly on uninstall).
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "{#MyAppShortName}"; ValueData: """{app}\{#MyDaemonExeName}"""; Flags: uninsdeletevalue; Tasks: autostart

[Run]
Filename: "{app}\{#MyAppExeName}"; Description: "{cm:LaunchProgram,{#StringChange(MyAppName, '&', '&&')}}"; Flags: nowait postinstall skipifsilent

[UninstallRun]
; Gracefully stop SoraAuraDaemon BEFORE deleting files so Windows taskbar
; translucency and native static desktop wallpaper restore 100% cleanly.
Filename: "{app}\{#MyCliExeName}"; Parameters: "quit"; Flags: runhidden waituntilterminated; RunOnceId: "StopSoraAuraDaemon"

[Code]
function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  CliPaths: array[0..2] of String;
  I: Integer;
  ResultCode: Integer;
begin
  Result := '';
  CliPaths[0] := ExpandConstant('{app}\{#MyCliExeName}');
  CliPaths[1] := ExpandConstant('{app}\SoraAuraCli.exe');
  CliPaths[2] := ExpandConstant('{app}\wallpaper-cli.exe');
  for I := 0 to 2 do
  begin
    if FileExists(CliPaths[I]) then
    begin
      Exec(CliPaths[I], 'quit', ExtractFileDir(CliPaths[I]), SW_HIDE, ewWaitUntilTerminated, ResultCode);
      Sleep(350);
    end;
  end;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  DataDir: String;
begin
  if CurUninstallStep = usPostUninstall then
  begin
    DataDir := ExpandConstant('{localappdata}\SoraAura');
    if DirExists(DataDir) and (not UninstallSilent) then
    begin
      if MsgBox(
        'Do you also want to remove Sora Aura user settings, library database, and logs in:' + #13#10 + DataDir + '?',
        mbConfirmation,
        MB_YESNO or MB_DEFBUTTON2
      ) = IDYES then
      begin
        DelTree(DataDir, True, True, True);
      end;
    end;
  end;
end;
