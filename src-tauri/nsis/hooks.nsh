; Nova Windows NSIS installer/uninstaller hooks.
; Responsible for:
; 1. Stopping all running Nova processes (desktop shell + CLI/daemon) before overwriting or uninstalling;
;    if nothing is running, proceed directly without prompting.
; 2. Managing user PATH for $INSTDIR\bin during install/uninstall (and cleaning legacy %LOCALAPPDATA%\Nova\bin).

!macro NovaStopAllRunningProcesses
  !define UniqueID ${__LINE__}

  ; Check whether either the desktop shell or nova.exe (UDS daemon / CLI) is currently running.
  nsExec::Exec `"$SYSDIR\cmd.exe" /c "$SYSDIR\tasklist.exe" /FI "IMAGENAME eq ${MAINBINARYNAME}.exe" /NH | "$SYSDIR\findstr.exe" /I /C:"${MAINBINARYNAME}.exe" >nul || "$SYSDIR\tasklist.exe" /FI "IMAGENAME eq nova.exe" /NH | "$SYSDIR\findstr.exe" /I /C:"nova.exe" >nul`
  Pop $0

  ${If} $0 = 0
    ; At least one process is running. Ask confirmation in interactive GUI mode; auto-close in silent/passive mode.
    IfSilent kill_${UniqueID} 0
    ${If} $PassiveMode <> 1
      MessageBox MB_OKCANCEL|MB_ICONQUESTION "Nova (desktop app or background CLI/daemon) is currently running.$\n$\nClick OK to exit all running Nova processes and continue, or Cancel to abort." IDOK kill_${UniqueID} IDCANCEL cancel_${UniqueID}
    ${EndIf}

    kill_${UniqueID}:
      ; Stop the desktop shell first so its daemon watchdog loop cannot respawn nova.exe.
      nsExec::Exec `"$SYSDIR\taskkill.exe" /F /IM "${MAINBINARYNAME}.exe"`
      Pop $0
      ; Stop all running nova.exe instances (UDS daemon + CLI processes).
      nsExec::Exec `"$SYSDIR\taskkill.exe" /F /IM "nova.exe"`
      Pop $0
      ; Wait briefly so Windows releases executable file locks before copying/deleting.
      Sleep 350
      Goto done_${UniqueID}

    cancel_${UniqueID}:
      Abort "Operation cancelled: please exit all running Nova desktop and CLI processes and try again."
  ${EndIf}

  done_${UniqueID}:
  !undef UniqueID
!macroend

!macro NovaAddBinToUserPath
  System::Call 'Kernel32::SetEnvironmentVariableW(w "NOVA_BIN_DIR", w "$INSTDIR\bin") i .r0'
  System::Call 'Kernel32::SetEnvironmentVariableW(w "NOVA_LEGACY_BIN_DIR", w "$LOCALAPPDATA\Nova\bin") i .r0'
  nsExec::Exec `"$SYSDIR\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -NonInteractive -ExecutionPolicy Bypass -Command "$\"$$bin=$$env:NOVA_BIN_DIR; $$leg=$$env:NOVA_LEGACY_BIN_DIR; $$cur=[Environment]::GetEnvironmentVariable('Path','User'); $$parts=@(); if($$cur){$$parts=$$cur -split ';' | Where-Object {$$_ -and $$_.Trim() -ne '' -and $$_.TrimEnd('\') -ine $$leg.TrimEnd('\') -and $$_.TrimEnd('\') -ine $$bin.TrimEnd('\')}}; [Environment]::SetEnvironmentVariable('Path',((@(@($$parts)+$$bin)) -join ';'),'User')$\""`
  Pop $0
!macroend

!macro NovaRemoveBinFromUserPath
  System::Call 'Kernel32::SetEnvironmentVariableW(w "NOVA_BIN_DIR", w "$INSTDIR\bin") i .r0'
  System::Call 'Kernel32::SetEnvironmentVariableW(w "NOVA_LEGACY_BIN_DIR", w "$LOCALAPPDATA\Nova\bin") i .r0'
  nsExec::Exec `"$SYSDIR\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -NonInteractive -ExecutionPolicy Bypass -Command "$\"$$bin=$$env:NOVA_BIN_DIR; $$leg=$$env:NOVA_LEGACY_BIN_DIR; $$cur=[Environment]::GetEnvironmentVariable('Path','User'); if($$cur){$$parts=$$cur -split ';' | Where-Object {$$_ -and $$_.Trim() -ne '' -and $$_.TrimEnd('\') -ine $$leg.TrimEnd('\') -and $$_.TrimEnd('\') -ine $$bin.TrimEnd('\')}}; [Environment]::SetEnvironmentVariable('Path',($$parts -join ';'),'User')$\""`
  Pop $0
!macroend

!macro NSIS_HOOK_PREINSTALL
  !insertmacro NovaStopAllRunningProcesses

  ; Clean up legacy runtime-deployed CLI binary from older versions so it cannot shadow $INSTDIR\bin\nova.exe.
  Delete "$LOCALAPPDATA\Nova\bin\nova.exe"
  Delete "$LOCALAPPDATA\Nova\bin\nova.exe.old"
  RMDir "$LOCALAPPDATA\Nova\bin"
  RMDir "$LOCALAPPDATA\Nova"
!macroend

!macro NSIS_HOOK_POSTINSTALL
  !insertmacro NovaAddBinToUserPath
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  !insertmacro NovaStopAllRunningProcesses
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  ${If} $UpdateMode <> 1
    !insertmacro NovaRemoveBinFromUserPath
  ${EndIf}
!macroend
