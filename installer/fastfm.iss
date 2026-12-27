#ifndef AppVersion
  #define AppVersion "0.1.0"
#endif
#ifndef AppArch
  #define AppArch "x64"
#endif
#ifndef BinPath
  #define BinPath "..\target\x86_64-pc-windows-msvc\release\fastfm.exe"
#endif
#ifndef OutDir
  #define OutDir "..\dist"
#endif

#if AppArch == "arm64"
  #define ArchAllowed "arm64"
  #define ArchMode "arm64"
#else
  #define ArchAllowed "x64compatible"
  #define ArchMode "x64compatible"
#endif

[Setup]
AppId={{7E8B4A1D-2F6C-4C3B-9D1A-5B8E3A1C9F04}
AppName=fastfm
AppVersion={#AppVersion}
AppVerName=fastfm {#AppVersion} ({#AppArch})
AppPublisher=fastfm
DefaultDirName={autopf}\fastfm
DefaultGroupName=fastfm
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
ArchitecturesAllowed={#ArchAllowed}
ArchitecturesInstallIn64BitMode={#ArchMode}
OutputDir={#OutDir}
OutputBaseFilename=fastfm-v{#AppVersion}-windows-{#AppArch}-setup
SetupIconFile=..\assets\fastfm.ico
UninstallDisplayIcon={app}\fastfm.exe
UninstallDisplayName=fastfm ({#AppArch})
Compression=lzma2/ultra64
SolidCompression=yes
WizardStyle=modern
CloseApplications=yes
RestartApplications=no
MinVersion=10.0.17763

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "Create a &Desktop shortcut"; GroupDescription: "Shortcuts:"; Flags: unchecked
Name: "contextmenu"; Description: "Add 'Open in fastfm' to File Explorer context menu (HKCU)"; GroupDescription: "Windows Integration:"
Name: "defaultfm"; Description: "Set fastfm as default Windows file manager (Folders, Drives, Win+E)"; GroupDescription: "Windows Integration:"; Flags: unchecked

[Files]
Source: "{#BinPath}"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\fastfm"; Filename: "{app}\fastfm.exe"
Name: "{autodesktop}\fastfm"; Filename: "{app}\fastfm.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\fastfm.exe"; Parameters: "--install-shell"; Flags: runhidden waituntilterminated; Tasks: contextmenu
Filename: "{app}\fastfm.exe"; Parameters: "--set-default-fm"; Flags: runhidden waituntilterminated; Tasks: defaultfm
Filename: "{app}\fastfm.exe"; Description: "Launch fastfm"; Flags: nowait postinstall skipifsilent

[UninstallRun]
Filename: "{app}\fastfm.exe"; Parameters: "--unset-default-fm"; Flags: runhidden waituntilterminated; RunOnceId: "FastFMUnsetDefault"
Filename: "{app}\fastfm.exe"; Parameters: "--uninstall-shell"; Flags: runhidden waituntilterminated; RunOnceId: "FastFMUninstallMenu"

[Code]
procedure StopFastFM;
var
  ResultCode: Integer;
begin
  Exec(ExpandConstant('{sys}\taskkill.exe'), '/F /IM fastfm.exe', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  StopFastFM;
  Result := '';
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if CurUninstallStep = usUninstall then
    StopFastFM;
end;

