@echo off
setlocal
cd /d "%~dp0"
where node.exe >nul 2>nul
if errorlevel 1 (
    echo The d9 Flow Jira helper requires the Node.js runtime.
    pause
    exit /b 1
)
where codex.exe >nul 2>nul
if errorlevel 1 (
    echo The d9 Flow Jira helper requires Codex on the Windows host.
    pause
    exit /b 1
)
node.exe "%~dp0scripts\WindowsJiraHelper.mjs" "%~1"
if errorlevel 1 pause
