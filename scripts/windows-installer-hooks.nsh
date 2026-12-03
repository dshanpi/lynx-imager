; Full current-user Tauri NSIS bundle. Upgrade preparation is delayed until
; the Install section, including for silent installs and same-version repairs.
!include "${__FILEDIR__}\imager-process-guard.nsh"
!define ImagerUpgradeScript "${__FILEDIR__}\imager-upgrade.ps1"
!define ImagerLocationScript "${__FILEDIR__}\imager-install-location.ps1"
!define ImagerSkinInclude "${__FILEDIR__}\imager-installer-ui.nsh"

!ifmacrodef CheckIfAppIsRunning
  !macroundef CheckIfAppIsRunning
!endif
!macro CheckIfAppIsRunning executableName productName
  !insertmacro ImagerRequireIdle
!macroend

Var LynxPreviousInstallDir
Var LynxInstallRoot
Var LynxRemovePrevious

!macro NSIS_HOOK_PREINSTALL
  !ifndef LYNX_IMAGER_LOCAL_TEST
    SetShellVarContext current
    SetOutPath "$TEMP"
    CreateDirectory "$LOCALAPPDATA\DshanPI\${PRODUCTNAME}"
    ; Hold an exclusive per-user file handle through the end of installation.
    System::Call 'kernel32::CreateFileW(w "$LOCALAPPDATA\DshanPI\${PRODUCTNAME}\install.lock", i 0x40000000, i 0, p 0, i 4, i 0x80, p 0) p.r0'
    ${If} $0 == -1
      !ifmacrodef ImagerReason
        !insertmacro ImagerReason "lock"
      !endif
      SetErrorLevel 2
      MessageBox MB_OK|MB_ICONEXCLAMATION "无法开始安装。请确认其他安装程序已退出，然后重试。" /SD IDOK
      Abort
    ${EndIf}
    ReadRegStr $LynxPreviousInstallDir SHCTX "${MANUPRODUCTKEY}" ""
    InitPluginsDir
    File /oname=$PLUGINSDIR\imager-process-guard.ps1 "${ImagerGuardScript}"
    File /oname=$PLUGINSDIR\imager-upgrade.ps1 "${ImagerUpgradeScript}"
    File /oname=$PLUGINSDIR\imager-install-location.ps1 "${ImagerLocationScript}"
    ${If} $LynxPreviousInstallDir != ""
      !insertmacro ImagerStage "previous"
    ${EndIf}
    ; A 32-bit PowerShell cannot read the executable path of the x64 GUI.
    StrCpy $0 "$SYSDIR\WindowsPowerShell\v1.0\powershell.exe"
    IfFileExists "$WINDIR\Sysnative\WindowsPowerShell\v1.0\powershell.exe" 0 +2
      StrCpy $0 "$WINDIR\Sysnative\WindowsPowerShell\v1.0\powershell.exe"
    nsExec::ExecToStack '"$0" -NoProfile -NonInteractive -ExecutionPolicy Bypass -File "$PLUGINSDIR\imager-upgrade.ps1" -ProductName "${PRODUCTNAME}" -Manufacturer "${MANUFACTURER}" -Version "${VERSION}"'
    Pop $R0
    Pop $R1
    ${If} $R0 != 0
      !insertmacro ImagerDetail "$R1"
      SetErrorLevel 2
      ${If} $R0 == 2
        !ifmacrodef ImagerReason
          !insertmacro ImagerReason "busy"
        !endif
        MessageBox MB_OK|MB_ICONEXCLAMATION "LYNX Imager 仍在运行。请等烧录任务完成，或正常退出软件后重试。" /SD IDOK
      ${ElseIf} $R0 == 5
        !insertmacro ImagerReason "path"
        MessageBox MB_OK|MB_ICONSTOP "无法使用所选安装目录。" /SD IDOK
      ${Else}
        !insertmacro ImagerReason "previous"
        MessageBox MB_OK|MB_ICONSTOP "无法安全卸载旧版本。请检查原安装目录，或从 Windows 设置中卸载后重试。" /SD IDOK
      ${EndIf}
      Abort
    ${EndIf}

    ${If} $LynxRemovePrevious != 1
      ClearErrors
      FileOpen $0 "$PLUGINSDIR\prepared-dir.txt" r
      FileReadUTF16LE $0 $INSTDIR
      FileClose $0
      ${If} ${Errors}
        !insertmacro ImagerReason "path"
        SetErrorLevel 2
        Abort
      ${EndIf}
      ${GetParent} "$INSTDIR" $LynxInstallRoot
      SetOutPath "$INSTDIR"
    ${EndIf}
  !endif
!macroend

!macro NSIS_HOOK_POSTINSTALL
  !ifndef LYNX_IMAGER_LOCAL_TEST
    WriteRegStr SHCTX "${MANUPRODUCTKEY}" "InstallRoot" "$LynxInstallRoot"
    ; /UPDATE preserves existing shortcuts. Retarget those that still refer
    ; to the old versioned directory, including optional desktop shortcuts.
    ${If} $LynxPreviousInstallDir != ""
      !insertmacro IsShortcutTarget "$DESKTOP\${PRODUCTNAME}.lnk" "$LynxPreviousInstallDir\${MAINBINARYNAME}.exe"
      Pop $0
      ${If} $0 == 1
        !insertmacro SetShortcutTarget "$DESKTOP\${PRODUCTNAME}.lnk" "$INSTDIR\${MAINBINARYNAME}.exe"
      ${EndIf}
      !insertmacro IsShortcutTarget "$SMPROGRAMS\${PRODUCTNAME}.lnk" "$LynxPreviousInstallDir\${MAINBINARYNAME}.exe"
      Pop $0
      ${If} $0 == 1
        !insertmacro SetShortcutTarget "$SMPROGRAMS\${PRODUCTNAME}.lnk" "$INSTDIR\${MAINBINARYNAME}.exe"
      ${EndIf}
    ${EndIf}
    ; Each completed install gets its own introduction, even when the user
    ; keeps the settings from their previous installation.
    ClearErrors
    CreateDirectory "$APPDATA\${BUNDLEID}"
    FileOpen $0 "$APPDATA\${BUNDLEID}\first-use.pending" a
    ${If} ${Errors}
      SetErrorLevel 2
      Abort
    ${EndIf}
    FileClose $0
  !endif
!macroend
