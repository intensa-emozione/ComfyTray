#define Dir "{commonpf64}\ComfyTray\Hardware"
[Setup]
SetupIconFile=..\native\resources\ComfyTray.ico
AppId={{02A8BA06-47E0-466C-BCBB-94429686DDCA}
AppName=ComfyTray Hardware
AppVersion=3.10.3
VersionInfoVersion=3.10.3.0
PrivilegesRequired=admin
ArchitecturesAllowed=x64os
ArchitecturesInstallIn64BitMode=x64os
DefaultDirName={#Dir}
DisableDirPage=yes
UsePreviousAppDir=no
DisableProgramGroupPage=yes
DisableWelcomePage=yes
DisableReadyPage=yes
DisableFinishedPage=yes
OutputDir=..\hardware
OutputBaseFilename=HardwareSetup
UninstallFilesDir={#Dir}
UninstallDisplayIcon={#Dir}\ComfyTrayHardware.exe
RestartApplications=no
Compression=lzma2

[Languages]
Name: "ru"; MessagesFile: "compiler:Languages\Russian.isl"

[Files]
Source: "..\hardware\dist\ComfyTrayHardware.exe"; DestDir: "{#Dir}"; Flags: ignoreversion
Source: "..\hardware\dist\*"; Excludes: "ComfyTrayHardware.exe"; DestDir: "{#Dir}"; Flags: ignoreversion recursesubdirs
Source: "Task.ps1"; DestDir: "{#Dir}"; Flags: ignoreversion

[Code]
function RunTask(const Action: String): Boolean;
var
  Code: Integer;
begin
  Result := Exec(ExpandConstant('{sys}\WindowsPowerShell\v1.0\powershell.exe'),
    ExpandConstant('-NoProfile -NonInteractive -ExecutionPolicy Bypass -File "{#Dir}\Task.ps1" ') + Action,
    ExpandConstant('{sys}'), SW_HIDE, ewWaitUntilTerminated, Code) and (Code = 0);
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  Result := '';
  if FileExists(ExpandConstant('{commonpf64}\ComfyTray\ComfyTraySensor.exe')) then begin
    Result := 'Уже установлен датчик ComfyTray для Ryzen. Одновременно запускать два датчика не требуется.';
    exit;
  end;
  if FileExists(ExpandConstant('{#Dir}\Task.ps1')) then
    if not RunTask('Stop') then Result := 'Не удалось остановить предыдущую версию датчика.';
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if CurStep = ssPostInstall then
    if not RunTask('Install') then
      RaiseException('Не удалось запустить датчик. Проверьте драйвер PawnIO и Планировщик заданий.');
end;

function InitializeUninstall(): Boolean;
begin
  Result := RunTask('Remove');
  if not Result then MsgBox('Не удалось удалить задание ComfyTray Hardware.', mbError, MB_OK);
end;
