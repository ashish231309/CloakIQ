; CloakIQ (Rust) — the Windows installer for the off-the-shelf Rust build.
;
; Built by CI (see .github/workflows/branch-build.yml and build.yml) with:
;   ISCC.exe /DAppVersion=<version> rust\installer\cloakiq-rust.iss
;
; Installing registers the app the way Windows expects — an entry under
; Settings → Apps → Installed apps (with a proper uninstaller) and a
; Start-menu shortcut — instead of the bare portable zip, which Windows
; does not list anywhere. Per-user install (no administrator prompt), in
; the same spirit as the Electron app's NSIS installer.

#ifndef AppVersion
  #define AppVersion "0.0.0"
#endif

[Setup]
AppId={{A8F3D1C2-7B4E-4F9A-9C2D-5E6F7A8B9C0D}
AppName=CloakIQ (Rust)
AppVersion={#AppVersion}
AppVerName=CloakIQ (Rust) {#AppVersion}
AppPublisher=Ashish Kumar
AppPublisherURL=https://github.com/ashish231309/CloakIQ
AppSupportURL=https://github.com/ashish231309/CloakIQ
DefaultDirName={localappdata}\Programs\CloakIQ-Rust
DefaultGroupName=CloakIQ (Rust)
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
OutputDir=..\..\dist-rust
OutputBaseFilename=CloakIQ-{#AppVersion}-rust-setup
SetupIconFile=..\..\icon.ico
UninstallDisplayIcon={app}\icon.ico
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
CloseApplications=yes

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "..\target\release\cloakiq-app.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\target\release\cloakiq.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\README.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\icon.ico"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{group}\CloakIQ"; Filename: "{app}\cloakiq-app.exe"; IconFilename: "{app}\icon.ico"; Comment: "CloakIQ (Rust) — the interview overlay"
Name: "{userdesktop}\CloakIQ"; Filename: "{app}\cloakiq-app.exe"; IconFilename: "{app}\icon.ico"; Comment: "CloakIQ (Rust) — the interview overlay"; Tasks: desktopicon

[Run]
Filename: "{app}\cloakiq-app.exe"; Description: "{cm:LaunchProgram,CloakIQ}"; Flags: nowait postinstall skipifsilent unchecked
