#ifndef AppVersion
  #define AppVersion "0.1.0"
#endif

#ifndef SourceExe
  #define SourceExe "..\target\release\tinysay.exe"
#endif

#ifndef OutputDir
  #define OutputDir "..\dist"
#endif

#define AppName "TinySay"
#define AppPublisher "TinySay"
#define AppURL "https://github.com/q0wqex/TinySay"
#define AppExeName "tinysay.exe"
#define AutostartRunKey "Software\Microsoft\Windows\CurrentVersion\Run"

[Setup]
AppId={{A7F3C9E2-4B1D-4E8A-9C6F-2D5B8E1A4F70}
AppName={#AppName}
AppVersion={#AppVersion}
AppVerName={#AppName} {#AppVersion}
AppPublisher={#AppPublisher}
AppPublisherURL={#AppURL}
AppSupportURL={#AppURL}/issues
AppUpdatesURL={#AppURL}/releases
DefaultDirName={autopf}\{#AppName}
DefaultGroupName={#AppName}
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
LicenseFile=..\LICENSE
SetupIconFile=..\assets\icon.ico
UninstallDisplayIcon={app}\{#AppExeName}
UninstallDisplayName={#AppName}
OutputDir={#OutputDir}
OutputBaseFilename=tinysay-setup-windows-x86_64
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
CloseApplications=yes
CloseApplicationsFilter={#AppExeName}

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"
Name: "russian"; MessagesFile: "compiler:Languages\Russian.isl"

[CustomMessages]
english.DesktopIconDesc=Create a &desktop shortcut
russian.DesktopIconDesc=Создать ярлык на &рабочем столе
english.AutostartDesc=Start TinySay automatically when signing in
russian.AutostartDesc=Запускать TinySay автоматически при входе в систему
english.RemoveDataPrompt=Do you also want to delete downloaded speech models and settings?%n%n(Your models are stored in %%LOCALAPPDATA%%\tinysay and settings in %%APPDATA%%\tinysay.)
russian.RemoveDataPrompt=Удалить также скачанные языковые модели и настройки?%n%n(Модели хранятся в %%LOCALAPPDATA%%\tinysay, настройки — в %%APPDATA%%\tinysay.)

[Tasks]
Name: "desktopicon"; Description: "{cm:DesktopIconDesc}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked
Name: "autostart"; Description: "{cm:AutostartDesc}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "{#SourceExe}"; DestDir: "{app}"; DestName: "{#AppExeName}"; Flags: ignoreversion

[Icons]
Name: "{group}\{#AppName}"; Filename: "{app}\{#AppExeName}"
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\{#AppExeName}"; Tasks: desktopicon

[Registry]
Root: HKCU; Subkey: "{#AutostartRunKey}"; ValueType: string; ValueName: "{#AppName}"; ValueData: """{app}\{#AppExeName}"" --autostart"; Flags: uninsdeletevalue; Tasks: autostart

[Run]
Filename: "{app}\{#AppExeName}"; Description: "{cm:LaunchProgram,{#StringChange(AppName, '&', '&&')}}"; Flags: nowait postinstall skipifsilent

[Code]
procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  LocalDataDir: String;
  ConfigDataDir: String;
begin
  if CurUninstallStep = usPostUninstall then
  begin
    { Always remove autostart entry, even if it was enabled inside the app rather than during setup. }
    RegDeleteValue(HKCU, '{#AutostartRunKey}', '{#AppName}');

    LocalDataDir := ExpandConstant('{localappdata}\tinysay');
    ConfigDataDir := ExpandConstant('{userappdata}\tinysay');

    if (not UninstallSilent) and (DirExists(LocalDataDir) or DirExists(ConfigDataDir)) then
    begin
      if MsgBox(CustomMessage('RemoveDataPrompt'), mbConfirmation, MB_YESNO or MB_DEFBUTTON2) = IDYES then
      begin
        if DirExists(LocalDataDir) then
          DelTree(LocalDataDir, True, True, True);
        if DirExists(ConfigDataDir) then
          DelTree(ConfigDataDir, True, True, True);
      end;
    end;
  end;
end;
