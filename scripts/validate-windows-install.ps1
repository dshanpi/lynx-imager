param(
  [Parameter(Mandatory = $true)][string]$CurrentInstaller,
  [string]$BaselineInstaller,
  [string]$BaselineVersion
)

# Runs only on an isolated CI runner with no connected hardware or saved tasks.
$ErrorActionPreference = 'Stop'
$expectedVersion = (Get-Content (Join-Path $PSScriptRoot '../package.json') | ConvertFrom-Json).version
if ([bool]$BaselineInstaller -ne [bool]$BaselineVersion) {
  throw 'Baseline installer and version must be supplied together.'
}

function Invoke-Installer([string]$Path, [string[]]$Arguments) {
  $process = Start-Process -FilePath $Path -ArgumentList $Arguments -PassThru
  if (-not $process.WaitForExit(180000)) { throw "Installer timed out: $Path" }
  if ($process.ExitCode -ne 0) { throw "Installer failed with $($process.ExitCode): $Path" }
}

function Get-InstalledDirectory([string]$Version) {
  $directory = (Get-ItemProperty 'HKCU:\Software\DshanPI\LYNX Imager').'(default)'
  $displayVersion = (Get-ItemProperty 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\LYNX Imager').DisplayVersion
  if ($displayVersion -ne $Version) { throw "Installed version is $displayVersion, expected $Version" }
  if ($directory -notmatch "app-$([regex]::Escape($Version))-\d+$") {
    throw "Incorrect versioned install directory: $directory"
  }
  if (-not (Test-Path (Join-Path $directory 'lynx-imager.exe'))) { throw 'Installed executable missing.' }
  return $directory
}

function Start-TestApplication([string]$Directory) {
  $application = Start-Process -FilePath (Join-Path $Directory 'lynx-imager.exe') -PassThru
  Start-Sleep -Seconds 10
  if ($application.HasExited) { throw "Installed LYNX exited early with $($application.ExitCode)." }
  if (!$application.MainWindowHandle) { throw 'LYNX did not expose a closable window.' }
  return $application
}

function Assert-Replaced($Application, [string]$PreviousDirectory) {
  if (!$Application.WaitForExit(2000) -or $Application.ExitCode -ne 0) { throw 'Installer did not close the running application normally.' }
  if (Test-Path (Join-Path $PreviousDirectory 'lynx-imager.exe')) { throw 'Installer left the previous executable behind.' }
}

if ($BaselineInstaller) {
  Invoke-Installer $BaselineInstaller @('/S')
  $baselineDirectory = Get-InstalledDirectory $BaselineVersion
  $baselineApplication = Start-TestApplication $baselineDirectory
}
$customRoot = Join-Path $env:TEMP ("LYNX Install " + [Guid]::NewGuid().ToString('N'))
Invoke-Installer $CurrentInstaller @('/S', "/D=$customRoot")
$directory = Get-InstalledDirectory $expectedVersion
if ((Split-Path $directory) -ne $customRoot) { throw 'Installer ignored the selected folder.' }
if ($BaselineInstaller -and $directory -eq $baselineDirectory) { throw 'Upgrade reused the old program directory.' }
if ($BaselineInstaller) { Assert-Replaced $baselineApplication $baselineDirectory }
$application = Start-TestApplication $directory

# Same-version reinstall is required even when 0.1.0 has no upgrade baseline.
Invoke-Installer $CurrentInstaller @('/S', '/UPDATE')
Assert-Replaced $application $directory
$directory = Get-InstalledDirectory $expectedVersion
if ((Split-Path $directory) -ne $customRoot) { throw 'Reinstallation lost the selected folder.' }
$application = Start-TestApplication $directory
if (!$application.CloseMainWindow() -or !$application.WaitForExit(15000)) { throw 'New installation did not close normally.' }
Invoke-Installer (Join-Path $directory 'uninstall.exe') @('/S')
$deadline = (Get-Date).AddSeconds(30)
while ((Test-Path (Join-Path $directory 'lynx-imager.exe')) -and (Get-Date) -lt $deadline) {
  Start-Sleep -Milliseconds 250
}
if (Test-Path (Join-Path $directory 'lynx-imager.exe')) { throw 'Uninstall left the application executable behind.' }
