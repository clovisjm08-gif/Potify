; MoodWave — GPL-3.0-only.
; The Windows installer (MoodWave-Setup.exe), built with NSIS by the release workflow:
;   makensis /DVERSION=0.4.3 /DDIST=..\dist /DICON=path\to\potify.ico /DOUT=..\MoodWave-Setup.exe moodwave.nsi
; (on Linux the options start with - instead of /)
; DIST holds MoodWave.exe and LICENSE. Installed for the current user only (no administrator
; rights asked), in %LOCALAPPDATA%\Programs\MoodWave: the automatic updates (update.rs) can then
; replace MoodWave.exe in place, as they do for the zip.

Unicode true
SetCompressor /SOLID lzma
RequestExecutionLevel user
ManifestDPIAware true

!ifndef VERSION
  !error "VERSION manquant (/DVERSION=x.y.z)"
!endif
!ifndef DIST
  !define DIST "..\dist"
!endif
!ifndef OUT
  !define OUT "..\MoodWave-Setup.exe"
!endif

!define APP "MoodWave"
!define EXE "MoodWave.exe"
!define UNINST_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\MoodWave"
!define RUN_KEY "Software\Microsoft\Windows\CurrentVersion\Run"
!define URL "https://github.com/clovisjm08-gif/Potify"

Name "${APP}"
OutFile "${OUT}"
InstallDir "$LOCALAPPDATA\Programs\${APP}"
InstallDirRegKey HKCU "${UNINST_KEY}" "InstallLocation"
BrandingText "${APP} ${VERSION}"

VIProductVersion "${VERSION}.0"
VIAddVersionKey /LANG=1036 "ProductName" "${APP}"
VIAddVersionKey /LANG=1036 "ProductVersion" "${VERSION}"
VIAddVersionKey /LANG=1036 "FileVersion" "${VERSION}"
VIAddVersionKey /LANG=1036 "FileDescription" "Installation de ${APP}"
VIAddVersionKey /LANG=1036 "LegalCopyright" "GPL-3.0"

!include "MUI2.nsh"
!include "FileFunc.nsh"
!include "LogicLib.nsh"

!ifdef ICON
  !define MUI_ICON "${ICON}"
  !define MUI_UNICON "${ICON}"
!endif
!define MUI_ABORTWARNING

!define MUI_WELCOMEPAGE_TEXT "Cet assistant installe ${APP} ${VERSION} sur ton ordinateur.$\r$\n$\r$\nAucun droit d'administrateur n'est demandé : ${APP} s'installe pour ton compte Windows seulement. Si ${APP} est ouvert, il sera fermé pendant l'installation.$\r$\n$\r$\nClique sur Suivant pour continuer."
!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_LICENSE "${DIST}\LICENSE"
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!define MUI_FINISHPAGE_RUN "$INSTDIR\${EXE}"
!define MUI_FINISHPAGE_RUN_TEXT "Lancer ${APP}"
; The second box of the last page: a shortcut on the desktop.
!define MUI_FINISHPAGE_SHOWREADME ""
!define MUI_FINISHPAGE_SHOWREADME_TEXT "Créer un raccourci sur le Bureau"
!define MUI_FINISHPAGE_SHOWREADME_FUNCTION DesktopShortcut
!insertmacro MUI_PAGE_FINISH

!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES

!insertmacro MUI_LANGUAGE "French"

; A running MoodWave keeps its program locked: it is closed first (with its player).
!macro CloseMoodWave
  nsExec::Exec '"$SYSDIR\taskkill.exe" /F /T /IM ${EXE}'
  Pop $0
  ${If} $0 == 0
    Sleep 1500
  ${EndIf}
!macroend
Function DesktopShortcut
  CreateShortCut "$DESKTOP\${APP}.lnk" "$INSTDIR\${EXE}"
FunctionEnd

Section "MoodWave" SecMain
  SectionIn RO
  !insertmacro CloseMoodWave
  SetOutPath "$INSTDIR"
  File "${DIST}\${EXE}"
  File "${DIST}\LICENSE"
  File "${DIST}\THIRD-PARTY.md"
  ; What an automatic update left behind.
  Delete "$INSTDIR\MoodWave.old"
  WriteUninstaller "$INSTDIR\Desinstaller.exe"

  CreateShortCut "$SMPROGRAMS\${APP}.lnk" "$INSTDIR\${EXE}"

  ; "Démarrer avec Windows" (Réglages) points at the program: it now follows the installed one.
  ReadRegStr $0 HKCU "${RUN_KEY}" "${APP}"
  ${If} $0 != ""
    WriteRegStr HKCU "${RUN_KEY}" "${APP}" '"$INSTDIR\${EXE}" --minimized'
  ${EndIf}

  ; Paramètres → Applications.
  WriteRegStr HKCU "${UNINST_KEY}" "DisplayName" "${APP}"
  WriteRegStr HKCU "${UNINST_KEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINST_KEY}" "DisplayIcon" '"$INSTDIR\${EXE}",0'
  WriteRegStr HKCU "${UNINST_KEY}" "Publisher" "MoodWave"
  WriteRegStr HKCU "${UNINST_KEY}" "URLInfoAbout" "${URL}"
  WriteRegStr HKCU "${UNINST_KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINST_KEY}" "UninstallString" '"$INSTDIR\Desinstaller.exe"'
  WriteRegStr HKCU "${UNINST_KEY}" "QuietUninstallString" '"$INSTDIR\Desinstaller.exe" /S'
  WriteRegDWORD HKCU "${UNINST_KEY}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINST_KEY}" "NoRepair" 1
  ${GetSize} "$INSTDIR" "/S=0K" $0 $1 $2
  IntFmt $0 "0x%08X" $0
  WriteRegDWORD HKCU "${UNINST_KEY}" "EstimatedSize" "$0"
SectionEnd

Section "Uninstall"
  !insertmacro CloseMoodWave
  Delete "$INSTDIR\${EXE}"
  Delete "$INSTDIR\MoodWave.old"
  Delete "$INSTDIR\LICENSE"
  Delete "$INSTDIR\THIRD-PARTY.md"
  Delete "$INSTDIR\Desinstaller.exe"
  RMDir "$INSTDIR"
  Delete "$SMPROGRAMS\${APP}.lnk"
  Delete "$DESKTOP\${APP}.lnk"
  DeleteRegValue HKCU "${RUN_KEY}" "${APP}"
  DeleteRegKey HKCU "${UNINST_KEY}"
  ; The Spotify sign-in, settings and caches: kept unless asked (silent uninstall keeps them).
  MessageBox MB_YESNO|MB_ICONQUESTION "Supprimer aussi tes données MoodWave (connexion Spotify, réglages, cache) ?" /SD IDNO IDNO keep
    RMDir /r "$APPDATA\PotifyDesktop"
  keep:
SectionEnd
