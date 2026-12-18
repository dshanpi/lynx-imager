# Only called for a newly staged R6 COM117 directory.
[CmdletBinding()]
param([Parameter(Mandatory)][string]$Directory)
$ErrorActionPreference = 'Stop'
if (-not (Select-String -LiteralPath (Join-Path $Directory 'lynx_ui_test.py') -SimpleMatch 'PAIRING_SERIAL = "COM117"' -Quiet)) {
    throw 'Not a COM117 staging directory'
}
$docs = Join-Path $PSScriptRoot '../docs/engineering'
foreach ($file in 'R6-AUTHORIZATION.md','R4-PROTOCOL.md','IMAGER-A1-LINUX-RO.md') {
    $text = (Get-Content -LiteralPath (Join-Path $docs $file) -Raw -Encoding utf8).Replace('COM114','COM117')
    $text = "> 本包为 R6 COM117 专版。先读 README-COM117.md。以下协议中的串口已按本版更新。"+[Environment]::NewLine+[Environment]::NewLine+$text
    $text | Set-Content -LiteralPath (Join-Path $Directory $file) -Encoding utf8NoBOM -NoNewline
}
Copy-Item -LiteralPath (Join-Path $docs 'R6-COM117.md') -Destination (Join-Path $Directory 'README-COM117.md')
