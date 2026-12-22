; Replace a copy installed as "Flag Studio", so an update doesn't leave two apps.
!macro NSIS_HOOK_POSTINSTALL
  ReadRegStr $R0 HKCU "${WINDOWSUNINSTKEY}\Flag Studio" "InstallLocation"
  StrCpy $R0 $R0 -1 1 ; the value is quoted
  ${If} $R0 != ""
  ${AndIf} ${FileExists} "$R0\FlagStudio.exe"
  ${AndIf} ${FileExists} "$R0\uninstall.exe"
    ; Setup makes no shortcuts with /UPDATE: carry over the ones it had.
    ${If} $UpdateMode = 1
      ${If} ${FileExists} "$SMPROGRAMS\Flag Studio.lnk"
        CreateShortcut "$SMPROGRAMS\${PRODUCTNAME}.lnk" "$INSTDIR\${MAINBINARYNAME}.exe"
        !insertmacro SetLnkAppUserModelId "$SMPROGRAMS\${PRODUCTNAME}.lnk"
      ${EndIf}
      ${If} ${FileExists} "$DESKTOP\Flag Studio.lnk"
        CreateShortcut "$DESKTOP\${PRODUCTNAME}.lnk" "$INSTDIR\${MAINBINARYNAME}.exe"
        !insertmacro SetLnkAppUserModelId "$DESKTOP\${PRODUCTNAME}.lnk"
      ${EndIf}
    ${EndIf}
    ; `_?=` makes ExecWait wait, but leaves the uninstaller itself behind.
    ExecWait '"$R0\uninstall.exe" /S _?=$R0' $R1
    ${If} $R1 = 0
      Delete "$R0\uninstall.exe"
      RMDir "$R0"
    ${EndIf}
  ${EndIf}
!macroend
