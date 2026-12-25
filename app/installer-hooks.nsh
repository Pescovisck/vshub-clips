; VSHUB Clips installer hooks (Tauri NSIS).

; Tauri's own installer asks, when it finds an older version, whether to
; uninstall it first, and that uninstaller offers to delete the app's data.
; An update must never do either. So when the app is already installed, this
; asks for a plain OK and starts over the way the app's own updater does:
; /UPDATE and /P replace the files in place without any of those pages, and /R
; opens the app when it's done. The old version's uninstaller never runs.
!define MUI_CUSTOMFUNCTION_GUIINIT UpdateInPlace

; Tauri has no hook for functions. This one is placed outside any function and
; after the installer's variables, so it can hold one.
!macro NSIS_HOOK_PREFINISHPAGE
  Function UpdateInPlace
    ${If} $PassiveMode = 1
    ${OrIf} $UpdateMode = 1
      Return
    ${EndIf}
    ReadRegStr $0 SHCTX "${UNINSTKEY}" "UninstallString"
    ${If} $0 == ""
      Return
    ${EndIf}
    Call GetPreviousInstallLocation
    ${IfNot} ${FileExists} "$PreviousInstallDir\${MAINBINARYNAME}.exe"
      ; Only a leftover entry: nothing to update, so a normal installation.
      DeleteRegKey SHCTX "${UNINSTKEY}"
      Return
    ${EndIf}

    ReadRegStr $1 SHCTX "${UNINSTKEY}" "DisplayVersion"
    nsis_tauri_utils::SemverCompare "${VERSION}" "$1"
    Pop $2
    ${If} $2 = -1
      MessageBox MB_OK|MB_ICONINFORMATION "You already have a newer ${PRODUCTNAME}: version $1. This installer has ${VERSION}, so nothing was changed."
      Quit
    ${EndIf}
    ${If} $2 = 0
      StrCpy $3 "${PRODUCTNAME} ${VERSION} is already installed. Install it again?"
    ${Else}
      StrCpy $3 "Update ${PRODUCTNAME} from $1 to ${VERSION}?"
    ${EndIf}
    MessageBox MB_OKCANCEL|MB_ICONQUESTION "$3$\n$\nYour recordings, clips, layouts and settings stay as they are.$\n$\nIf the app is open, it closes and opens again. Finish your match first, so its recording isn't cut." IDOK go
    Quit
    go:
    Exec '"$EXEPATH" /UPDATE /P /R'
    Quit
  FunctionEnd
!macroend

; Deleting the app's data takes a tick and a yes, only when uninstalling.
!macro NSIS_HOOK_PREUNINSTALL
  ${If} $DeleteAppDataCheckboxState = 1
  ${AndIf} $UpdateMode <> 1
  ${AndIf} $PassiveMode <> 1
  ${AndIfNot} ${Silent}
    MessageBox MB_YESNO|MB_ICONEXCLAMATION|MB_DEFBUTTON2 "Delete your saved layouts, your reel and your highlight color for good?$\n$\nYour recordings, clips and settings are kept either way." IDYES delete_data
    StrCpy $DeleteAppDataCheckboxState 0
    delete_data:
  ${EndIf}
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  ; The app's "Start with Windows" entry (see src/autostart.rs). Left in place
  ; during an update, which reinstalls over the top.
  ${If} $UpdateMode <> 1
    DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "VSHUB Clips"
  ${EndIf}
!macroend
