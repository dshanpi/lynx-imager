; The NSIS process owns every install/uninstall operation. Its WPF window only
; reports progress and records explicit choices in this process's private temp dir.
!define ImagerArtwork "${__FILEDIR__}\..\src-tauri\packaging\windows"
Var ImagerUiProcess
Var ImagerLogHandle
Var ImagerFilesDone
Var ImagerPublishedPercent
; The Windows build packages the renderer as IL. Cross-built Windows packages
; can load the same Framework source with the system PowerShell compiler.
!ifdef NSIS_WIN32_MAKENSIS
  !tempfile ImagerWallDll
  !define ImagerFx "$%WINDIR%\Microsoft.NET\Framework\v4.0.30319"
  !system '"${ImagerFx}\csc.exe" /nologo /optimize+ /target:library /out:"${ImagerWallDll}" /r:"${ImagerFx}\WPF\WindowsBase.dll" /r:"${ImagerFx}\WPF\PresentationCore.dll" /r:"${ImagerFx}\WPF\PresentationFramework.dll" /r:System.Xaml.dll /r:System.Runtime.Serialization.dll "${ImagerArtwork}\ChipWall.cs" "${ImagerArtwork}\SetupTaskbar.cs"' = 0
!endif

!macro ImagerLogText key zh en
  LangString ImagerLog_${key} ${LANG_SIMPCHINESE} "${zh}"
  LangString ImagerLog_${key} ${LANG_ENGLISH} "${en}"
!macroend
!insertmacro ImagerLogText runtime "检查 WebView2 运行环境" "Checking the WebView2 runtime"
!insertmacro ImagerLogText prepare "检查正在运行的任务" "Checking for running tasks"
!insertmacro ImagerLogText previous "检查并处理已安装的版本" "Checking the previous installation"
!insertmacro ImagerLogText copy "开始写入程序文件" "Copying application files"
!insertmacro ImagerLogText register "注册应用和快捷方式" "Registering the application and shortcuts"
!insertmacro ImagerLogText remove "开始移除程序文件" "Removing application files"
!insertmacro ImagerLogText writeFile "写入" "Copy"
!insertmacro ImagerLogText removeFile "移除" "Remove"
!insertmacro ImagerLogText folder "安装位置" "Installation folder"

!macro ImagerLog message
  ${If} $ImagerLogHandle P<> 0
    FileWriteUTF16LE $ImagerLogHandle "${message}$\r$\n"
  ${EndIf}
!macroend

!macro ImagerDetail message
  DetailPrint "${message}"
  !insertmacro ImagerLog "${message}"
!macroend

!macro ImagerStage stage
  ${If} $ImagerUiProcess P<> 0
    !if "${stage}" != "done"
      !if "${stage}" != "error"
        !insertmacro ImagerLog "$(ImagerLog_${stage})"
      !endif
    !endif
    WriteINIStr "$PLUGINSDIR\setup.ini" "setup" "stage" "${stage}"
  ${EndIf}
!macroend

!macro ImagerReason reason
  ${If} $ImagerUiProcess P<> 0
    WriteINIStr "$PLUGINSDIR\setup.ini" "setup" "reason" "${reason}"
  ${EndIf}
!macroend

!macro ImagerBeginFiles
  ${If} $ImagerUiProcess P<> 0
    StrCpy $ImagerFilesDone 0
    StrCpy $ImagerPublishedPercent 1
    WriteINIStr "$PLUGINSDIR\setup.ini" "setup" "percent" 1
  ${EndIf}
!macroend

!macro ImagerUiFunctions prefix mode
Function ${prefix}ImagerFileDone
  ${If} $ImagerUiProcess P<> 0
    IntOp $ImagerFilesDone $ImagerFilesDone + 1
    Push $0
    ; Preparation is complete. Use the number of processed payload files for
    ; the middle 98%, then wait for registration and the success callback.
    IntOp $0 $ImagerFilesDone * 98
    IntOp $0 $0 / ${ImagerPayloadFiles}
    IntOp $0 $0 + 1
    ${If} $0 != $ImagerPublishedPercent
      StrCpy $ImagerPublishedPercent $0
      WriteINIStr "$PLUGINSDIR\setup.ini" "setup" "percent" $0
    ${EndIf}
    Pop $0
  ${EndIf}
FunctionEnd

Function ${prefix}ImagerOpenSetup
  InitPluginsDir
  File /oname=$PLUGINSDIR\setup.ps1 "${ImagerArtwork}\setup.ps1"
  File /oname=$PLUGINSDIR\setup.xaml "${ImagerArtwork}\setup.xaml"
  File /oname=$PLUGINSDIR\logo.png "${ImagerArtwork}\..\..\icons\128x128@2x.png"
  File /oname=$PLUGINSDIR\setup.ico "${ImagerArtwork}\installer.ico"
  File /oname=$PLUGINSDIR\motion.json "${ImagerArtwork}\..\..\..\src\Components\Imager\tileWallMotion.json"
  File /oname=$PLUGINSDIR\catalog.json "${ImagerArtwork}\..\..\..\src\Components\Imager\productWallCatalog.json"
  !ifdef ImagerWallDll
    File /oname=$PLUGINSDIR\chipwall.dll "${ImagerWallDll}"
  !else
    File /oname=$PLUGINSDIR\ChipWall.cs "${ImagerArtwork}\ChipWall.cs"
    File /oname=$PLUGINSDIR\SetupTaskbar.cs "${ImagerArtwork}\SetupTaskbar.cs"
  !endif
  WriteINIStr "$PLUGINSDIR\setup.ini" "setup" "mode" "${mode}"
  WriteINIStr "$PLUGINSDIR\setup.ini" "setup" "version" "${VERSION}"
  WriteINIStr "$PLUGINSDIR\setup.ini" "setup" "passive" "$PassiveMode"
  WriteINIStr "$PLUGINSDIR\setup.ini" "setup" "shortcuts" "$NoShortcutMode"
  WriteINIStr "$PLUGINSDIR\setup.ini" "setup" "language" "$LANGUAGE"
  System::Call 'kernel32::GetCurrentProcessId() i.r0'
  WriteINIStr "$PLUGINSDIR\setup.ini" "setup" "parent" "$0"
  !if "${mode}" == "install"
    File /oname=$PLUGINSDIR\imager-install-location.ps1 "${ImagerLocationScript}"
    ReadRegStr $2 SHCTX "${UNINSTKEY}" "InstallLocation"
    ReadRegStr $1 SHCTX "${UNINSTKEY}" "DisplayVersion"
    !if "${PRODUCTNAME}" == "LYNX Imager"
      ${If} $1 == ""
        ReadRegStr $1 HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\DshanPI.LYNXImager" "DisplayVersion"
        ReadRegStr $2 HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\DshanPI.LYNXImager" "InstallLocation"
      ${EndIf}
    !endif
    FileOpen $0 "$PLUGINSDIR\previous-dir.txt" w
    FileWriteUTF16LE /BOM $0 "$2"
    FileClose $0
    ${If} $ImagerMsiKey != ""
      ReadRegStr $1 HKLM "$ImagerMsiKey" "DisplayVersion"
      WriteINIStr "$PLUGINSDIR\setup.ini" "setup" "msi" "1"
    ${EndIf}
    WriteINIStr "$PLUGINSDIR\setup.ini" "setup" "previous" "$1"
    ${If} $1 != ""
      nsis_tauri_utils::SemverCompare "${VERSION}" $1
      Pop $0
      WriteINIStr "$PLUGINSDIR\setup.ini" "setup" "direction" "$0"
    ${EndIf}
  !endif
  ; STARTUPINFOW and PROCESS_INFORMATION for the 32-bit NSIS process.
  System::Alloc 68
  Pop $0
  System::Call '*$0(i 68)'
  System::Alloc 16
  Pop $1
  StrCpy $2 "$SYSDIR\WindowsPowerShell\v1.0\powershell.exe"
  StrCpy $3 '"$2" -NoLogo -NoProfile -NonInteractive -STA -ExecutionPolicy Bypass -File "$PLUGINSDIR\setup.ps1"'
  System::Call 'kernel32::CreateProcessW(w r2, w r3, p 0, p 0, i 0, i 0x08000000, p 0, w "$PLUGINSDIR", p r0, p r1) i.r4'
  System::Call '*$1(p.r5, p.r6)'
  System::Free $0
  System::Free $1
  StrCmp $4 0 ui_failed
  StrCpy $ImagerUiProcess $5
  System::Call 'kernel32::CloseHandle(p r6)'
  wait_for_choice:
    IfFileExists "$PLUGINSDIR\start" proceed
    System::Call 'kernel32::WaitForSingleObject(p $ImagerUiProcess, i 100) i.r0'
    StrCmp $0 258 wait_for_choice
    System::Call 'kernel32::CloseHandle(p $ImagerUiProcess)'
    IfFileExists "$PLUGINSDIR\ready" cancelled ui_failed
  ui_failed:
    MessageBox MB_OK|MB_ICONSTOP|MB_SETFOREGROUND "$(ImagerUiUnavailable)" /SD IDOK
    SetErrorLevel 2
    Quit
  cancelled:
    SetErrorLevel 1
    Quit
  proceed:
    ; WPF tails this private file while the installer owns the write handle.
    System::Call 'kernel32::CreateFileW(w "$PLUGINSDIR\activity.log", i 0x40000000, i 1, p 0, i 2, i 0x80, p 0) p.s'
    Pop $ImagerLogHandle
    ${If} $ImagerLogHandle P= -1
      StrCpy $ImagerLogHandle 0
    ${EndIf}
    !if "${mode}" == "install"
      IfFileExists "$PLUGINSDIR\remove-previous" 0 +2
      StrCpy $LynxRemovePrevious 1
    !endif
    !if "${mode}" == "uninstall"
      IfFileExists "$PLUGINSDIR\delete-data" 0 +2
      StrCpy $DeleteAppDataCheckboxState 1
    !endif
    SetSilent silent
FunctionEnd

Function ${prefix}ImagerWaitForUi
  ${If} $ImagerLogHandle P<> 0
    FileClose $ImagerLogHandle
    StrCpy $ImagerLogHandle 0
  ${EndIf}
  System::Call 'kernel32::WaitForSingleObject(p $ImagerUiProcess, i -1)'
  System::Call 'kernel32::CloseHandle(p $ImagerUiProcess)'
  StrCpy $ImagerUiProcess 0
FunctionEnd

!if "${mode}" == "install"
Function .onInstFailed
!else
Function un.onUninstFailed
!endif
  ${If} $ImagerUiProcess P<> 0
    !insertmacro ImagerStage "error"
    Call ${prefix}ImagerWaitForUi
  ${EndIf}
FunctionEnd
!macroend

LangString ImagerUiUnavailable ${LANG_SIMPCHINESE} "无法打开安装界面。请检查 Windows PowerShell 和 .NET Framework 是否可用。"
LangString ImagerUiUnavailable ${LANG_ENGLISH} "Setup could not open. Check that Windows PowerShell and .NET Framework are available."
!insertmacro ImagerUiFunctions "" "install"
!insertmacro ImagerUiFunctions "un." "uninstall"
!ifdef ImagerWallDll
  !delfile "${ImagerWallDll}"
!endif

Function ImagerUiSuccess
  !insertmacro ImagerStage "done"
  Call ImagerWaitForUi
  ${If} $LynxRemovePrevious == 1
    Return
  ${EndIf}
  ${If} $PassiveMode = 1
  ${OrIf} ${FileExists} "$PLUGINSDIR\shortcut"
    Call CreateOrUpdateDesktopShortcut
  ${EndIf}
  ${If} ${FileExists} "$PLUGINSDIR\launch"
    Call RunMainBinary
  ${EndIf}
FunctionEnd

Function un.onUninstSuccess
  ${If} $ImagerUiProcess P<> 0
    !insertmacro ImagerStage "done"
    Call un.ImagerWaitForUi
  ${EndIf}
FunctionEnd
