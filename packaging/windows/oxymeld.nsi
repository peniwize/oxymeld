; The installer for Windows; packaging/windows/build.sh runs makensis with this file.
; Based on the installer of Meld, windows/meld.nsis.
;
; Silent installation: oxymeld-VERSION-windows-x86_64.exe /S [/AllUsers | /CurrentUser] [/INSTDIR=FOLDER]

Unicode true
ManifestDPIAware true
SetCompressor /SOLID /FINAL lzma

!define KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\Oxymeld"
!define POWERSHELL '"$SYSDIR\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -NonInteractive -ExecutionPolicy Bypass'

!define MULTIUSER_EXECUTIONLEVEL Highest
!define MULTIUSER_INSTALLMODE_DEFAULT_CURRENTUSER
!define MULTIUSER_MUI
!define MULTIUSER_INSTALLMODE_COMMANDLINE
!define MULTIUSER_INSTALLMODE_INSTDIR "Oxymeld"
!define MULTIUSER_INSTALLMODE_FUNCTION correctProgramFiles
!include MultiUser.nsh
!include FileFunc.nsh
!include LogicLib.nsh
!include x64.nsh
!include WinVer.nsh
!include MUI2.nsh

Name "Oxymeld ${VERSION}"
OutFile "${OUTPUT}"
BrandingText " "
VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "Oxymeld"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "FileDescription" "Installer of Oxymeld"
VIAddVersionKey "LegalCopyright" "The Meld and Oxymeld authors, GPL-2.0-or-later"

!define MUI_ABORTWARNING
!define MUI_ICON "..\..\crates\oxymeld\data\windows\oxymeld.ico"
!define MUI_UNICON "..\..\crates\oxymeld\data\windows\oxymeld.ico"
!define MUI_FINISHPAGE_RUN "$INSTDIR\bin\oxymeld.exe"
!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_LICENSE "${FILES}\share\doc\oxymeld\COPYING"
!insertmacro MULTIUSER_PAGE_INSTALLMODE
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_COMPONENTS
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"

Var scope

!macro remember_scope
    StrCpy $scope "User"
    ${If} $MultiUser.InstallMode == "AllUsers"
        StrCpy $scope "Machine"
    ${EndIf}
!macroend

Section "Oxymeld" program
    SectionIn RO
    !insertmacro remember_scope

    ; Files of the previous version that this one does not have must not remain.
    ReadRegStr $0 SHCTX "${KEY}" "UninstallString"
    ReadRegStr $1 SHCTX "${KEY}" "InstallLocation"
    ${If} $0 != ""
        ExecWait '$0 /S /$MultiUser.InstallMode _?=$1' $2
        ${If} $2 != 0
            MessageBox MB_OK|MB_ICONSTOP "The previous version could not be removed.  Close Oxymeld and try again." /SD IDOK
            SetErrorLevel 2
            Quit
        ${EndIf}
        Delete "$1\uninstall.exe"
        RMDir "$1"
    ${EndIf}

    SetOutPath "$INSTDIR"
    File /r "${FILES}\*"
    File path.ps1
    WriteUninstaller "$INSTDIR\uninstall.exe"
    SetOutPath "$PROFILE" ; the folder in which the shortcut starts the program
    CreateShortCut "$SMPROGRAMS\Oxymeld.lnk" "$INSTDIR\bin\oxymeld.exe" "" "" "" "" "" "Compare and merge files and folders"

    ; Saved comparisons
    WriteRegStr SHCTX "Software\Classes\.meldcmp" "" "Oxymeld.Comparison"
    WriteRegStr SHCTX "Software\Classes\Oxymeld.Comparison" "" "Saved comparison"
    WriteRegStr SHCTX "Software\Classes\Oxymeld.Comparison\DefaultIcon" "" "$INSTDIR\bin\oxymeld.exe,0"
    WriteRegStr SHCTX "Software\Classes\Oxymeld.Comparison\shell\open\command" "" '"$INSTDIR\bin\oxymeld.exe" "%1"'

    WriteRegStr SHCTX "${KEY}" "DisplayName" "Oxymeld"
    WriteRegStr SHCTX "${KEY}" "DisplayIcon" "$INSTDIR\bin\oxymeld.exe,0"
    WriteRegStr SHCTX "${KEY}" "DisplayVersion" "${VERSION}"
    WriteRegStr SHCTX "${KEY}" "Publisher" "The Oxymeld authors"
    WriteRegStr SHCTX "${KEY}" "URLInfoAbout" "https://github.com/peniwize/oxymeld"
    WriteRegStr SHCTX "${KEY}" "InstallLocation" "$INSTDIR"
    WriteRegStr SHCTX "${KEY}" "UninstallString" '"$INSTDIR\uninstall.exe"'
    WriteRegStr SHCTX "${KEY}" "QuietUninstallString" '"$INSTDIR\uninstall.exe" /S /$MultiUser.InstallMode'
    WriteRegDWORD SHCTX "${KEY}" "EstimatedSize" ${SIZE}
    WriteRegDWORD SHCTX "${KEY}" "NoModify" 1
    WriteRegDWORD SHCTX "${KEY}" "NoRepair" 1
SectionEnd

Section "Command oxymeld for terminals (PATH)" path
    nsExec::ExecToLog '${POWERSHELL} -File "$INSTDIR\path.ps1" add $scope "$INSTDIR\bin"'
    Pop $0
    ${If} $0 != 0
        DetailPrint "The variable PATH could not be changed ($0)"
    ${EndIf}
SectionEnd

!insertmacro MUI_FUNCTION_DESCRIPTION_BEGIN
    !insertmacro MUI_DESCRIPTION_TEXT ${program} "The program, with all libraries that it needs"
    !insertmacro MUI_DESCRIPTION_TEXT ${path} "Terminals and tools such as Git find the program by its name"
!insertmacro MUI_FUNCTION_DESCRIPTION_END

; Delete a file of the program, or move it away if it is in use: the D-Bus server of GLib, which Oxymeld has started,
; runs a while longer.  It must not be stopped, because other programs may use it.
!macro remove FILE
    ClearErrors
    Delete "$INSTDIR\${FILE}"
    ${If} ${Errors}
        GetTempFileName $1
        Delete "$1"
        Rename "$INSTDIR\${FILE}" "$1"
    ${EndIf}
!macroend

Section "Uninstall"
    !insertmacro remember_scope
    ; The program cannot be deleted while it runs.
    ClearErrors
    ${If} ${FileExists} "$INSTDIR\bin\oxymeld.exe"
        Delete "$INSTDIR\bin\oxymeld.exe"
        ${If} ${Errors}
            MessageBox MB_OK|MB_ICONSTOP "Oxymeld is running.  Close it and try again." /SD IDOK
            SetErrorLevel 2
            Quit
        ${EndIf}
    ${EndIf}
    nsExec::ExecToLog '${POWERSHELL} -File "$INSTDIR\path.ps1" remove $scope "$INSTDIR\bin"'
    Pop $0
    Delete "$INSTDIR\path.ps1"
    !include "${UNINSTALL}"
    Delete "$INSTDIR\uninstall.exe"
    SetOutPath "$TEMP"
    RMDir "$INSTDIR"
    Delete "$SMPROGRAMS\Oxymeld.lnk"
    ReadRegStr $0 SHCTX "Software\Classes\.meldcmp" ""
    ${If} $0 == "Oxymeld.Comparison"
        DeleteRegKey SHCTX "Software\Classes\.meldcmp"
    ${EndIf}
    DeleteRegKey SHCTX "Software\Classes\Oxymeld.Comparison"
    DeleteRegKey SHCTX "${KEY}"
SectionEnd

Function .onInit
    ${IfNot} ${RunningX64}
    ${OrIfNot} ${AtLeastWin10}
        MessageBox MB_OK|MB_ICONSTOP "Oxymeld needs a 64-bit version of Windows 10 or later." /SD IDOK
        SetErrorLevel 2
        Quit
    ${EndIf}
    SetRegView 64
    !insertmacro MULTIUSER_INIT
    ; MultiUser.nsh breaks /D=FOLDER.
    ${GetParameters} $0
    ClearErrors
    ${GetOptions} '$0' "/INSTDIR=" $1
    ${IfNot} ${Errors}
        StrCpy $INSTDIR $1
    ${EndIf}
FunctionEnd

Function un.onInit
    SetRegView 64
    !insertmacro MULTIUSER_UNINIT
    ; The installation that this file belongs to, whatever the user may do otherwise
    ReadRegStr $0 HKLM "${KEY}" "InstallLocation"
    ${If} $0 == $INSTDIR
        Call un.MultiUser.InstallMode.AllUsers
    ${Else}
        Call un.MultiUser.InstallMode.CurrentUser
    ${EndIf}
FunctionEnd

; MultiUser.nsh only knows the folder for programs with 32 bits.
Function correctProgramFiles
    ${If} $MultiUser.InstallMode == "AllUsers"
        StrCpy $INSTDIR "$PROGRAMFILES64\Oxymeld"
    ${EndIf}
FunctionEnd
