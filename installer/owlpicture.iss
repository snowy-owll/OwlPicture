; The installer, for Inno Setup 6.7. From the project folder, after a release build:
;   ISCC /DVersion=0.1.1 installer\owlpicture.iss
; It installs for the current user only and asks for no administrator rights.
; WinGet runs it with /WINGET=SnowyOwl.OwlPicture, which is written beside the
; program: it then offers WinGet's command for updating (src/place.rs).

#ifndef Version
  #error Give the version: /DVersion=0.1.1
#endif
; Where src/associate.rs writes; a test of the installer has a place of its own.
#ifndef Root
  #define Root "Software"
#endif

[Setup]
; Never to be changed: Windows and WinGet know the program by it.
AppId=SnowyOwl.OwlPicture
AppName=OwlPicture
AppVersion={#Version}
AppVerName=OwlPicture {#Version}
AppPublisher=Snowy Owl
AppPublisherURL=https://github.com/snowy-owll/OwlPicture
AppSupportURL=https://github.com/snowy-owll/OwlPicture/issues
AppUpdatesURL=https://github.com/snowy-owll/OwlPicture/releases
VersionInfoVersion={#Version}
SourceDir=..
OutputDir=.
OutputBaseFilename=OwlPicture-{#Version}-x64-setup
SetupIconFile=assets\owlpicture.ico
UninstallDisplayIcon={app}\OwlPicture.exe
UninstallDisplayName=OwlPicture
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
DefaultDirName={autopf}\OwlPicture
DisableProgramGroupPage=yes
; Windows reads the "Open with" entries again after installing and removing.
ChangesAssociations=yes
CloseApplications=yes
RestartApplications=no
WizardStyle=modern
Compression=lzma2/max
SolidCompression=yes

[Languages]
Name: "en"; MessagesFile: "compiler:Default.isl"
Name: "ru"; MessagesFile: "compiler:Languages\Russian.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "target\release\OwlPicture.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "LICENSE"; DestDir: "{app}"; Flags: ignoreversion
Source: "THIRD-PARTY-LICENSES.txt"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\OwlPicture"; Filename: "{app}\OwlPicture.exe"
Name: "{autodesktop}\OwlPicture"; Filename: "{app}\OwlPicture.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\OwlPicture.exe"; Description: "{cm:LaunchProgram,OwlPicture}"; Flags: nowait postinstall skipifsilent

[UninstallDelete]
Type: files; Name: "{app}\winget.txt"

[Code]
procedure CurStepChanged(Step: TSetupStep);
var
  Package: String;
begin
  Package := ExpandConstant('{param:WINGET|}');
  if (Step = ssPostInstall) and (Package <> '') then
    SaveStringToFile(ExpandConstant('{app}\winget.txt'), Package, False);
end;

// The entries the program made in "Open with", unless another copy of it
// has taken them over.
procedure CurUninstallStepChanged(Step: TUninstallStep);
var
  Kind, Command: String;
begin
  if Step <> usPostUninstall then
    Exit;
  Kind := '{#Root}\Classes\OwlPicture.Picture';
  if not RegQueryStringValue(HKCU, Kind + '\shell\open\command', '', Command) then
    Exit;
  if CompareText(Command, ExpandConstant('"{app}\OwlPicture.exe" "%1"')) <> 0 then
    Exit;
  RegDeleteValue(HKCU, '{#Root}\RegisteredApplications', 'OwlPicture');
  RegDeleteKeyIncludingSubkeys(HKCU, '{#Root}\OwlPicture');
  RegDeleteKeyIncludingSubkeys(HKCU, Kind);
end;
