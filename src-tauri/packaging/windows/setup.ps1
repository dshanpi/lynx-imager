# Windows PowerShell / WPF presentation for the full Windows package.
# Installation, migration, shortcuts and hardware guards all run in NSIS.
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName PresentationFramework, PresentationCore, WindowsBase
$stateFile = Join-Path $PSScriptRoot 'setup.ini'
function Read-SetupState {
    $values = @{}
    foreach ($line in [IO.File]::ReadAllLines($stateFile)) {
        $pair = $line.Split('=', 2)
        if ($pair.Length -eq 2) { $values[$pair[0]] = $pair[1] }
    }
    return $values
}
function Set-Choice([string]$name) {
    [IO.File]::WriteAllText((Join-Path $PSScriptRoot $name), '')
}
$settings = Read-SetupState
$english = $settings.language -ne '2052'
$remove = $settings.mode -eq 'uninstall'
$passive = $settings.passive -eq '1'
$owner = [Diagnostics.Process]::GetProcessById([int]$settings.parent)
function L([string]$zh, [string]$en) { if ($english) { $en } else { $zh } }

[xml]$document = [IO.File]::ReadAllText((Join-Path $PSScriptRoot 'setup.xaml'))
$window = [Windows.Markup.XamlReader]::Load([System.Xml.XmlNodeReader]::new($document))
$ui = @{}
foreach ($node in $document.SelectNodes('//*[@Name]')) {
    $ui[$node.GetAttribute('Name')] = $window.FindName($node.GetAttribute('Name'))
}
$window.Width = [Math]::Min($window.Width, [Windows.SystemParameters]::WorkArea.Width)
$window.Height = [Math]::Min($window.Height, [Windows.SystemParameters]::WorkArea.Height)
$logo = [Windows.Media.Imaging.BitmapImage]::new([Uri](Join-Path $PSScriptRoot 'logo.png'))
$ui.SmallLogo.Source = $logo
$ui.HeroLogo.Source = $logo
$window.Icon = [Windows.Media.Imaging.BitmapFrame]::Create([Uri](Join-Path $PSScriptRoot 'setup.ico'))
$ui.Tagline.Text = L '系统镜像烧录工作台' 'System image flashing workbench'
$ui.WindowLabel.Text = if ($remove) { L '卸载程序' 'Uninstaller' } else { L '安装程序' 'Installer' }
$window.Title = "LYNX Imager · $($ui.WindowLabel.Text)"
$ui.Minimize.ToolTip = L '最小化' 'Minimize'
$ui.Close.ToolTip = L '关闭' 'Close'
foreach ($control in @($ui.Minimize, $ui.Close)) {
    [Windows.Automation.AutomationProperties]::SetName($control, $control.ToolTip)
}

# Read the same catalog, geometry, palette and timing as the workbench.
$dll = Join-Path $PSScriptRoot 'chipwall.dll'
if ([IO.File]::Exists($dll)) { [void][Reflection.Assembly]::LoadFrom($dll) }
else {
    Add-Type -Path @((Join-Path $PSScriptRoot 'ChipWall.cs'), (Join-Path $PSScriptRoot 'SetupTaskbar.cs')) -ReferencedAssemblies @(
        [Windows.FrameworkElement].Assembly.Location, [Windows.Media.Drawing].Assembly.Location,
        [Windows.Point].Assembly.Location, 'System.Xaml', 'System.Runtime.Serialization', 'System.Xml')
}
if (!$remove) {
    $script:taskbarWindow = [IntPtr]::Zero
    $window.Add_SourceInitialized({
        $handle = [Windows.Interop.WindowInteropHelper]::new($window).Handle
        try {
            [Lynx.Setup.SetupTaskbar]::SetIdentity($handle, $owner.MainModule.FileName, $window.Title)
            $script:taskbarWindow = $handle
        } catch { Write-Verbose "Setup taskbar properties: $_" }
    })
}
$catalog = [IO.File]::ReadAllText((Join-Path $PSScriptRoot 'catalog.json')) | ConvertFrom-Json
$englishVendors = @{'瑞芯微'='Rockchip';'全志'='Allwinner';'嘉楠'='Canaan';'意法半导体'='ST';'恩智浦'='NXP';'瑞萨电子'='Renesas';'先楫半导体'='HPMicro';'爱芯元智'='AXERA'}
$vendors = foreach ($item in $catalog) {
    if ($english -and $englishVendors.ContainsKey($item.vendor)) { $englishVendors[$item.vendor] }
    else { $item.vendor }
}
$wall = [Lynx.Setup.ChipWall]::new((Join-Path $PSScriptRoot 'motion.json'), [string[]]$catalog.chip, [string[]]$vendors)
[void]$ui.WallScene.Children.Add($wall)

$version = 'v' + $settings.version
$previous = $settings.previous
$update = $previous -and $previous -ne $settings.version
$ui.FooterVersion.Text = "LYNX Imager  ·  $version"
$standaloneUninstall = $remove
$script:lastStage = ''
$ui.Back.Content = L '上一步' 'Back'
$ui.Secondary.Content = L '取消' 'Cancel'
if (!$standaloneUninstall) {
    $ui.SingleTitle.Text = L '单台烧录' 'Single device'
    $ui.SingleDetail.Text = L '通过 USB 烧录开发板，或用读卡器写入 TF / SD 卡。' 'Flash a board over USB or write a TF / SD card with a card reader.'
    $ui.BatchTitle.Text = L '批量烧录' 'Batch flashing'
    $ui.BatchDetail.Text = L '复用已保存的配置，为多块开发板写入同一镜像。' 'Reuse a saved configuration to flash the same image to multiple boards.'
    $ui.AgentTitle.Text = L '自动化烧录' 'Automation'
    $ui.AgentDetail.Text = L '通过 MCP，让 Agent 在已授权的端口上执行烧录。' 'Let an agent flash devices on authorized ports through MCP.'
    . (Join-Path $PSScriptRoot 'imager-install-location.ps1')
    $rootFile = Join-Path $PSScriptRoot 'install-root.txt'
    $previousDirectory = [IO.File]::ReadAllText((Join-Path $PSScriptRoot 'previous-dir.txt')).Trim('"')
    $ui.LocationLabel.Content = L '安装位置' 'Installation folder'
    $ui.Browse.Content = L '浏览…' 'Browse…'
    $pathHint = L '程序文件将存放在此目录的版本文件夹中。' 'Program files are stored in a version folder inside this location.'
    $ui.PathHint.Text = $pathHint
    $ui.InstallPath.Add_TextChanged({ $ui.PathHint.Text = $pathHint; $ui.PathHint.Foreground = '#59665D' })
    $ui.InstallPath.Text = [IO.File]::ReadAllText($rootFile)

    $ui.Browse.Add_Click({
        Add-Type -AssemblyName System.Windows.Forms
        $picker = New-Object Windows.Forms.FolderBrowserDialog
        $dialogOwner = New-Object Windows.Forms.NativeWindow
        try {
            $dialogOwner.AssignHandle(([Windows.Interop.WindowInteropHelper]::new($window)).Handle)
            $picker.Description = $ui.LocationLabel.Content
            if ([IO.Directory]::Exists($ui.InstallPath.Text)) { $picker.SelectedPath = $ui.InstallPath.Text }
            if ($picker.ShowDialog($dialogOwner) -eq 'OK') { $ui.InstallPath.Text = $picker.SelectedPath }
        } finally { $dialogOwner.ReleaseHandle(); $picker.Dispose() }
    })
    if ($previous) {
        $ui.ReplaceTitle.Text = if (!$update) { L "重新安装 $version" "Reinstall $version" }
            elseif ($settings.direction -eq '1') { L "更新至 $version" "Update to $version" }
            else { L "更换为 $version" "Switch to $version" }
        $ui.ReplaceDetail.Text = L '选择安装位置后，将移除当前版本并安装此版本。' 'Choose a folder, then setup will remove the installed version and install this one.'
        $ui.RemoveTitle.Text = L '仅卸载已安装的版本' 'Only uninstall the installed version'
        $ui.RemoveDetail.Text = L '移除程序，保留烧录记录和配置。' 'Remove the application and keep your flashing history and settings.'
    }
}
function Set-PrimaryName {
    [Windows.Automation.AutomationProperties]::SetName($ui.Primary, $ui.PrimaryText.Text)
}
function Show-SetupPage([string]$name) {
    $script:page = $name
    $ui.IntroPanel.Visibility = 'Collapsed'
    $ui.InstalledPanel.Visibility = 'Collapsed'
    $ui.LocationPanel.Visibility = 'Collapsed'
    $ui.Option.Visibility = 'Collapsed'
    $ui.Back.Visibility = if ($standaloneUninstall -or $name -eq 'intro') { 'Collapsed' } else { 'Visible' }
    switch ($name) {
        'intro' {
            $ui.Heading.Text = L '欢迎使用 LYNX Imager' 'Welcome to LYNX Imager'
            $ui.Description.Text = L '为开发板安装系统镜像，并在工作台中查看每次烧录的结果。' 'Install system images on development boards and track the result of each flash.'
            $ui.IntroPanel.Visibility = 'Visible'
            $ui.PrimaryText.Text = L '下一步' 'Next'
        }
        'maintenance' {
            $ui.Heading.Text = L '检测到已安装的版本' 'An installed version was found'
            $ui.Description.Text = L "当前版本 v$previous   ·   安装包版本 $version" "Installed: v$previous   ·   Installer: $version"
            $ui.InstalledPanel.Visibility = 'Visible'
            $ui.PrimaryText.Text = L '下一步' 'Next'
        }
        'location' {
            $ui.Heading.Text = L '选择安装位置' 'Choose an installation folder'
            $ui.Description.Text = if ($previous) { L '开始安装后将先卸载当前版本，保留烧录记录和配置。' 'Setup will remove the installed version first and keep your flashing history and settings.' }
                else { L "将为当前 Windows 用户安装 LYNX Imager $version。" "LYNX Imager $version will be installed for the current Windows user." }
            $ui.LocationPanel.Visibility = 'Visible'
            $ui.PrimaryText.Text = L '开始安装' 'Install'
        }
        'remove' {
            if ($standaloneUninstall) {
                $ui.Heading.Text = L '卸载 LYNX Imager' 'Uninstall LYNX Imager'
                $ui.Description.Text = L '从这台电脑移除应用。' 'Remove the application from this computer.'
                $ui.Option.Content = L '同时删除本机用户数据' 'Also delete local user data'
                $ui.Option.Visibility = 'Visible'
            } else {
                $ui.Heading.Text = L "卸载 v$previous？" "Uninstall v$previous?"
                $ui.Description.Text = L '将移除已安装的程序，保留烧录记录和配置。' 'This removes the installed application and keeps your flashing history and settings.'
            }
            $ui.PrimaryText.Text = L '确认卸载' 'Uninstall'
        }
    }
    Set-PrimaryName
    $ui.PageBody.ScrollToTop()
    if ($window.IsVisible) {
        if ($name -eq 'remove') { [void]$ui.Secondary.Focus() } else { [void]$ui.Primary.Focus() }
    }
}
if ($standaloneUninstall) { Show-SetupPage 'remove' }
elseif ($passive) { Show-SetupPage 'location' }
else { Show-SetupPage 'intro' }
function Start-Setup {
    if ($script:page -notin 'location','remove') { return }
    $script:remove = $script:page -eq 'remove'
    if (!$remove -and !$passive) {
        try {
            $root = Get-ImagerInstallRoot $ui.InstallPath.Text $previousDirectory
            [IO.File]::WriteAllText($rootFile, $root, [Text.Encoding]::Unicode)
        } catch {
            $ui.PathHint.Foreground = '#A13E30'
            $ui.PathHint.Text = if ($_.Exception -is [IO.PathTooLongException]) { L '路径太长，请选择更短的安装位置。' 'This path is too long. Choose a shorter installation folder.' }
                else { L '请选择可写的本地文件夹，并避开旧版程序目录。' 'Choose a writable local folder outside the old version folder.' }
            [void]$ui.InstallPath.Focus()
            return
        }
    }
    $script:page = 'working'
    if ($remove -and !$standaloneUninstall) { Set-Choice 'remove-previous' }
    $ui.LocationPanel.Visibility = 'Collapsed'; $ui.InstalledPanel.Visibility = 'Collapsed'
    if ($remove -and $ui.Option.IsChecked) { Set-Choice 'delete-data' }
    $ui.Option.Visibility = 'Collapsed'
    $ui.Primary.Visibility = 'Collapsed'; $ui.Secondary.Visibility = 'Collapsed'
    $ui.Back.Visibility = 'Collapsed'
    $ui.Close.IsEnabled = $false
    $ui.Hero.Height = 150; $ui.HeroLogo.Width = 27; $ui.HeroLogo.Height = 27; $ui.Wordmark.FontSize = 30
    $ui.Heading.Text = if ($remove) { L '正在卸载' 'Uninstalling' } elseif ($update) { L '正在更新' 'Updating' } else { L '正在安装' 'Installing' }
    $ui.Description.Text = "LYNX Imager  ·  $version"
    $ui.ProgressArea.Visibility = 'Visible'
    $ui.LogTitle.Text = if ($remove) { L '卸载日志' 'Uninstall log' } else { L '安装日志' 'Installation log' }
    $ui.LogArea.Visibility = 'Visible'
    Add-SetupLogText ($ui.Heading.Text + '  ·  LYNX Imager' + [Environment]::NewLine)
    Set-Choice 'start'
}

function Add-SetupLogText([string]$text) {
    if (!$text) { return }
    $box = $ui.ActivityLog
    $follow = !$box.SelectionLength -and ($box.ExtentHeight - $box.ViewportHeight - $box.VerticalOffset -le 1)
    $box.AppendText($text)
    if ($follow) { $box.ScrollToEnd() }
}

$logPath = Join-Path $PSScriptRoot 'activity.log'
$script:logReader = $null
function Receive-SetupLog {
    try {
        if (!$script:logReader) {
            if (![IO.File]::Exists($logPath)) { return }
            $stream = [IO.File]::Open($logPath, [IO.FileMode]::Open, [IO.FileAccess]::Read, [IO.FileShare]::ReadWrite)
            $script:logReader = [IO.StreamReader]::new($stream, [Text.Encoding]::Unicode)
        }
        # Append one batch per UI tick, even if hundreds of files were copied.
        Add-SetupLogText ($script:logReader.ReadToEnd())
    } catch [IO.IOException] {
        # The worker owns the log. A transient read failure can be retried.
    }
}
function Set-ProgressValue([int]$percent) {
    if ($percent -le $ui.ProgressBar.Value) { return }
    $ui.ProgressBar.Value = $percent
    $ui.Percent.Text = "$percent%"
}
function Finish-Setup([bool]$success, [string]$detail) {
    $script:page = if ($success) { 'done' } else { 'error' }
    if ($success) {
        Set-ProgressValue 100
    } else { $ui.ProgressArea.Visibility = 'Collapsed' }
    $ui.ActivityLog.Height = 99
    $ui.Close.IsEnabled = $true
    $ui.Primary.Visibility = 'Visible'; $ui.StateIcon.Visibility = 'Visible'
    $ui.StateGlyph.Text = if ($success) { '✓' } else { '!' }
    $ui.StateIcon.Background = if ($success) { '#E5EFDA' } else { '#F8E9CB' }
    $ui.Secondary.Visibility = 'Collapsed'; $ui.Arrow.Visibility = 'Collapsed'
    $ui.PrimaryText.Text = L '关闭' 'Close'
    if ($success -and !$remove) {
        $ui.Heading.Text = L '安装完成' 'Installation complete'
        $ui.Description.Text = L "LYNX Imager $version 已就绪。" "LYNX Imager $version is ready."
        $ui.PrimaryText.Text = L '开始使用' 'Get started'
        $ui.Secondary.Content = L '完成' 'Finish'; $ui.Secondary.Visibility = 'Visible'; $ui.Arrow.Visibility = 'Visible'
        if ($settings.shortcuts -ne '1') {
            $ui.Option.Content = L '创建桌面快捷方式' 'Create a desktop shortcut'
            $ui.Option.IsChecked = $true; $ui.Option.Visibility = 'Visible'
        }
    } elseif ($success) {
        $ui.Heading.Text = L '卸载完成' 'Uninstall complete'
        $ui.Description.Text = L 'LYNX Imager 已从这台电脑移除。' 'LYNX Imager has been removed from this computer.'
    } else {
        $ui.Heading.Text = if ($remove) { L '卸载未完成' 'Uninstall incomplete' } else { L '安装未完成' 'Installation incomplete' }
        $ui.Description.Text = switch ($detail) {
            'busy' { L '请完成当前烧录或退出工作台，然后重试。' 'Finish the running flash task or close the workbench, then try again.' }
            'inuse' { L '程序文件仍被占用。请关闭使用这些文件的程序，然后重新卸载。' 'An application file is still in use. Close the application using it and retry uninstalling.' }
            'lock' { L '另一个安装程序正在运行。请等它结束后重试。' 'Another installer is running. Wait for it to finish and try again.' }
            'runtime' { L '运行环境安装失败。请检查 WebView2 后重试。' 'Check the WebView2 runtime, then run setup again.' }
            'previous' { L '旧版本卸载未完成。请检查原安装目录后重试。' 'The previous version could not be removed. Check its installation folder and try again.' }
            'path' { L '无法使用所选安装目录。请选择可写的本地文件夹。' 'Choose a writable local installation folder and try again.' }
            default { L '请检查安装目录和磁盘空间，然后重试。' 'Check the installation folder and free disk space, then try again.' }
        }
    }
    Receive-SetupLog
    $resultLine = $ui.Heading.Text
    if (!$success) { $resultLine += '  ·  ' + $ui.Description.Text }
    Add-SetupLogText ($resultLine + [Environment]::NewLine)
    Set-PrimaryName
    if ($passive) { $window.Close() } else { [void]$ui.Primary.Focus() }
}
$ui.Primary.Add_Click({
    switch ($script:page) {
        'intro' { if ($previous) { Show-SetupPage 'maintenance' } else { Show-SetupPage 'location' } }
        'maintenance' { if ($ui.RemovePrevious.IsChecked) { Show-SetupPage 'remove' } else { Show-SetupPage 'location' } }
        'location' { Start-Setup }
        'remove' { Start-Setup }
        'done' { if (!$remove) { Set-Choice 'launch' }; $window.Close() }
        'error' { $window.Close() }
    }
})
$ui.Back.Add_Click({
    if ($script:page -eq 'maintenance' -or !$previous) { Show-SetupPage 'intro' }
    else { Show-SetupPage 'maintenance' }
})
$ui.Secondary.Add_Click({ $window.Close() })
$ui.Close.Add_Click({ $window.Close() }); $ui.Minimize.Add_Click({ $window.WindowState = 'Minimized' })
$window.Add_PreviewKeyDown({ if ($_.Key -eq 'Escape' -and $script:page -ne 'working') { $window.Close() } })
$window.Add_Closing({
    if ($script:page -eq 'working') { $_.Cancel = $true; return }
    if (!$remove -and $script:taskbarWindow -ne [IntPtr]::Zero) {
        try { [Lynx.Setup.SetupTaskbar]::ClearIdentity($script:taskbarWindow) }
        catch { Write-Verbose "Setup taskbar cleanup: $_" }
    }
    if ($script:page -eq 'done' -and !$remove -and $ui.Option.IsChecked) { Set-Choice 'shortcut' }
})
$timer = [Windows.Threading.DispatcherTimer]::new()
$timer.Interval = [TimeSpan]::FromMilliseconds(120)
$timer.Add_Tick({
    if ($owner.HasExited) {
        $timer.Stop()
        if ($script:page -eq 'working') { Finish-Setup $false '' }
        elseif ($script:page -notin 'done','error') { $window.Close() }
        return
    }
    if ($script:page -ne 'working') { return }
    Receive-SetupLog
    try { $state = Read-SetupState } catch [IO.IOException] { return }
    if ($state.percent) { Set-ProgressValue ([Math]::Min(99, [int]$state.percent)) }
    $stage = $state.stage
    if (!$stage -or $stage -eq $script:lastStage) { return }
    $script:lastStage = $stage
    if ($stage -in 'done','error') { Finish-Setup ($stage -eq 'done') $state.reason }
})
$window.Add_ContentRendered({
    Set-Choice 'ready'
    if ($passive) { Start-Setup } elseif ($standaloneUninstall) { [void]$ui.Secondary.Focus() } else { [void]$ui.Primary.Focus() }
    $timer.Start()
})
[void]$window.ShowDialog()
$timer.Stop()
if ($script:logReader) { $script:logReader.Dispose() }
