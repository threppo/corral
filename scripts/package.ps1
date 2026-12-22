<#
Makes the files that go with a release from one finished corral.exe:
  corral-portable.zip   Corral\corral.exe and Corral\corral-data (install-update-spec 5)
  winget\*.yaml         the manifests for Windows Package Manager (install-update-spec 6)
Usage: scripts\package.ps1 -Exe <corral.exe> -Tag v0.8.0-alpha -Out <new or empty folder>
#>
param([Parameter(Mandatory)][string]$Exe, [Parameter(Mandatory)][string]$Tag, [Parameter(Mandatory)][string]$Out)
$ErrorActionPreference = 'Stop'
if ($Tag -notmatch '^v(\d+\.\d+\.\d+)(-[a-z]+)?$') { throw "Not a release tag: $Tag" }
$version = $Matches[1]
$Exe = (Resolve-Path -LiteralPath $Exe).Path
if ((Test-Path -LiteralPath $Out) -and (Get-ChildItem -LiteralPath $Out -Force | Select-Object -First 1)) { throw "'$Out' is not empty." }
New-Item -ItemType Directory -Force -Path "$Out\zip\Corral\corral-data", "$Out\winget" | Out-Null
$Out = (Resolve-Path -LiteralPath $Out).Path

Copy-Item -LiteralPath $Exe -Destination "$Out\zip\Corral\corral.exe"
Set-Content -LiteralPath "$Out\zip\Corral\corral-data\READ ME.txt" -Encoding ascii -Value @'
This folder makes Corral portable: its settings, layout, backups and logs stay in here.
Without this folder, Corral keeps them in your Windows user folder instead.
'@
Compress-Archive -LiteralPath "$Out\zip\Corral" -DestinationPath "$Out\corral-portable.zip"
Remove-Item -LiteralPath "$Out\zip" -Recurse

$hash = (Get-FileHash -LiteralPath $Exe -Algorithm SHA256).Hash
$project = 'https://github.com/threppo/corral'
$head = "PackageIdentifier: threppo.Corral`nPackageVersion: $version`n"
$schema = { param($kind) "# yaml-language-server: `$schema=https://aka.ms/winget-manifest.$kind.1.10.0.schema.json`n`n" }
$files = @{
    'threppo.Corral.yaml'              = (& $schema 'version') + $head + @"
DefaultLocale: en-US
ManifestType: version
ManifestVersion: 1.10.0
"@
    'threppo.Corral.installer.yaml'    = (& $schema 'installer') + $head + @"
Platform:
- Windows.Desktop
MinimumOSVersion: 10.0.19041.0
InstallerType: exe
Scope: user
InstallModes:
- silent
InstallerSwitches:
  Silent: --install
  SilentWithProgress: --install
  Interactive: --install
UpgradeBehavior: install
ElevationRequirement: elevationProhibited
ProductCode: Corral
Installers:
- Architecture: x64
  InstallerUrl: $project/releases/download/$Tag/corral.exe
  InstallerSha256: $hash
ManifestType: installer
ManifestVersion: 1.10.0
"@
    'threppo.Corral.locale.en-US.yaml' = (& $schema 'defaultLocale') + $head + @"
PackageLocale: en-US
Publisher: Corral project
PublisherUrl: https://github.com/threppo
PublisherSupportUrl: $project/issues
PackageName: Corral
PackageUrl: $project
License: GPL-3.0-or-later
LicenseUrl: $project/blob/main/LICENSE
ShortDescription: A desktop icon organizer for Windows.
Description: Corral keeps desktop icons in groups, shows folders on the desktop and sorts new files by your rules. Your files stay where they are.
Tags:
- desktop
- icons
- organizer
ReleaseNotesUrl: $project/releases/tag/$Tag
ManifestType: defaultLocale
ManifestVersion: 1.10.0
"@
}
foreach ($name in $files.Keys) { [IO.File]::WriteAllText("$Out\winget\$name", $files[$name].Replace("`r`n", "`n") + "`n") }
"Packaged $version ($($hash.Substring(0, 8))) in $Out"
