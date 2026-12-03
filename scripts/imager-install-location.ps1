# Shared by the setup window and the installer worker. Only the worker creates
# the version directory. Check the destination before touching an old install.
function Get-ImagerInstallRoot([string]$Path, [string]$PreviousDirectory) {
    $pathText = $Path.Trim().Replace('/', '\')
    if ($pathText -notmatch '^[A-Za-z]:\\' -or $pathText.Substring(2) -match '[:<>"|?*\x00-\x1f]') {
        throw 'An absolute Windows folder path is required.'
    }
    $root = [IO.Path]::GetFullPath($pathText).TrimEnd('\')
    if ($root.Length -le 2) { throw 'Choose a folder on the drive.' }
    # NSIS extracts through standard Win32 paths. Check the longest actual
    # payload name before removing a working copy from another location.
    $limit = [int][IO.File]::ReadAllText((Join-Path $PSScriptRoot 'path-limit.txt'))
    if ($root.Length -gt $limit) { throw [IO.PathTooLongException]::new() }
    foreach ($part in $pathText.Substring(3).Split('\', [StringSplitOptions]::RemoveEmptyEntries)) {
        if ($part -match '[. ]$|^(CON|PRN|AUX|NUL|COM[1-9]|LPT[1-9])(\.|$)') { throw 'Invalid folder name.' }
    }
    if ($PreviousDirectory -and ($root -eq $PreviousDirectory -or
        $root.StartsWith($PreviousDirectory.TrimEnd('\') + '\', [StringComparison]::OrdinalIgnoreCase))) {
        throw 'The new folder must be outside the old program instance.'
    }
    $entry = [IO.DirectoryInfo]::new($root)
    while ($entry) {
        if ([IO.File]::Exists($entry.FullName)) { throw 'A file occupies the installation path.' }
        if ($entry.Exists -and ($entry.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
            throw 'Choose a folder outside linked directories.'
        }
        $entry = $entry.Parent
    }
    [void][IO.Directory]::CreateDirectory($root)
    $probe = [IO.Path]::Combine($root, ('.lynx-' + [Guid]::NewGuid().ToString('N')))
    $stream = [IO.FileStream]::new($probe, [IO.FileMode]::CreateNew, [IO.FileAccess]::Write,
        [IO.FileShare]::None, 1, [IO.FileOptions]::DeleteOnClose)
    $stream.Dispose()
    return $root
}
