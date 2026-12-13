@echo off
setlocal
cd /d "%~dp0"
where node.exe >nul 2>nul
if errorlevel 1 (
    echo The d9 Flow repository helper requires the Node.js runtime.
    pause
    exit /b 1
)
node.exe "%~dp0scripts\WindowsRepositoryHelper.mjs" "%~1"
if errorlevel 1 pause
