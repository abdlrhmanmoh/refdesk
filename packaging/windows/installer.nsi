; The Windows installer, made by build.py. For the current user only, so that it
; asks for no administrator password. /S installs without a window.
; Boards and settings are in %LOCALAPPDATA%\refdesk and are never touched.

Unicode true
!include MUI2.nsh
!include FileFunc.nsh

Name "Refdesk"
OutFile "${OUTFILE}"
RequestExecutionLevel user
ManifestDPIAware true
SetCompressor /SOLID lzma
InstallDir "$LOCALAPPDATA\Programs\Refdesk"

!define PROGRAM "$INSTDIR\bin\refdesk.exe"
!define UNINSTALL "Software\Microsoft\Windows\CurrentVersion\Uninstall\Refdesk"
!define APP_PATH "Software\Microsoft\Windows\CurrentVersion\App Paths\refdesk.exe"
!define CLASSES "Software\Classes"

VIProductVersion "${VERSION}.0"
VIAddVersionKey ProductName "Refdesk"
VIAddVersionKey FileDescription "Refdesk Setup"
VIAddVersionKey FileVersion "${VERSION}"
VIAddVersionKey ProductVersion "${VERSION}"
VIAddVersionKey LegalCopyright "MIT license"

!define MUI_ICON "${ICON}"
!define MUI_UNICON "${ICON}"
; Twice the usual size, for sharp screens.
!define MUI_WELCOMEFINISHPAGE_BITMAP "${__FILEDIR__}/side.bmp"
!define MUI_WELCOMEPAGE_TEXT "This puts Refdesk ${VERSION}, a reference board for artists, on this computer for you alone.$\r$\n$\r$\nYour boards stay where they are.$\r$\n$\r$\nClick Install to go on."
!define MUI_FINISHPAGE_RUN "${PROGRAM}"
!define MUI_FINISHPAGE_RUN_TEXT "Open Refdesk"
; The second tick box of this page, used for the desktop.
!define MUI_FINISHPAGE_SHOWREADME
!define MUI_FINISHPAGE_SHOWREADME_TEXT "Put Refdesk on the desktop"
!define MUI_FINISHPAGE_SHOWREADME_NOTCHECKED
!define MUI_FINISHPAGE_SHOWREADME_FUNCTION OnDesktop
!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE English

Function OnDesktop
  CreateShortcut "$DESKTOP\Refdesk.lnk" "${PROGRAM}"
FunctionEnd

; Windows does not let go of a program that runs. An AI app that is connected
; to Refdesk runs it too.
!macro WaitUntilClosed
  ${Do}
    ${IfNot} ${FileExists} "${PROGRAM}"
      ${ExitDo}
    ${EndIf}
    ClearErrors
    FileOpen $0 "${PROGRAM}" a
    ${IfNot} ${Errors}
      FileClose $0
      ${ExitDo}
    ${EndIf}
    ${If} ${Cmd} `MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "Refdesk is still open. Close it, and also any AI app that is connected to it. Then try again." /SD IDCANCEL IDCANCEL`
      SetErrorLevel 2
      Quit
    ${EndIf}
  ${Loop}
!macroend

; Only what an installation put there, whatever else is in the folder.
!macro RemoveProgram
  RMDir /r "$INSTDIR\bin"
  RMDir /r "$INSTDIR\share"
  Delete "$INSTDIR\LICENSE.txt"
  Delete "$INSTDIR\README.txt"
!macroend

!macro FileTypesChanged
  System::Call 'shell32::SHChangeNotify(i 0x08000000, i 0, p 0, p 0)'
!macroend

Section
  !insertmacro WaitUntilClosed
  !insertmacro RemoveProgram
  SetOutPath $INSTDIR
  File /r "${APP}/*"
  WriteUninstaller "$INSTDIR\Uninstall.exe"
  ; What a shortcut names as its folder becomes the working directory.
  SetOutPath $PROFILE
  CreateShortcut "$SMPROGRAMS\Refdesk.lnk" "${PROGRAM}"

  WriteRegStr HKCU "${CLASSES}\Refdesk.Board" "" "Refdesk board"
  WriteRegStr HKCU "${CLASSES}\Refdesk.Board\DefaultIcon" "" "${PROGRAM},0"
  WriteRegStr HKCU "${CLASSES}\Refdesk.Board\shell\open\command" "" '"${PROGRAM}" "%1"'
  WriteRegStr HKCU "${CLASSES}\.refdesk" "" "Refdesk.Board"
  WriteRegStr HKCU "${CLASSES}\.refdesk\OpenWithProgids" "Refdesk.Board" ""
  WriteRegStr HKCU "${APP_PATH}" "" "${PROGRAM}"

  WriteRegStr HKCU "${UNINSTALL}" "DisplayName" "Refdesk"
  WriteRegStr HKCU "${UNINSTALL}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINSTALL}" "DisplayIcon" "${PROGRAM}"
  WriteRegStr HKCU "${UNINSTALL}" "Publisher" "abdlrhmanmoh"
  WriteRegStr HKCU "${UNINSTALL}" "URLInfoAbout" "https://github.com/abdlrhmanmoh/refdesk"
  WriteRegStr HKCU "${UNINSTALL}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINSTALL}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegStr HKCU "${UNINSTALL}" "QuietUninstallString" '"$INSTDIR\Uninstall.exe" /S'
  WriteRegDWORD HKCU "${UNINSTALL}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINSTALL}" "NoRepair" 1
  ${GetSize} "$INSTDIR" "/S=0K" $0 $1 $2
  IntFmt $0 "0x%08X" $0
  WriteRegDWORD HKCU "${UNINSTALL}" "EstimatedSize" "$0"
  !insertmacro FileTypesChanged
SectionEnd

Section Uninstall
  !insertmacro WaitUntilClosed
  !insertmacro RemoveProgram
  Delete "$INSTDIR\Uninstall.exe"
  RMDir "$INSTDIR"
  Delete "$SMPROGRAMS\Refdesk.lnk"
  Delete "$DESKTOP\Refdesk.lnk"
  DeleteRegKey HKCU "${UNINSTALL}"
  DeleteRegKey HKCU "${APP_PATH}"
  DeleteRegKey HKCU "${CLASSES}\Refdesk.Board"
  DeleteRegValue HKCU "${CLASSES}\.refdesk\OpenWithProgids" "Refdesk.Board"
  ; Another program may have taken the file type over meanwhile.
  ReadRegStr $0 HKCU "${CLASSES}\.refdesk" ""
  ${If} $0 == "Refdesk.Board"
    DeleteRegValue HKCU "${CLASSES}\.refdesk" ""
  ${EndIf}
  DeleteRegKey /ifempty HKCU "${CLASSES}\.refdesk\OpenWithProgids"
  DeleteRegKey /ifempty HKCU "${CLASSES}\.refdesk"
  !insertmacro FileTypesChanged
SectionEnd
