@echo off
setlocal EnableExtensions DisableDelayedExpansion
set "mode=%~1"
if not defined mode set "mode=menu"
powershell.exe -NoProfile -File "%~dp0src\tools\Build-Desktop.ps1" -Mode "%mode%"
set "rc=%errorlevel%"
if "%~1"=="" pause
exit /b %rc%
