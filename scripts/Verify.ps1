param([switch]$Browser)
$ErrorActionPreference = 'Stop'
$migrationRoot = Split-Path -Parent $PSScriptRoot
$cargoCommand = Get-Command cargo.exe -ErrorAction SilentlyContinue
$cargoPath = if ($cargoCommand) { $cargoCommand.Source } else { Join-Path $env:USERPROFILE '.cargo/bin/cargo.exe' }
$manifest = Join-Path $migrationRoot 'backend/Cargo.toml'
$frontend = Join-Path $migrationRoot 'frontend'
$evidence = [Collections.Generic.List[object]]::new()

<#
.SYNOPSIS
Runs a required check and captures its actual command, output, and exit code.
#>
function Invoke-ProjectCheck {
    param([string]$Executable, [string[]]$Arguments, [string]$Claim)
    $commandText = $Executable + ' ' + ($Arguments -join ' ')
    $output = & $Executable @Arguments 2>&1 | ForEach-Object { $_.ToString() }
    $exitCode = $LASTEXITCODE
    $output | ForEach-Object { Write-Output $_ }
    $evidence.Add([ordered]@{ Claim = $Claim; Command = $commandText; Output = @($output); ExitCode = $exitCode; Verdict = $(if ($exitCode -eq 0) { 'verified' } else { 'failed' }) })
    if ($exitCode -ne 0) { throw ('Check failed: ' + $commandText) }
}

try {
    Invoke-ProjectCheck $cargoPath @('fmt', '--manifest-path', $manifest, '--all', '--', '--check') 'Rust source matches rustfmt.'
    Invoke-ProjectCheck $cargoPath @('check', '--manifest-path', $manifest, '--locked') 'The Rust server compiles with its lockfile.'
    Invoke-ProjectCheck $cargoPath @('test', '--manifest-path', $manifest, '--locked') 'Backend workflow behavior tests pass.'
    Invoke-ProjectCheck $cargoPath @('clippy', '--manifest-path', $manifest, '--all-targets', '--locked', '--', '-D', 'warnings') 'Rust lint reports no warnings.'
    Invoke-ProjectCheck 'npm.cmd' @('--prefix', $frontend, 'ci', '--ignore-scripts', '--registry', 'https://registry.npmjs.org') 'The frontend restores from its lockfile.'
    Invoke-ProjectCheck 'npm.cmd' @('--prefix', $frontend, 'run', 'build') 'The TypeScript application compiles and bundles.'
    Invoke-ProjectCheck 'npm.cmd' @('--prefix', $frontend, 'run', 'test', '--', '--run') 'Frontend graph behavior tests pass.'
    if ($Browser) {
        Invoke-ProjectCheck 'npm.cmd' @('--prefix', $frontend, 'run', 'test:e2e') 'Real browser workflow interactions pass.'
    }
} finally {
    $report = [ordered]@{ scope = 'S3'; checkedAt = [DateTimeOffset]::UtcNow.ToString('O'); checks = @($evidence.ToArray()) }
    $report | ConvertTo-Json -Depth 8 | Set-Content -LiteralPath (Join-Path $migrationRoot 'verification/checks.json') -Encoding utf8
}
