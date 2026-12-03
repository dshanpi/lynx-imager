# Without CloseInstalledExe this is a read-only guard, also used by the uninstaller.
param([string]$CloseInstalledExe, [string]$ProductName = 'LYNX Imager', [string]$ProgramDirectory)

$ErrorActionPreference = 'Stop'
try {
  $root = [IO.Path]::GetFullPath((Join-Path $env:LOCALAPPDATA "DshanPI\$ProductName")) + '\'
  $filter = "Name='lynx-imager.exe' OR Name='openixcli.exe' OR Name='openrockcli.exe' OR Name='uuu.exe' OR Name='dfu-util.exe' OR Name='openocd.exe'"
  $userSid = [Security.Principal.WindowsIdentity]::GetCurrent().User.Value
  $installDir = if ($CloseInstalledExe) { [IO.Path]::GetDirectoryName($CloseInstalledExe) + '\' }
  $guardDir = if ($ProgramDirectory) { [IO.Path]::GetFullPath($ProgramDirectory).TrimEnd('\') + '\' }
  $windows = @()
  foreach ($process in (Get-CimInstance Win32_Process -Filter $filter)) {
    if ($CloseInstalledExe -and $process.ExecutablePath -eq $CloseInstalledExe) {
      $owner = Invoke-CimMethod -InputObject $process -MethodName GetOwnerSid
      if ($owner.ReturnValue -ne 0 -or $owner.Sid -ne $userSid) { exit 3 }
      $app = Get-Process -Id $process.ProcessId -ErrorAction SilentlyContinue
      if ($app -and !$app.HasExited) {
        if ($app.Path -ne $CloseInstalledExe -or $app.SessionId -ne [Diagnostics.Process]::GetCurrentProcess().SessionId) { exit 3 }
        # Elevated card workers use the same executable but have no GUI.
        if ($app.MainWindowHandle -ne [IntPtr]::Zero) { $windows += $app }
      }
      continue
    }
    # Let the registered GUI ask the user even when its own flasher is present.
    # Check the entire directory again after the GUI has handled WM_CLOSE.
    if ($installDir -and $process.ExecutablePath -and $process.ExecutablePath.StartsWith($installDir, [StringComparison]::OrdinalIgnoreCase)) { continue }
    if ($guardDir -and $process.ExecutablePath -and $process.ExecutablePath.StartsWith($guardDir, [StringComparison]::OrdinalIgnoreCase)) { exit 2 }
    if ($process.ExecutablePath -and $process.ExecutablePath.StartsWith($root, [StringComparison]::OrdinalIgnoreCase)) { exit 2 }
    if ($process.Name -eq 'lynx-imager.exe' -or !$process.ExecutablePath) {
      $owner = Invoke-CimMethod -InputObject $process -MethodName GetOwnerSid
      if ($owner.ReturnValue -ne 0) { exit 3 }
      if ($owner.Sid -eq $userSid) {
        if ($process.Name -eq 'lynx-imager.exe') { exit 2 }
        exit 3
      }
    }
  }
  # WM_CLOSE goes through Imager's native hardware/task guard. A veto, hidden
  # window or timeout leaves the installation intact.
  foreach ($app in $windows) {
    if (!$app.HasExited -and (!$app.CloseMainWindow() -or !$app.WaitForExit(12000))) { exit 2 }
  }
  if ($installDir) {
    foreach ($process in (Get-CimInstance Win32_Process -Filter $filter)) {
      if ($process.ExecutablePath -and $process.ExecutablePath.StartsWith($installDir, [StringComparison]::OrdinalIgnoreCase)) { exit 2 }
      if (!$process.ExecutablePath) {
        $owner = Invoke-CimMethod -InputObject $process -MethodName GetOwnerSid
        if ($owner.ReturnValue -ne 0 -or $owner.Sid -eq $userSid) { exit 3 }
      }
    }
  }
  exit 0
} catch {
  exit 3
}
