@echo off
setlocal
cd /d "%~dp0"
if defined D9_POWERSHELL_PATH (
    if not exist "%D9_POWERSHELL_PATH%" (
        echo D9_POWERSHELL_PATH must point to an existing PowerShell 7 executable.
        pause
        exit /b 1
    )
    "%D9_POWERSHELL_PATH%" -NoLogo -NoProfile -File "%~dp0scripts\Start.ps1" -Simulation
) else (
    where pwsh.exe >nul 2>nul
    if errorlevel 1 (
        echo Native simulation requires PowerShell 7. Set D9_POWERSHELL_PATH or add pwsh.exe to PATH.
        pause
        exit /b 1
    )
    pwsh.exe -NoLogo -NoProfile -File "%~dp0scripts\Start.ps1" -Simulation
)
if errorlevel 1 (
    echo.
    echo d9 Flow simulation could not start. The error is shown above.
    pause
    exit /b 1
)
pause
