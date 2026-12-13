@echo off
setlocal
cd /d "%~dp0"
where pwsh.exe >nul 2>nul
if errorlevel 1 (
    echo Native development requires PowerShell 7.
    echo Use Start-Docker.cmd to run with Docker instead.
    pause
    exit /b 1
)
pwsh.exe -NoLogo -NoProfile -File "%~dp0scripts\Start.ps1"
if errorlevel 1 (
    echo.
    echo d9 Flow could not start. The error is shown above.
    pause
    exit /b 1
)
pause
