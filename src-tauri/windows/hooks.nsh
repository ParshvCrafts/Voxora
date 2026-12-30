; "winget uninstall --silent" and other tools ask Windows for this command. Without it the uninstaller opens its window.
!macro NSIS_HOOK_POSTINSTALL
  WriteRegStr SHCTX "${UNINSTKEY}" "QuietUninstallString" '"$INSTDIR\uninstall.exe" /S'
!macroend
