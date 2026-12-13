#requires -Version 7.0
param([switch]$Simulation, [switch]$Analysis)
$ErrorActionPreference = 'Stop'
$migrationRoot = Split-Path -Parent $PSScriptRoot
$cargoCommand = Get-Command cargo.exe -ErrorAction SilentlyContinue
$cargoPath = if ($cargoCommand) { $cargoCommand.Source } else { Join-Path $env:USERPROFILE '.cargo/bin/cargo.exe' }
if (-not (Test-Path -LiteralPath $cargoPath)) { throw 'Install Rust using rustup, then reopen the terminal.' }
$apiPort = if ($env:D9_API_PORT) { [int]$env:D9_API_PORT } else { 5090 }
$frontendPort = if ($env:D9_FRONTEND_PORT) { [int]$env:D9_FRONTEND_PORT } else { 5174 }
$startupMessages = @{
    InvalidPorts = 'API and frontend ports must be different numbers from 1 to 65535.'
    AlreadyRunning = 'd9 Flow is already running at http://127.0.0.1:{0}'
    Occupied = 'Port(s) {0} are already in use. Open the existing app, stop its owning terminal, or use Start-Docker.cmd on port 5180.'
}
if ($apiPort -lt 1 -or $apiPort -gt 65535 -or $frontendPort -lt 1 -or $frontendPort -gt 65535 -or $apiPort -eq $frontendPort) {
    throw $startupMessages.InvalidPorts
}
$occupiedPorts = [Collections.Generic.List[int]]::new()
foreach ($port in @($apiPort, $frontendPort)) {
    $probe = [Net.Sockets.TcpListener]::new([Net.IPAddress]::Loopback, $port)
    try { $probe.Start() }
    catch [Net.Sockets.SocketException] { $occupiedPorts.Add($port) }
    finally { $probe.Stop() }
}
if ($occupiedPorts.Count -gt 0) {
    $existingInstance = $false
    if ($occupiedPorts.Count -eq 2) {
        try {
            $health = Invoke-RestMethod -Uri ('http://127.0.0.1:' + $apiPort + '/api/health') -TimeoutSec 2
            $frontend = Invoke-WebRequest -Uri ('http://127.0.0.1:' + $frontendPort + '/') -TimeoutSec 2
            $existingInstance = $health.service -eq 'd9 Flow' -and $health.status -eq 'ok' -and $frontend.StatusCode -eq 200 -and $frontend.Content.Contains('<title>d9 Flow</title>')
        } catch { $existingInstance = $false }
    }
    if ($existingInstance) {
        if ($Simulation -or $Analysis) {
            try { $runtime = Invoke-RestMethod -Uri ('http://127.0.0.1:' + $apiPort + '/api/agents/runtime') -TimeoutSec 2 }
            catch { throw 'The existing app does not expose simulation readiness. Stop its owning terminal and restart with -Simulation.' }
            if (-not $runtime.dryRunAvailable) { throw ('The existing app is not ready for simulation: ' + $runtime.reason + ' Stop its owning terminal and restart with the requested mode after resolving that reason.') }
            if ($Analysis -and -not $runtime.analysisConfigured) { throw 'The existing app was started without analysis configuration. Stop its owning terminal and restart with -Analysis.' }
            if ($Analysis -and -not $runtime.analysisAvailable) { Write-Warning $runtime.analysisReason }
        }
        Write-Output ($startupMessages.AlreadyRunning -f $frontendPort)
        return
    }
    throw ($startupMessages.Occupied -f ($occupiedPorts -join ', '))
}
$logDirectory = Join-Path $migrationRoot 'verification/logs'
[IO.Directory]::CreateDirectory($logDirectory) | Out-Null
$backendManifest = Join-Path $migrationRoot 'backend/Cargo.toml'
# Execution is opt-in, Windows-only, and passes settings only to the owned API child.
$simulationOptions = @{ D9_SIMULATION_ENABLED = 'false'; D9_ANALYSIS_ENABLED = 'false' }
if ($Simulation -or $Analysis) {
    if (-not $IsWindows) { throw 'Native analysis simulation currently requires Windows. Docker continues to support run management.' }
    $powerShellPath = if ($env:D9_POWERSHELL_PATH) { $env:D9_POWERSHELL_PATH } else { Join-Path $PSHOME 'pwsh.exe' }
    $runnerBundleRoot = if ($env:D9_RUNNER_BUNDLE_ROOT) { $env:D9_RUNNER_BUNDLE_ROOT } else { Join-Path $migrationRoot 'runner' }
    if (-not (Test-Path -LiteralPath $powerShellPath -PathType Leaf)) { throw 'Set D9_POWERSHELL_PATH to an existing PowerShell 7 executable.' }
    if (-not (Test-Path -LiteralPath (Join-Path $runnerBundleRoot 'bundle-manifest.json') -PathType Leaf)) { throw 'The versioned runner bundle is missing. Check D9_RUNNER_BUNDLE_ROOT.' }
    $powerShellPath = Convert-Path -LiteralPath $powerShellPath
    $runnerBundleRoot = Convert-Path -LiteralPath $runnerBundleRoot
    $simulationOptions = @{ D9_SIMULATION_ENABLED = 'true'; D9_ANALYSIS_ENABLED = 'false'; D9_POWERSHELL_PATH = $powerShellPath; D9_RUNNER_BUNDLE_ROOT = $runnerBundleRoot }
    if ($Analysis) {
        $nativeCodex = $env:D9_CODEX_PATH
        if (-not $nativeCodex) {
            $selectedCommand = Get-Command codex -ErrorAction SilentlyContinue
            if ($selectedCommand -and [IO.Path]::GetExtension($selectedCommand.Source) -ieq '.exe') { $nativeCodex = $selectedCommand.Source }
            elseif ($selectedCommand -and [IO.Path]::GetExtension($selectedCommand.Source) -in @('.ps1', '.cmd')) {
                # Resolve the selected Windows x64 npm command to its native binary, never execute its shim.
                $candidate = Join-Path (Split-Path -Parent $selectedCommand.Source) 'node_modules/@openai/codex/node_modules/@openai/codex-win32-x64/vendor/x86_64-pc-windows-msvc/bin/codex.exe'
                if (Test-Path -LiteralPath $candidate -PathType Leaf) { $nativeCodex = $candidate }
            }
        }
        if (-not $nativeCodex -or -not [IO.Path]::IsPathFullyQualified($nativeCodex) -or [IO.Path]::GetExtension($nativeCodex) -ine '.exe' -or -not (Test-Path -LiteralPath $nativeCodex -PathType Leaf)) { throw 'Set D9_CODEX_PATH to an existing absolute native codex.exe. PowerShell/npm shims are not accepted.' }
        $simulationOptions.D9_ANALYSIS_ENABLED = 'true'
        $simulationOptions.D9_CODEX_PATH = Convert-Path -LiteralPath $nativeCodex
        Write-Output 'Checking native read-only analysis policy without model requests. Simulation is enabled separately.'
    } else { Write-Output 'Starting native analysis simulation without model calls.' }
}
$previousSimulationEnvironment = @{}
try {
    foreach ($key in $simulationOptions.Keys) {
        $previousSimulationEnvironment[$key] = [Environment]::GetEnvironmentVariable($key, 'Process')
        [Environment]::SetEnvironmentVariable($key, $simulationOptions[$key], 'Process')
    }
    $apiProcess = Start-Process -FilePath $cargoPath -ArgumentList @('run', '--manifest-path', ('"' + $backendManifest + '"'), '--locked') -WorkingDirectory $migrationRoot -WindowStyle Hidden -PassThru -RedirectStandardOutput (Join-Path $logDirectory 'api.out.log') -RedirectStandardError (Join-Path $logDirectory 'api.err.log')
} finally {
    foreach ($key in $previousSimulationEnvironment.Keys) { [Environment]::SetEnvironmentVariable($key, $previousSimulationEnvironment[$key], 'Process') }
}
try {
    $ready = $false
    $deadline = [DateTime]::UtcNow.AddMinutes(2)
    while ([DateTime]::UtcNow -lt $deadline -and -not $apiProcess.HasExited) {
        try {
            $health = Invoke-RestMethod -Uri ('http://127.0.0.1:' + $apiPort + '/api/health') -TimeoutSec 1
            if ($health.status -eq 'ok') { $ready = $true; break }
        } catch { Start-Sleep -Milliseconds 250 }
    }
    if (-not $ready) { throw 'API startup failed. See verification/logs/api.err.log.' }
    if ($Simulation -or $Analysis) {
        $runtime = Invoke-RestMethod -Uri ('http://127.0.0.1:' + $apiPort + '/api/agents/runtime') -TimeoutSec 5
        if (-not $runtime.dryRunAvailable) { throw ('Native simulation is unavailable: ' + $runtime.reason) }
        Write-Output 'Native analysis simulation is ready.'
        if ($Analysis) {
            if ($runtime.analysisAvailable) { Write-Output 'Read-only analysis policy is ready. Only an explicit Analyze run action can start billable work.' }
            else { Write-Warning $runtime.analysisReason }
        }
    }
    Write-Output ('Open http://127.0.0.1:' + $frontendPort + ' — press Ctrl+C to stop both servers.')
    & npm.cmd --prefix (Join-Path $migrationRoot 'frontend') run dev
} finally {
    if (-not $apiProcess.HasExited) { $apiProcess.Kill($true); $apiProcess.WaitForExit() }
}
