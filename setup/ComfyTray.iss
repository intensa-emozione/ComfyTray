#define Version "3.10.3"
#define StartupName "ComfyTray (Setup)"
#ifndef InputDir
  #define InputDir ".."
#endif
#define PawnHash "1f519a22e47187f70a1379a48ca604981c4fcf694f4e65b734aaa74a9fba3032"
#define HardwareHash GetSHA256OfFile(InputDir + "\hardware\HardwareSetup.exe")

[Setup]
SetupIconFile=..\native\resources\ComfyTray.ico
AppId={{BA4894C3-0858-434D-ADBD-86C6D6637450}
AppName=ComfyTray
AppVersion={#Version}
VersionInfoVersion={#Version}.0
PrivilegesRequired=lowest
ArchitecturesAllowed=x64os
DefaultDirName={localappdata}\Programs\ComfyTray
DisableProgramGroupPage=yes
UsePreviousTasks=yes
RestartApplications=no
UninstallDisplayIcon={app}\ComfyTray.exe
OutputDir=output
OutputBaseFilename=ComfyTray-Setup-{#Version}
WizardStyle=modern
Compression=lzma2

[Languages]
Name: "ru"; MessagesFile: "compiler:Languages\Russian.isl"

[Tasks]
Name: "autostart"; Description: "Запускать ComfyTray при входе в Windows"; GroupDescription: "Дополнительно:"; Flags: unchecked
Name: "hardware"; Description: "Температуры CPU и GPU через PawnIO (для учётной записи администратора)"; GroupDescription: "Дополнительно:"; Flags: unchecked checkedonce; Check: not WizardSilent

[Files]
Source: "{#InputDir}\ComfyTray.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\THIRD-PARTY-NOTICES.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#InputDir}\hardware\HardwareSetup.exe"; Flags: dontcopy
Source: "Verify-PawnIO.ps1"; Flags: dontcopy

[Icons]
Name: "{userprograms}\ComfyTray\ComfyTray"; Filename: "{app}\ComfyTray.exe"; Parameters: "--start"
Name: "{userprograms}\ComfyTray\Настройки"; Filename: "{app}\ComfyTray.exe"; Parameters: "--settings"
Name: "{userstartup}\{#StartupName}"; Filename: "{app}\ComfyTray.exe"; Parameters: "--start"; WorkingDir: "{app}"; Tasks: autostart; Check: not HasPortableStartupShortcut

[InstallDelete]
Type: files; Name: "{userprograms}\ComfyTray\Мониторинг.lnk"
Type: files; Name: "{app}\Monitor\BlackSharp.Core.dll"
Type: files; Name: "{app}\Monitor\ComfyTrayMonitor.exe"
Type: files; Name: "{app}\Monitor\DiskInfoToolkit.dll"
Type: files; Name: "{app}\Monitor\HidSharp-LICENSE.txt"
Type: files; Name: "{app}\Monitor\HidSharp.dll"
Type: files; Name: "{app}\Monitor\LibreHardwareMonitorLib.dll"
Type: files; Name: "{app}\Monitor\LICENSE"
Type: files; Name: "{app}\Monitor\RAMSPDToolkit-NDD.dll"
Type: files; Name: "{app}\Monitor\Sources.txt"
Type: files; Name: "{app}\Monitor\System.Buffers.dll"
Type: files; Name: "{app}\Monitor\System.Memory.dll"
Type: files; Name: "{app}\Monitor\System.Numerics.Vectors.dll"
Type: files; Name: "{app}\Monitor\System.Runtime.CompilerServices.Unsafe.dll"
Type: files; Name: "{app}\Monitor\THIRD-PARTY-NOTICES.txt"
Type: dirifempty; Name: "{app}\Monitor"
Type: files; Name: "{userstartup}\{#StartupName}.lnk"; Tasks: not autostart

[Run]
Filename: "{app}\ComfyTray.exe"; Parameters: "--start"; Flags: nowait

[UninstallRun]
Filename: "{app}\ComfyTray.exe"; Parameters: "--stop"; Flags: skipifdoesntexist; RunOnceId: "Stop"

[Code]
function HasPortableStartupShortcut: Boolean;
begin
  Result := FileExists(ExpandConstant('{userstartup}\ComfyTray.lnk'));
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  I: Integer;
begin
  Result := '';
  if FindWindowByClassName('ComfyTray.Controller') <> 0 then begin
    PostMessage(FindWindowByClassName('ComfyTray.Controller'), $0010, 0, 0);
    for I := 1 to 50 do begin
      if FindWindowByClassName('ComfyTray.Controller') = 0 then exit;
      Sleep(100);
    end;
    Result := 'Закройте ComfyTray и повторите установку.';
  end;
end;

function PawnPresent: Boolean;
begin
  Result := RegKeyExists(HKLM64, 'SYSTEM\CurrentControlSet\Services\PawnIO');
end;

procedure RunElevated(const Name, Hash: String);
var
  Path: String;
  Code: Integer;
begin
  Path := ExpandConstant('{tmp}\') + Name;
  if CompareText(GetSHA256OfFile(Path), Hash) <> 0 then
    RaiseException('Контрольная сумма файла не совпадает: ' + Name);
  if not ShellExec('runas', Path, '', ExpandConstant('{tmp}'), SW_SHOW, ewWaitUntilTerminated, Code) then
    RaiseException(Name + ': ' + SysErrorMessage(Code));
  if Code = 3010 then
    RaiseException('Требуется перезагрузка Windows. После неё при необходимости повторите установку датчика.');
  if Code <> 0 then
    RaiseException(Name + ': код завершения ' + IntToStr(Code));
end;

procedure InstallHardware;
var
  Code: Integer;
begin
  if not PawnPresent then begin
    if MsgBox('Для датчика нужен системный драйвер PawnIO. Скачать официальный установщик 2.2.0 с GitHub (namazso/PawnIO.Setup) и запустить с правами администратора?' + #13#10#13#10 +
      'Выберите подписанную версию Official. Условия и сведения о драйвере: https://pawnio.eu/' + #13#10 +
      'При отказе ComfyTray продолжит работу без датчика.', mbConfirmation, MB_YESNO or MB_DEFBUTTON2) <> IDYES then
      exit;
    WizardForm.StatusLabel.Caption := 'Загрузка и проверка PawnIO…';
    DownloadTemporaryFile('https://github.com/namazso/PawnIO.Setup/releases/download/2.2.0/PawnIO_setup.exe',
      'PawnIO_setup.exe', '{#PawnHash}', nil);
    ExtractTemporaryFile('Verify-PawnIO.ps1');
    if not Exec(ExpandConstant('{sys}\WindowsPowerShell\v1.0\powershell.exe'),
      ExpandConstant('-NoProfile -NonInteractive -ExecutionPolicy Bypass -File "{tmp}\Verify-PawnIO.ps1"'),
      '', SW_HIDE, ewWaitUntilTerminated, Code) or (Code <> 0) then
      RaiseException('Не удалось подтвердить цифровую подпись namazso.eu для PawnIO.');
    RunElevated('PawnIO_setup.exe', '{#PawnHash}');
    if not PawnPresent then
      RaiseException('Служба PawnIO не найдена. Проверьте установку драйвера.');
  end;
  WizardForm.StatusLabel.Caption := 'Установка аппаратного датчика…';
  ExtractTemporaryFile('HardwareSetup.exe');
  RunElevated('HardwareSetup.exe', '{#HardwareHash}');
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if (CurStep = ssPostInstall) and not WizardSilent and WizardIsTaskSelected('hardware') then
    try
      InstallHardware;
    except
      MsgBox('Установка дополнительных компонентов не завершена.' + #13#10 +
        GetExceptionMessage + #13#10 + 'Основная программа ComfyTray установлена.', mbInformation, MB_OK);
    end;
end;
