; Інсталятор STRILA (Inno Setup 6).
; Збирається в CI: iscc /DAppVersion=0.5.0-beta /DSourceDir=dist\strila-0.5.0-beta-windows-x64 /DOutputDir=dist installer\strila.iss
; За замовчуванням ставить програму лише для поточного користувача, без прав адміністратора.

#ifndef AppVersion
  #define AppVersion "0.0.0-dev"
#endif
#ifndef SourceDir
  #error SourceDir must point to the unpacked release folder
#endif
#ifndef OutputDir
  #define OutputDir "."
#endif
#define NumericVersion Copy(AppVersion, 1, Pos("-", AppVersion + "-") - 1)

[Setup]
AppId={{6F0C2C55-0B5E-4B7B-9E36-5A2D8C1E7A41}
AppName=STRILA
AppVerName=STRILA {#AppVersion}
AppVersion={#AppVersion}
VersionInfoVersion={#NumericVersion}
AppPublisher=Yevhenii Khan
AppPublisherURL=https://github.com/yevheniikhan/strila
AppSupportURL=https://github.com/yevheniikhan/strila/issues
AppUpdatesURL=https://github.com/yevheniikhan/strila/releases
DefaultDirName={autopf}\STRILA
DefaultGroupName=STRILA
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.17763
LicenseFile={#SourceDir}\LICENSE
SetupIconFile=..\assets\strila.ico
UninstallDisplayIcon={app}\strila.exe
OutputDir={#OutputDir}
OutputBaseFilename=strila-{#AppVersion}-windows-x64-setup
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
CloseApplications=yes
RestartApplications=no

[Languages]
Name: "uk"; MessagesFile: "compiler:Languages\Ukrainian.isl"
Name: "en"; MessagesFile: "compiler:Default.isl"

[CustomMessages]
uk.DesktopIcon=Ярлик на робочому столі
en.DesktopIcon=Desktop shortcut
uk.OpenCable=Відкрити сторінку VB-Audio Cable (віртуальний мікрофон для перекладу вашого мовлення)
en.OpenCable=Open the VB-Audio Cable page (virtual microphone for translating your speech)
uk.CableNote=Віртуальний мікрофон не знайдено. Щоб учасники зустрічі чули переклад вашого мовлення, встановіть безкоштовний VB-Audio Cable (потрібні права адміністратора й перезавантаження). Сторінку можна відкрити на останньому кроці.
en.CableNote=No virtual microphone found. For meeting participants to hear the translation of your speech, install the free VB-Audio Cable (needs administrator rights and a restart). You can open its page on the last step.
uk.RemoveData=Видалити також налаштування STRILA, завантажені компоненти (ffmpeg, yt-dlp) і моделі (Whisper, HT-Demucs)?%n%nВаші записи, транскрипти й діалоги в теці документів залишаться. Ключі API лишаться в диспетчері облікових даних Windows; їх можна видалити там.
en.RemoveData=Also remove STRILA settings, downloaded components (ffmpeg, yt-dlp) and models (Whisper, HT-Demucs)?%n%nYour recordings, transcripts and dialogues in the Documents folder stay. API keys stay in Windows Credential Manager; you can remove them there.
uk.Guide=Посібник
en.Guide=Guide to

[Tasks]
Name: "desktopicon"; Description: "{cm:DesktopIcon}"; Flags: unchecked

[Files]
Source: "{#SourceDir}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{autoprograms}\STRILA"; Filename: "{app}\strila.exe"
Name: "{autoprograms}\{cm:Guide} STRILA"; Filename: "{app}\docs\uk\user-guide.md"; Languages: uk
Name: "{autoprograms}\{cm:Guide} STRILA"; Filename: "{app}\docs\en\user-guide.md"; Languages: en
Name: "{autodesktop}\STRILA"; Filename: "{app}\strila.exe"; Tasks: desktopicon

[Run]
Filename: "https://vb-audio.com/Cable/"; Description: "{cm:OpenCable}"; Flags: postinstall shellexec skipifsilent; Check: not CableInstalled
Filename: "{app}\strila.exe"; Description: "{cm:LaunchProgram,STRILA}"; Flags: postinstall nowait skipifsilent
; оновлення з самої програми йде в тихому режимі: після нього STRILA запускається знову
Filename: "{app}\strila.exe"; Flags: nowait; Check: WizardSilent

[Code]
// VB-Audio Cable ставить драйвер у System32\drivers; назва файлу залежить від версії Windows.
function CableInstalled(): Boolean;
var
  Names: array[0..2] of String;
  I: Integer;
begin
  Result := False;
  Names[0] := 'vbaudio_cable64_win10.sys';
  Names[1] := 'vbaudio_cable64_win7.sys';
  Names[2] := 'vbaudio_cable64arm_win10.sys';
  for I := 0 to 2 do
    if FileExists(ExpandConstant('{sys}\drivers\') + Names[I]) then
    begin
      Result := True;
      Exit;
    end;
end;

// Під час видалення: на запит користувача прибрати й дані програми (налаштування, компоненти, моделі).
procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if (CurUninstallStep = usPostUninstall) and not UninstallSilent() then
    if MsgBox(ExpandConstant('{cm:RemoveData}'), mbConfirmation, MB_YESNO or MB_DEFBUTTON2) = IDYES then
    begin
      DelTree(ExpandConstant('{userappdata}\STRILA'), True, True, True);
      DelTree(ExpandConstant('{localappdata}\STRILA'), True, True, True);
      DelTree(ExpandConstant('{localappdata}\StemSplitter\stem-splitter-core\cache\models'), True, True, True);
    end;
end;

procedure CurPageChanged(CurPageID: Integer);
begin
  if (CurPageID = wpReady) and not CableInstalled() then
    WizardForm.ReadyMemo.Lines.Add(#13#10 + ExpandConstant('{cm:CableNote}'));
end;
