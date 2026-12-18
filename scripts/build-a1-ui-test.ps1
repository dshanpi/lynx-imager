# Run in a VS developer PowerShell with Node and the regular LYNX build prerequisites.
[CmdletBinding()]
param([Parameter(Mandatory)][string]$OutputDirectory, [switch]$RamMaintenance, [switch]$RememberedUpgrades, [switch]$EarlyConsent, [switch]$Com117)
if ($Com117) { $EarlyConsent = $true }
if ($RememberedUpgrades -or $EarlyConsent) { $RamMaintenance = $true }
$ErrorActionPreference = 'Stop'
$repository = Split-Path -Parent $PSScriptRoot
$stage = [IO.Path]::GetFullPath($OutputDirectory, (Get-Location).Path)
if (Test-Path -LiteralPath $stage) { throw 'Choose a new, empty output location.' }
$tauri = Join-Path $repository 'src-tauri'
$web = Join-Path $stage 'test-dist'
$relative = [IO.Path]::GetRelativePath($tauri, $web).Replace('\','/')
if ([IO.Path]::IsPathRooted($relative)) { throw 'Use an output directory on the same drive as the repository.' }
if ($web -match '[%!"&|<>^]') { throw 'Unsupported shell characters in output path.' }
$root = Join-Path $stage 'portable'
$target = Join-Path (Split-Path -Parent $stage) 'a1-ui-test-cargo-target'
$envKeys = 'LYNX_A1_READ_ONLY','VITE_LYNX_UI_TEST','CARGO_TARGET_DIR'
$prior = @{}
foreach ($key in $envKeys) { $prior[$key] = [Environment]::GetEnvironmentVariable($key) }
Push-Location -LiteralPath $repository
try {
    New-Item -ItemType Directory -Path (Join-Path $root 'bin') -Force | Out-Null
    $config = Join-Path $stage 'test-build.json'
    @{
        bundle = @{createUpdaterArtifacts = $false}
        build = @{
            beforeBuildCommand = "npm run build -- --outDir ""$web"""
            frontendDist = $relative
        }
    } | ConvertTo-Json -Depth 4 | Set-Content -LiteralPath $config -Encoding utf8NoBOM
    $env:LYNX_A1_READ_ONLY = '1'
    $env:VITE_LYNX_UI_TEST = '1'
    $env:CARGO_TARGET_DIR = $target
    $feature = if ($RamMaintenance) { 'a1-ram-maintenance' } else { 'a1-ui-test' }
    $binary = if ($RamMaintenance) { 'lynx-imager-ui-r4.exe' } else { 'lynx-imager-ui-r3.exe' }
    if ($EarlyConsent) {
        $feature = if ($Com117) { 'a1-com117' } else { 'a1-early-consent' }
        $binary = 'lynx-imager-ui-r6.exe'
        Copy-Item -LiteralPath 'docs/engineering/R6-AUTHORIZATION.md','scripts/a1_r6_example.py','tests/imager/a1_early_test.py' -Destination $root
        Copy-Item -LiteralPath 'scripts/manage-a1-authorizations-r6.cmd' -Destination (Join-Path $root '管理 A1 升级授权.cmd')
    } elseif ($RememberedUpgrades) {
        $feature = 'a1-remembered-upgrades'
        $binary = 'lynx-imager-ui-r5.exe'
        Copy-Item -LiteralPath 'docs/engineering/R5-AUTHORIZATION.md','scripts/a1_r5_example.py' -Destination $root
        Copy-Item -LiteralPath 'scripts/manage-a1-authorizations.cmd' -Destination (Join-Path $root '管理 A1 升级授权.cmd')
    }
    node node_modules/@tauri-apps/cli/tauri.js build --no-bundle --features $feature --config $config
    if ($LASTEXITCODE) { throw 'Isolated UI build failed' }
    Copy-Item -LiteralPath (Join-Path $target 'release/lynx-imager.exe') -Destination (Join-Path $root $binary)
    Copy-Item -LiteralPath 'src-tauri/resources/windows/libusb-1.0.dll','scripts/lynx_ui_test.py','tests/imager/ui_test_r3.py','docs/engineering/IMAGER-R3-UI-TEST.md' -Destination $root
    Copy-Item -LiteralPath 'docs/engineering/IMAGER-A1-LINUX-RO.md','tests/imager/linux_ro_test.py','scripts/a1_linux_backup.py' -Destination $root
    $client = Join-Path $root 'lynx_ui_test.py'
    $source = Get-Content -LiteralPath $client -Raw -Encoding utf8
    if (-not $source.Contains('PAIRING_SERIAL = "COM117"')) { throw 'Check A1 pairing pin before packaging' }
    if (-not $Com117) {
        $source.Replace('PAIRING_SERIAL = "COM117"', 'PAIRING_SERIAL = "COM114"') |
            Set-Content -LiteralPath $client -Encoding utf8NoBOM -NoNewline
    }
    foreach ($name in 'libusb-1.0.dll','openrockcli.exe','openrockcli-LICENSE') {
        Copy-Item -LiteralPath (Join-Path 'src-tauri/resources/binaries' $name) -Destination (Join-Path $root 'bin')
    }
    python -B (Join-Path $root 'ui_test_r3.py') (Join-Path $root $binary)
    if ($LASTEXITCODE) { throw 'R3 isolated UI tests failed' }
    python -B (Join-Path $root 'linux_ro_test.py')
    if ($LASTEXITCODE) { throw 'Linux RO pipe tests failed' }
    if ($RamMaintenance) {
        Copy-Item -LiteralPath 'scripts/a1_ram.py','tests/imager/linux_ram_test.py','docs/engineering/R4-PROTOCOL.md' -Destination $root
        python -B (Join-Path $root 'linux_ram_test.py')
        if ($LASTEXITCODE) { throw 'Linux RAM pipe tests failed' }
    }
    if ($EarlyConsent) {
        if ($Com117) {
            & "$PSScriptRoot/write-a1-com117-docs.ps1" -Directory $root
        }
        python -B (Join-Path $root 'a1_early_test.py')
        if ($LASTEXITCODE) { throw 'Early consent tests failed' }
    }
    Get-FileHash -LiteralPath (Join-Path $root $binary)
} finally {
    Pop-Location
    foreach ($key in $envKeys) { [Environment]::SetEnvironmentVariable($key, $prior[$key]) }
}
