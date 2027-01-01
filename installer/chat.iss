#ifndef MyAppVersion
  #error Define MyAppVersion from the Cargo workspace version
#endif

[Setup]
AppId={{8E8D3F1A-6B2C-4C7D-9F41-3A7B5D2E6C10}
AppName=Chat
AppVersion={#MyAppVersion}
DefaultDirName={autopf}\Chat
DefaultGroupName=Chat
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
OutputDir=..\dist-installer
OutputBaseFilename=Chat-Setup-{#MyAppVersion}-x64
SetupIconFile=..\qt\resources\app\chat.ico
UninstallDisplayIcon={app}\client.exe
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
CloseApplications=yes

[Tasks]
Name: "desktopicon"; Description: "Create desktop shortcuts for both Chat clients"; GroupDescription: "Additional icons:"; Flags: checkedonce

[Files]
Source: "..\dist\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{autodesktop}\Chat (Qt)"; Filename: "{app}\client.exe"; WorkingDir: "{app}"; Tasks: desktopicon
Name: "{autodesktop}\Chat (Rust)"; Filename: "{app}\chat-desktop.exe"; WorkingDir: "{app}"; Tasks: desktopicon
Name: "{group}\Chat (Qt)"; Filename: "{app}\client.exe"; WorkingDir: "{app}"
Name: "{group}\Chat (Rust)"; Filename: "{app}\chat-desktop.exe"; WorkingDir: "{app}"
Name: "{group}\Uninstall Chat"; Filename: "{uninstallexe}"

[Run]
Filename: "{app}\client.exe"; Description: "Launch Chat (Qt)"; Flags: nowait postinstall skipifsilent
Filename: "{app}\chat-desktop.exe"; Description: "Launch Chat (Rust)"; Flags: nowait postinstall skipifsilent unchecked
