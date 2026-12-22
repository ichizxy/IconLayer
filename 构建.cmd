@echo off
setlocal EnableExtensions DisableDelayedExpansion
if not "%~2"=="" (
    echo Usage: %~nx0 [exe^|portable^|clean^|menu]
    exit /b 2
)
set "mode=%~1"
if not defined mode set "mode=menu"
powershell.exe -NoProfile -File "%~dp0src\tools\Build-Desktop.ps1" -Mode "%mode%"
set "rc=%errorlevel%"
if "%~1"=="" pause
exit /b %rc%
