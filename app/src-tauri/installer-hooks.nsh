!macro NSIS_HOOK_PREINSTALL
  nsExec::Exec "taskkill /F /IM moonrise-executor.exe"
!macroend
