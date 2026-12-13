@echo off
setlocal
cd /d "%~dp0"
echo Starting d9 Flow with Docker...
if defined D9_EXISTING_DATA_VOLUME (
    docker compose -f compose.yaml -f compose.existing-data.yaml up --build --detach --wait
) else (
    docker compose up --build --detach --wait
)
if errorlevel 1 (
    echo.
    echo d9 Flow could not start. The error is shown above.
    echo Check that Docker is running with Linux containers.
    pause
    exit /b 1
)
echo.
echo d9 Flow is running. Default address: http://localhost:5180
echo View logs: docker compose logs --tail 100 app
echo Stop app:  docker compose down
echo Your workflows are retained in the Docker volume.
pause
