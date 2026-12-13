@echo off
setlocal EnableExtensions DisableDelayedExpansion
pushd "%~dp0..\.." || (pause & exit /b 1)

powershell.exe -NoProfile -NonInteractive -File src\tools\Run-Desktop.ps1 -Restore
set "rc=%errorlevel%"
popd
if not "%rc%"=="0" pause
exit /b %rc%
