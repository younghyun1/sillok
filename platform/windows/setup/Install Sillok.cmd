@echo off
setlocal
title Sillok setup
set "kit=%USERPROFILE%\Sillok-Setup"
if not exist "%kit%\Install-Sillok.ps1" (
    echo Missing setup files in "%kit%".
    pause
    exit /b 1
)
"%SystemRoot%\System32\WindowsPowerShell\v1.0\powershell.exe" -NoLogo -NoProfile -ExecutionPolicy RemoteSigned -File "%kit%\Install-Sillok.ps1"
set "result=%errorlevel%"
echo.
if not "%result%"=="0" echo Setup stopped. See the message above and the instructions in "%kit%".
pause
exit /b %result%
