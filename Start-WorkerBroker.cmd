@echo off
setlocal
cd /d "%~dp0"
where pwsh.exe >nul 2>nul
if errorlevel 1 (
    echo The foreground worker broker requires PowerShell 7 on PATH.
    pause
    exit /b 1
)
pwsh.exe -NoLogo -NoProfile -File "%~dp0scripts\Start-WorkerBroker.ps1"
if errorlevel 1 (
    echo.
    echo The worker broker stopped. Review the message above; unresolved work remains blocked.
    pause
    exit /b 1
)
pause
