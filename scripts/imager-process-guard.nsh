!ifndef LYNX_IMAGER_PROCESS_GUARD
!define LYNX_IMAGER_PROCESS_GUARD
!define ImagerGuardScript "${__FILEDIR__}\imager-process-guard.ps1"
!macro ImagerRequireIdle
  InitPluginsDir
  File /oname=$PLUGINSDIR\imager-process-guard.ps1 "${ImagerGuardScript}"
  StrCpy $R0 "$SYSDIR\WindowsPowerShell\v1.0\powershell.exe"
  IfFileExists "$WINDIR\Sysnative\WindowsPowerShell\v1.0\powershell.exe" 0 +2
    StrCpy $R0 "$WINDIR\Sysnative\WindowsPowerShell\v1.0\powershell.exe"
  !ifdef ImagerSkinInclude
    nsExec::ExecToStack '"$R0" -NoProfile -NonInteractive -ExecutionPolicy Bypass -File "$PLUGINSDIR\imager-process-guard.ps1" -ProductName "${PRODUCTNAME}" -ProgramDirectory "$INSTDIR"'
  !else
    nsExec::ExecToStack '"$R0" -NoProfile -NonInteractive -ExecutionPolicy Bypass -File "$PLUGINSDIR\imager-process-guard.ps1"'
  !endif
  Pop $R0
  Pop $R1
  ${If} $R0 != 0
    !ifmacrodef ImagerReason
      !insertmacro ImagerReason "busy"
    !endif
    SetErrorLevel 2
    IfSilent +2
      MessageBox MB_OK|MB_ICONEXCLAMATION "Wait for LYNX Imager hardware tasks to finish, then close LYNX Imager and retry. Process state must be available to continue."
    Abort
  ${EndIf}
!macroend
!endif
