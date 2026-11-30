[CmdletBinding()]
param(
    [switch]$DebugBuild,
    [string]$OutputPath
)

$ErrorActionPreference = 'Stop'
$root = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
Push-Location $root
$previousLocalBuild = $env:VITE_LYNX_LOCAL_BUILD
try {
    $env:VITE_LYNX_LOCAL_BUILD = '1'
    $profile = if ($DebugBuild) { 'debug' } else { 'release' }
    $arguments = @('node_modules/@tauri-apps/cli/tauri.js', 'build', '--no-bundle')
    if ($DebugBuild) { $arguments += '--debug' }
    & node @arguments
    if ($LASTEXITCODE -ne 0) { throw "Tauri build failed ($LASTEXITCODE)" }

    $metadata = & cargo metadata --manifest-path src-tauri/Cargo.toml --no-deps --format-version 1
    if ($LASTEXITCODE -ne 0) { throw 'Cannot resolve the Cargo target directory' }
    $target = ($metadata | ConvertFrom-Json).target_directory
    $exe = Join-Path $target "$profile/lynx-imager.exe"
    if (!$OutputPath) { $OutputPath = Join-Path $target "LYNX-Imager-Windows-x64-$profile.zip" }
    $archivePath = [IO.Path]::GetFullPath($OutputPath)
    $directory = [IO.Path]::GetDirectoryName($archivePath)
    [IO.Directory]::CreateDirectory($directory) | Out-Null

    Add-Type -AssemblyName System.IO.Compression.FileSystem
    $temporary = Join-Path $directory ([guid]::NewGuid().ToString() + '.zip')
    $zip = [IO.Compression.ZipFile]::Open($temporary, 'Create')
    function Add-ArchiveFile([string]$Source, [string]$Entry) {
        [IO.Compression.ZipFileExtensions]::CreateEntryFromFile(
            $zip, $Source, $Entry, [IO.Compression.CompressionLevel]::Optimal) | Out-Null
    }
    try {
        Add-ArchiveFile $exe 'lynx-imager.exe'
        Add-ArchiveFile (Join-Path $root 'README.md') 'README.md'
        Add-ArchiveFile (Join-Path $root 'LICENSE') 'LICENSE'
        $config = Get-Content -Raw src-tauri/tauri.windows.conf.json | ConvertFrom-Json
        foreach ($mapping in $config.bundle.resources.psobject.Properties) {
            $source = Get-Item -LiteralPath (Join-Path "$root/src-tauri" $mapping.Name)
            if ($source.PSIsContainer) {
                foreach ($file in Get-ChildItem -LiteralPath $source.FullName -Recurse -Force -File) {
                    $relative = $file.FullName.Substring($source.FullName.Length + 1).Replace('\','/')
                    Add-ArchiveFile $file.FullName "$($mapping.Value)/$relative"
                }
            } else {
                Add-ArchiveFile $source.FullName $mapping.Value
            }
        }
    } finally {
        $zip.Dispose()
    }
    Move-Item -LiteralPath $temporary -Destination $archivePath -Force
    Get-FileHash -LiteralPath $archivePath -Algorithm SHA256
} finally {
    $env:VITE_LYNX_LOCAL_BUILD = $previousLocalBuild
    Pop-Location
}
