; Inputs are staged by installer.mjs in a new temporary directory.
[Setup]
; Keep the official 3.2.0 AppId forever: Inno reuses its uninstall log and install path.
#define Family "local.mathbank.desktop-p10."
#define StableId Family + "3.2.0.c396741"
AppId={#StableId}
SetupMutex={#StableId}.Setup
AppName=MathBank
AppVersion={#Version}
AppVerName=MathBank {#Version} ({#Revision})
VersionInfoVersion={#Version}.0
VersionInfoProductName=MathBank
VersionInfoDescription=MathBank 桌面安装程序
DefaultDirName={localappdata}\Programs\MathBank\Desktop
DefaultGroupName=MathBank
UninstallDisplayIcon={app}\MathBank.exe
SetupIconFile=MathBank.ico
OutputDir=.
OutputBaseFilename=MathBank-{#Version}-Windows-x64-Setup
ArchitecturesAllowed=x64os
ArchitecturesInstallIn64BitMode=x64os
MinVersion=10.0
PrivilegesRequired=lowest
UsePreviousAppDir=yes
UsePreviousGroup=yes
UsePreviousTasks=yes
DisableDirPage=auto
DisableProgramGroupPage=yes
DisableWelcomePage=no
DirExistsWarning=no
AllowUNCPath=no
AllowRootDirectory=no
CloseApplications=no
RestartApplications=no
WizardStyle=modern
Compression=lzma2
SolidCompression=yes

[Tasks]
Name: "desktopicon"; Description: "在桌面创建快捷方式"; Flags: unchecked

[Files]
Source: "MathBank.exe"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{group}\MathBank"; Filename: "{app}\MathBank.exe"; WorkingDir: "{app}"
Name: "{userdesktop}\MathBank"; Filename: "{app}\MathBank.exe"; WorkingDir: "{app}"; Tasks: desktopicon

[Code]
const
  UninstallRoot = 'Software\Microsoft\Windows\CurrentVersion\Uninstall';
  ProductKey = UninstallRoot + '\{#StableId}_is1';
  Official320 = 'e153e7a3412a73043e6d3c723148304db549e57cdb9142fd232e7f29885c2ef4';
var
  OldFile, OldDigest, BackupFile: String;
  PayloadStarted, Committed: Boolean;

function Attributes(Name: String): LongWord;
  external 'GetFileAttributesW@kernel32.dll stdcall';
function OpenForWrite(Name: String; Access, Share, Security, Creation, Flags, Template: LongWord): THandle;
  external 'CreateFileW@kernel32.dll stdcall';
function CloseFileHandle(Handle: THandle): Boolean;
  external 'CloseHandle@kernel32.dll stdcall';

function PlainPath(P: String): Boolean;
var A: LongWord; Parent: String;
begin
  Result := False;
  P := RemoveBackslashUnlessRoot(P);
  if (Length(P) < 4) or (Copy(P, 2, 2) <> ':\') or (Pos(':', Copy(P, 3, Length(P))) <> 0) or
     (CompareText(ExpandFileName(P), P) <> 0) then Exit;
  repeat
    A := Attributes(P);
    if (A <> $FFFFFFFF) and ((A and $400) <> 0) then Exit;
    Parent := ExtractFileDir(P);
    if CompareText(Parent, P) = 0 then Break;
    P := Parent;
  until Length(P) <= 3;
  Result := True;
end;

function OwnShortcut(P, Target: String): Boolean;
var Shell, Link: Variant;
begin
  Result := not FileExists(P);
  if Result then Exit;
  if not PlainPath(P) then Exit;
  try
    Shell := CreateOleObject('WScript.Shell');
    Link := Shell.CreateShortcut(P);
    Result := CompareText(Link.TargetPath, Target) = 0;
  except
    Result := False;
  end;
end;

function FamilyState(var Registered: Boolean): String;
var Names: TArrayOfString; I: Integer;
begin
  Result := ''; Registered := False;
  if not RegKeyExists(HKCU64, UninstallRoot) then Exit;
  if not RegGetSubkeyNames(HKCU64, UninstallRoot, Names) then begin
    Result := '无法核对已安装版本，未更改任何题库。'; Exit;
  end;
  for I := 0 to GetArrayLength(Names) - 1 do
    if Pos(Lowercase('{#Family}'), Lowercase(Names[I])) = 1 then begin
      if CompareText(Names[I], '{#StableId}_is1') <> 0 then begin
        Result := '检测到其他独立登记的 MathBank 版本。请先备份并确认各自题库的位置，再到 Windows 设置卸载不再使用的旧版。安装器不会替你选择、删除或合并题库。';
        Exit;
      end;
      Registered := True;
    end;
end;

function CanReplace(P: String): Boolean;
var H: THandle;
begin
  H := OpenForWrite(P, $40000000, 0, 0, 3, 0, 0);
  Result := H <> THandle(-1);
  if Result then CloseFileHandle(H);
end;
function InitializeSetup(): Boolean;
begin
  Result := True;
  if (ParamCount > 0) and (CompareText(ParamStr(1), '/VerifyMathBank') = 0) then
  begin
    Result := False;
    ExtractTemporaryFile('MathBank.exe');
    if CompareText(GetSHA256OfFile(ExpandConstant('{tmp}\MathBank.exe')), '{#Digest}') = 0 then
      Log('MathBank payload verified {#Digest}');
  end;
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
var Registered: Boolean;
    Dest, InstalledDir, RegisteredDir, Exe, DisplayVersion, FileVersion, Digest, Saved, Uninstaller, DesktopIcon: String;
    V, NewV: Int64;
begin
  Result := FamilyState(Registered);
  if Result <> '' then Exit;
  Dest := RemoveBackslashUnlessRoot(ExpandConstant('{app}'));
  Exe := AddBackslash(Dest) + 'MathBank.exe';
  if not PlainPath(Exe) or (Pos('\mathbank-data\', Lowercase(AddBackslash(Dest))) <> 0) then begin
    Result := '安装位置不是普通本地程序目录。'; Exit;
  end;
  if Registered then begin
    if not RegQueryStringValue(HKCU64, ProductKey, 'InstallLocation', InstalledDir) or
       not RegQueryStringValue(HKCU64, ProductKey, 'Inno Setup: App Path', RegisteredDir) or
       (CompareText(Dest, RemoveBackslashUnlessRoot(InstalledDir)) <> 0) or
       (CompareText(Dest, RemoveBackslashUnlessRoot(RegisteredDir)) <> 0) then begin
      Result := '更新只能使用已登记的原安装目录；不会另建空题库。'; Exit;
    end;
    if not RegQueryStringValue(HKCU64, ProductKey, 'UninstallString', Uninstaller) then Uninstaller := '';
    Uninstaller := RemoveQuotes(Uninstaller);
    if not PlainPath(Uninstaller) or not FileExists(Uninstaller) or
       (CompareText(ExtractFileDir(Uninstaller), Dest) <> 0) then begin
      Result := '原卸载信息不完整，已停止更新。'; Exit;
    end;
    if not RegQueryStringValue(HKCU64, ProductKey, 'DisplayVersion', DisplayVersion) or
       not GetVersionNumbersString(Exe, FileVersion) or (FileVersion <> DisplayVersion + '.0') or
       not StrToVersion(FileVersion, V) or not StrToVersion('{#Version}.0', NewV) then begin
      Result := '程序与已登记版本不一致，已停止更新。'; Exit;
    end;
    if ComparePackedVersion(V, NewV) >= 0 then begin
      Result := '已安装相同或更新的版本，不执行重复安装或降级。'; Exit;
    end;
    if DisplayVersion = '3.2.0' then Digest := Official320
    else if not RegQueryStringValue(HKCU64, 'Software\{#StableId}', 'MathBankPayloadSHA256', Digest) then Digest := '';
    if (Length(Digest) <> 64) or (CompareText(GetSHA256OfFile(Exe), Digest) <> 0) then begin
      Result := '已安装的程序文件与原始安装包不一致，已停止更新。'; Exit;
    end;
    if not CanReplace(Exe) then begin
      Result := '无法替换程序。请保存工作，完全退出 MathBank（包括后台服务）后重试。'; Exit;
    end;
    OldFile := Exe; OldDigest := Digest;
    BackupFile := AddBackslash(Dest) + 'MathBank-' + DisplayVersion + '.exe.bak';
    if not PlainPath(BackupFile) or DirExists(BackupFile) then begin
      Result := '无法安全保存原程序，未更新。'; Exit;
    end;
  end else if DirExists(Dest) or FileExists(Dest) then begin
    Result := '首次安装必须选择不存在的新目录；不会接管未登记目录或已有题库。'; Exit;
  end;
  DesktopIcon := ExpandConstant('{userdesktop}\MathBank.lnk');
  if not OwnShortcut(ExpandConstant('{group}\MathBank.lnk'), Exe) or
     (WizardIsTaskSelected('desktopicon') and not OwnShortcut(DesktopIcon, Exe)) then begin
    Result := '同名快捷方式指向其他位置。请先核对并保留原快捷方式。'; Exit;
  end;
  if Registered then begin
    if not FileExists(BackupFile) and not CopyFile(OldFile, BackupFile, True) then begin
      Result := '无法保留原程序副本，未更新。'; Exit;
    end;
    Saved := GetSHA256OfFile(BackupFile);
    if CompareText(Saved, OldDigest) <> 0 then begin
      Result := '原程序备份校验失败，未执行更新。'; Exit;
    end;
    Log('MathBank update: ' + DisplayVersion + ' -> {#Version}, preserving library in place.');
  end;
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if CurStep = ssInstall then PayloadStarted := True;
  if CurStep = ssPostInstall then Committed := True;
end;

procedure DeinitializeSetup;
begin
  if PayloadStarted and not Committed and (BackupFile <> '') and FileExists(BackupFile) then begin
    if CompareText(GetSHA256OfFile(BackupFile), OldDigest) <> 0 then Exit;
    if FileExists(OldFile) then begin
      if CompareText(GetSHA256OfFile(OldFile), OldDigest) = 0 then Exit;
      if CompareText(GetSHA256OfFile(OldFile), '{#Digest}') <> 0 then Exit;
    end;
    if not CopyFile(BackupFile, OldFile, False) then Log('Could not restore program; verified .exe.bak retained.');
  end;
end;

[Registry]
Root: HKCU64; Subkey: "Software\{#StableId}"; ValueType: string; ValueName: "MathBankPayloadSHA256"; ValueData: "{#Digest}"; Flags: uninsdeletevalue uninsdeletekeyifempty

[Messages]
SetupAppTitle=安装
SetupWindowTitle=%1 安装向导
WelcomeLabel1=欢迎安装 [name]
WelcomeLabel2=将为当前用户安装 [name/ver]。%n%n运行需要 Microsoft Edge WebView2。安装程序不会下载运行库。请先关闭 MathBank，并备份重要题库。%n%n更新会沿用已登记的正式安装目录，只替换程序文件，不移动、合并或删除题库和附件。首次安装会在启动时创建题库。
ClickNext=点击“下一步”继续，或点击“取消”退出。
ButtonBack=上一步(&B)
ButtonNext=下一步(&N)
ButtonInstall=安装(&I)
ButtonFinish=完成(&F)
ButtonCancel=取消
ButtonOK=确定
ButtonYes=是(&Y)
ButtonNo=否(&N)
ButtonWizardBrowse=浏览(&R)...
ButtonBrowse=浏览(&B)...
ButtonNewFolder=新建文件夹
BrowseDialogTitle=选择文件夹
BrowseDialogLabel=选择上级目录，并为程序指定一个新文件夹。
NewFolderName=新建文件夹
WizardSelectDir=选择安装位置
SelectDirDesc=要将 [name] 安装到哪里？
SelectDirLabel3=首次安装请选择一个当前用户可写的新目录。
SelectDirBrowseLabel=使用下方路径或点击“浏览”选择位置。请勿手动选择旧程序目录；更新会自动使用原目录。
DiskSpaceMBLabel=至少需要 [mb] MB 可用磁盘空间。
DiskSpaceGBLabel=至少需要 [gb] GB 可用磁盘空间。
WizardSelectTasks=快捷方式
SelectTasksDesc=选择安装时创建的快捷方式
SelectTasksLabel2=安装程序会添加开始菜单入口。你也可以选择创建桌面快捷方式。
WizardReady=准备安装
ReadyLabel1=即将安装 [name]。
ReadyLabel2a=点击“安装”开始，或点击“上一步”更改设置。
ReadyLabel2b=点击“安装”开始。
ReadyMemoDir=安装位置
ReadyMemoGroup=开始菜单
ReadyMemoTasks=附加任务
WizardPreparing=准备安装
PreparingDesc=正在检查 [name] 的安装条件。
WizardInstalling=正在安装
InstallingLabel=正在安装 [name]，请稍候。
StatusCreateDirs=正在创建目录…
StatusExtractFiles=正在提取程序文件…
StatusCreateIcons=正在创建快捷方式…
StatusSavingUninstall=正在保存卸载信息…
StatusRunProgram=即将完成安装…
StatusRollback=正在撤销更改…
FinishedHeadingLabel=[name] 安装完成
FinishedLabel=可以从开始菜单启动 [name]。
FinishedLabelNoIcons=[name] 已安装。
ClickFinish=点击“完成”退出安装向导。
ExitSetupTitle=退出安装
ExitSetupMessage=安装尚未完成。确定退出吗？
UninstallAppTitle=卸载
UninstallAppFullTitle=卸载 %1
ConfirmUninstall=确定卸载 %1 吗？已创建的 MathBank-data 题库将保留。
WizardUninstalling=正在卸载
UninstallStatusLabel=正在卸载 %1，请稍候。
StatusUninstalling=正在卸载 %1…
UninstalledAll=已卸载 %1。请妥善保管已有题库。
UninstalledMost=已卸载 %1。部分文件已保留，请核对题库位置。
