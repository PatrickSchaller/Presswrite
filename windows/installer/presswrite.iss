; Presswrite's installer, built with Inno Setup 6 (https://jrsoftware.org/isinfo.php).
; It installs for the current user only, so it needs no administrator rights,
; and downloads the speech model during setup. CI builds it from the app folder
; that scripts\build.ps1 makes, after scripts\get-model.ps1 has put
; silero_vad_v4.onnx in app\models:
;
;   ISCC.exe /DVersion=0.1.0 installer\presswrite.iss
;
; The result is installer\Output\PresswriteSetup-<version>.exe.

#ifndef Version
  #define Version "0.0.0"
#endif

[Setup]
; Keep this id: Windows recognizes later versions as updates of the same app.
AppId={{6F3D2B8E-4C1A-4E7B-9A55-0D2C8B71E4A3}
AppName=Presswrite
AppVersion={#Version}
AppVerName=Presswrite {#Version}
AppPublisher=Presswrite
DefaultDirName={localappdata}\Programs\Presswrite
DisableDirPage=yes
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
OutputBaseFilename=PresswriteSetup-{#Version}
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
SetupIconFile=..\assets\presswrite.ico
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
; Windows 10 1809, the first with everything Presswrite uses.
MinVersion=10.0.17763
UninstallDisplayIcon={app}\presswrite.exe
UninstallDisplayName=Presswrite
; Quit a running Presswrite before replacing it.
CloseApplications=force
RestartApplications=no

[Tasks]
Name: startup; Description: "Start Presswrite when I sign in"

[Files]
Source: "..\app\presswrite.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\app\presswrite-transcribe.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\app\DirectML.dll"; DestDir: "{app}"; Flags: ignoreversion
; Silero voice detection (2 MB, MIT), checksummed by get-model.ps1. Bundled
; rather than downloaded: some networks refuse raw.githubusercontent.com (#11).
Source: "..\app\models\silero_vad_v4.onnx"; DestDir: "{app}\models"; Flags: ignoreversion
Source: "..\app\*.pdb"; DestDir: "{app}"; Flags: ignoreversion
; Natural cleanup: the helper, llama.cpp's DLLs and the C++ runtime they need.
Source: "..\app\cleanup\*"; DestDir: "{app}\cleanup"; Flags: ignoreversion
; Licenses of llama.cpp and the cleanup model, shared with the Mac app.
Source: "..\..\Notices\*"; DestDir: "{app}\Notices"; Flags: ignoreversion

[Icons]
Name: "{userprograms}\Presswrite"; Filename: "{app}\presswrite.exe"
Name: "{userstartup}\Presswrite"; Filename: "{app}\presswrite.exe"; Tasks: startup

[Run]
Filename: "{app}\presswrite.exe"; Description: "Start Presswrite"; Flags: nowait postinstall skipifsilent

[UninstallDelete]
; The models were downloaded by setup, so they go with the app. Your settings
; and log in %APPDATA%\Presswrite stay.
Type: filesandordirs; Name: "{app}\models"

[Code]
const
  Parakeet = 'https://huggingface.co/istupakov/parakeet-tdt-0.6b-v2-onnx/resolve/0bbb45a3365852604aef28b538a8f066f4ccaa85/';
  ModelFolder = 'parakeet-tdt-0.6b-v2-int8\';

var
  DownloadPage: TDownloadWizardPage;
  Names: array of String;

{ The same files and SHA-256 checksums as scripts\get-model.ps1, except
  silero_vad_v4.onnx, which is in [Files]. }
procedure Want(Url, Name, Sha256: String);
var
  Count: Integer;
begin
  if FileExists(ExpandConstant('{app}\models\') + Name) then
    Exit;
  DownloadPage.Add(Url, ExtractFileName(Name), Sha256);
  Count := GetArrayLength(Names);
  SetArrayLength(Names, Count + 1);
  Names[Count] := Name;
end;

procedure InitializeWizard;
begin
  DownloadPage := CreateDownloadPage('Downloading the speech model',
    'Presswrite recognizes speech on your PC with NVIDIA''s Parakeet model (about 660 MB), and applies spoken corrections with a small cleanup model (about 810 MB). This happens once.', nil);
end;

function NextButtonClick(CurPageID: Integer): Boolean;
begin
  Result := True;
  if CurPageID <> wpReady then
    Exit;
  DownloadPage.Clear;
  SetArrayLength(Names, 0);
  Want(Parakeet + 'encoder-model.int8.onnx', ModelFolder + 'encoder-model.int8.onnx', '3e0581fda6ab843888b51e56d7ee78b6d5bc3237ec113af1f732d1d5286aa155');
  Want(Parakeet + 'decoder_joint-model.int8.onnx', ModelFolder + 'decoder_joint-model.int8.onnx', 'a449f49acd68979d418651dd2dcb737cc0f1bf0225e009e29ee326354edbf7d3');
  Want(Parakeet + 'nemo128.onnx', ModelFolder + 'nemo128.onnx', 'a9fde1486ebfcc08f328d75ad4610c67835fea58c73ba57e3209a6f6cf019e9f');
  Want(Parakeet + 'vocab.txt', ModelFolder + 'vocab.txt', 'ec182b70dd42113aff6c5372c75cac58c952443eb22322f57bbd7f53977d497d');
  { Natural cleanup (natural_cleanup in the settings): the model the Mac app bundles. }
  Want('https://github.com/PatrickSchaller/Presswrite/releases/download/models-v1/openwhispr-cleanup-0.8b-v1-Q8_0.gguf', 'openwhispr-cleanup-0.8b-v1-Q8_0.gguf', '6a243402b9b85258f8e3f0dfcd93fd3b13120950d08e7197f7191c24484ed7bf');
  if GetArrayLength(Names) = 0 then
    Exit;
  DownloadPage.Show;
  try
    try
      DownloadPage.Download;
    except
      if not DownloadPage.AbortedByUser then
        SuppressibleMsgBox(AddPeriod(GetExceptionMessage), mbCriticalError, MB_OK, IDOK);
      Result := False;
    end;
  finally
    DownloadPage.Hide;
  end;
end;

{ Downloads land in the temporary folder; move them into the models folder. }
procedure CurStepChanged(CurStep: TSetupStep);
var
  I: Integer;
  Source, Target: String;
begin
  if CurStep <> ssPostInstall then
    Exit;
  for I := 0 to GetArrayLength(Names) - 1 do
  begin
    Source := ExpandConstant('{tmp}\') + ExtractFileName(Names[I]);
    Target := ExpandConstant('{app}\models\') + Names[I];
    ForceDirectories(ExtractFileDir(Target));
    if not FileCopy(Source, Target, False) then
      RaiseException('Couldn''t save ' + Target);
    DeleteFile(Source);
  end;
end;
