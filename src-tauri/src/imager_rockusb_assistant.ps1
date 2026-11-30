$ErrorActionPreference = 'Stop'
$env:PSModulePath = [IO.Path]::Combine($PSHOME, 'Modules')
try {
    $tool = $env:LYNX_DRIVER_PATH
    $folder = Split-Path -Parent $tool
    $inf = Join-Path $folder 'rockusb.inf'
    $result = Start-Process -FilePath $tool -WorkingDirectory $folder -ArgumentList @('/i', ('"' + $inf + '"')) -Verb RunAs -WindowStyle Hidden -PassThru -Wait
    if ($result.ExitCode -eq 3010) { exit 4 }
    if ($result.ExitCode -ne 0) { exit 1 }
    $devices = @(Get-CimInstance Win32_PnPEntity -Filter 'Present = TRUE' |
        Where-Object { $_.PNPDeviceID -like 'USB\VID_2207*' -and $_.HardwareID -match 'VID_2207' -and !($_.PNPDeviceID -match '&MI_') })
    if (!$devices.Count) { exit 10 }
    if (@($devices | Where-Object { $_.Service -eq 'Rockusb' -and $_.ConfigManagerErrorCode -eq 0 }).Count) { exit 9 }
    exit 11
} catch {
    if ($_.Exception.GetBaseException().NativeErrorCode -eq 1223) { exit 3 }
    exit 1
}
