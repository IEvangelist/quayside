; Quayside's additions to Tauri's installer (bundle.windows.nsis.installerHooks in tauri.conf.json):
; the command line on the user's PATH. bin\quayside.cmd is installed with the app's resources
; (tauri.windows.conf.json). quayside.exe edits the PATH itself (`quayside __path`, in
; src-tauri/src/cli/onpath.rs), reading and writing it whole, so a long PATH is never cut short.

!macro NSIS_HOOK_POSTINSTALL
  ; Adds $INSTDIR\bin once, unless the user took it off in Settings > Command line.
  ExecWait '"$INSTDIR\${MAINBINARYNAME}.exe" __path add'
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  ; Takes exactly that entry out, except when an update removes the copy it's about to replace.
  ${If} $UpdateMode <> 1
    ExecWait '"$INSTDIR\${MAINBINARYNAME}.exe" __path remove'
  ${EndIf}
!macroend
