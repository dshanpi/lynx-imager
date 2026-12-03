# Run after the user commits to installing or removing a registered version.
param([Parameter(Mandatory)][string]$ProductName, [Parameter(Mandatory)][string]$Manufacturer,
      [Parameter(Mandatory)][ValidatePattern('^[0-9A-Za-z.-]+$')][string]$Version)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'imager-install-location.ps1')
$removeOnly = [IO.File]::Exists((Join-Path $PSScriptRoot 'remove-previous'))
$prepared = $null
$result = 4
try {
    $base = [Microsoft.Win32.RegistryKey]::OpenBaseKey('CurrentUser', 'Registry64')
    $uninstallKey = "Software\Microsoft\Windows\CurrentVersion\Uninstall\$ProductName"
    $key = $base.OpenSubKey($uninstallKey)
    $product = $base.OpenSubKey("Software\$Manufacturer\$ProductName")
    $expectedName = $ProductName
    $dirValue = ''
    if (!$key -and $ProductName -eq 'LYNX Imager' -and $Manufacturer -eq 'DshanPI') {
        $uninstallKey = 'Software\Microsoft\Windows\CurrentVersion\Uninstall\DshanPI.LYNXImager'
        $key = $base.OpenSubKey($uninstallKey)
        $expectedName = 'DshanPI LYNX Imager'
        $dirValue = 'InstallDir'
    }
    $directory = if ($key) { ([string]$key.GetValue('InstallLocation')).Trim('"') }
    if ($removeOnly) {
        $shown = [IO.File]::ReadAllText((Join-Path $PSScriptRoot 'previous-dir.txt')).Trim('"')
        if ([string]$directory -ne $shown) { throw 'The installed version changed. Reopen setup.' }
    } else {
        $result = 5
        $requested = [IO.File]::ReadAllText((Join-Path $PSScriptRoot 'install-root.txt'))
        $root = Get-ImagerInstallRoot $requested $directory
        $prepared = Join-Path $root ("app-$Version-" + [DateTime]::UtcNow.Ticks)
        if ([IO.Directory]::Exists($prepared)) { $prepared = $null; throw 'The destination is in use.' }
        [void][IO.Directory]::CreateDirectory($prepared)
        [IO.File]::WriteAllText((Join-Path $PSScriptRoot 'prepared-dir.txt'), $prepared, [Text.UnicodeEncoding]::new($false, $false))
        $result = 4
    }
    if ($key) {
        $defaultRoot = Join-Path $env:LOCALAPPDATA "DshanPI\$ProductName"
        $legacy = Join-Path $env:LOCALAPPDATA $ProductName
        $registeredRoot = if ($product) { $product.GetValue('InstallRoot') }
        $registryDir = if ($product) { $product.GetValue($dirValue) }
        $uninstaller = [IO.Path]::Combine($directory, 'uninstall.exe')
        if (!$directory -or $directory -ne [IO.Path]::GetFullPath($directory) -or
            ($directory -ne $legacy -and ([IO.Path]::GetDirectoryName($directory) -notin @($defaultRoot,$registeredRoot) -or
             [IO.Path]::GetFileName($directory) -notmatch '^app-[0-9A-Za-z.-]+-\d+$')) -or
            $registryDir -ne $directory -or $key.GetValue('DisplayName') -ne $expectedName -or
            $key.GetValue('Publisher') -ne $Manufacturer -or
            ([string]$key.GetValue('UninstallString')).Trim('"') -ne $uninstaller) {
            throw 'Unrecognized installation registration.'
        }
        $entry = Get-Item -LiteralPath $uninstaller -Force
        while ($entry) {
            if ($entry.Attributes -band [IO.FileAttributes]::ReparsePoint) { throw 'Linked installation path.' }
            if ($entry -is [IO.FileInfo]) { $entry = $entry.Directory } else { $entry = $entry.Parent }
        }
        $exe = Join-Path $directory 'lynx-imager.exe'
        & "$PSScriptRoot\imager-process-guard.ps1" -CloseInstalledExe $exe -ProductName $ProductName
        if ($LASTEXITCODE -ne 0) { $result = $LASTEXITCODE; throw 'The installed application is busy.' }

        # _?= keeps the old uninstaller synchronous. Updates retain shortcuts
        # for retargeting. An explicit uninstall removes them with the program.
        $arguments = if ($removeOnly) { "/S _?=$directory" } else { "/S /UPDATE _?=$directory" }
        $process = Start-Process -FilePath $uninstaller -ArgumentList $arguments -WorkingDirectory $env:TEMP -WindowStyle Hidden -PassThru -Wait
        if ($process.ExitCode -ne 0 -or [IO.File]::Exists($exe) -or $base.OpenSubKey($uninstallKey)) {
            throw 'The previous uninstaller did not complete.'
        }
        if ([IO.File]::Exists($uninstaller)) { [IO.File]::Delete($uninstaller) }
        if ([IO.Directory]::Exists($directory) -and !(Get-ChildItem -LiteralPath $directory -Force)) {
            [IO.Directory]::Delete($directory)
        }
    }
    $result = 0
} catch {
    Write-Output $_.Exception.Message
} finally {
    if ($key) { $key.Dispose() }
    if ($product) { $product.Dispose() }
    if ($base) { $base.Dispose() }
    if ($result -and $prepared -and [IO.Directory]::Exists($prepared)) { [IO.Directory]::Delete($prepared, $false) }
}
exit $result
