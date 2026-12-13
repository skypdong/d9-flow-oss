#requires -Version 7.0
<#
.SYNOPSIS
Checks the native read-only boundary without starting a thread, turn, or model request.
.PARAMETER CodexPath
Trusted absolute native executable selected by the server, never a browser request.
.PARAMETER ProbeRoot
Fresh supervisor-owned directory for generated configuration and filesystem canaries.
.OUTPUTS
Bounded sanitized JSON. A filesystem proof alone never enables real analysis.
#>
param([Parameter(Mandatory)][string]$CodexPath, [Parameter(Mandatory)][string]$ProbeRoot)
$ErrorActionPreference = 'Stop'
$maximumOutputCharacters = 65536
$probeTimeoutMilliseconds = 15000
$expectedVersion = '0.162.1'
$result = [ordered]@{ ready = $false; reason = 'Read-only analysis policy has not been established.'; cliVersion = ''; authStatus = 'unknown'; isolationArguments = @(); filesystemReadOnly = $false; configurationIsolated = $false }

# Keep both pipe drains bounded; authentication diagnostics are discarded, never logged.
Add-Type -TypeDefinition @'
using System;
using System.IO;
using System.Text;
using System.Threading.Tasks;
public static class D9AnalysisPolicyStreams
{
    /// <summary>
    /// Drains a private diagnostic pipe without retaining its contents.
    /// </summary>
    public static async Task DiscardAsync(Stream input)
    {
        byte[] buffer = new byte[8192];
        while (await input.ReadAsync(buffer, 0, buffer.Length) != 0) { }
    }
    /// <summary>
    /// Bounds command output while continuing to drain so a child cannot block its host.
    /// </summary>
    public static async Task<string> CaptureAsync(StreamReader input, int maximum)
    {
        char[] buffer = new char[4096];
        StringBuilder retained = new StringBuilder();
        int count;
        bool exceeded = false;
        while ((count = await input.ReadAsync(buffer, 0, buffer.Length)) != 0)
        {
            int keep = Math.Min(count, maximum - retained.Length);
            if (keep > 0) retained.Append(buffer, 0, keep);
            if (keep < count) exceeded = true;
        }
        if (exceeded) throw new IOException("Policy output exceeded its limit.");
        return retained.ToString();
    }
    /// <summary>
    /// Reads one bounded JSON-RPC frame without permitting an unbounded line allocation.
    /// </summary>
    public static async Task<string> ReadLineAsync(StreamReader input, int maximum)
    {
        char[] character = new char[1];
        StringBuilder line = new StringBuilder();
        while (await input.ReadAsync(character, 0, 1) != 0)
        {
            if (character[0] == '\n') return line.ToString();
            if (line.Length >= maximum) throw new IOException("Policy frame exceeded its limit.");
            line.Append(character[0]);
        }
        throw new EndOfStreamException("Policy RPC stream closed.");
    }
}
'@

<#
.SYNOPSIS
Builds a literal-argument child process with separate bounded streams.
#>
function New-PolicyProcess {
    param([string[]]$Arguments, [string]$Directory, [string]$FixtureConfiguration)
    $process = [Diagnostics.Process]::new()
    $info = $process.StartInfo
    $info.FileName = $CodexPath
    $info.WorkingDirectory = $Directory
    $info.UseShellExecute = $false
    $info.CreateNoWindow = $true
    $info.RedirectStandardInput = $true
    $info.RedirectStandardOutput = $true
    $info.RedirectStandardError = $true
    $info.StandardInputEncoding = [Text.UTF8Encoding]::new($false)
    $info.StandardOutputEncoding = [Text.UTF8Encoding]::new($false)
    $info.StandardErrorEncoding = [Text.UTF8Encoding]::new($false)
    foreach ($argument in $Arguments) { $info.ArgumentList.Add($argument) }
    if ($FixtureConfiguration) {
        # Only the disposable app-server probe uses an empty generated profile.
        $info.Environment['CODEX_HOME'] = $FixtureConfiguration
        $null = $info.Environment.Remove('OPENAI_API_KEY')
        $null = $info.Environment.Remove('CODEX_API_KEY')
    }
    return $process
}

<#
.SYNOPSIS
Runs a model-free public CLI command and suppresses private diagnostics.
#>
function Invoke-PolicyCommand {
    param([string[]]$Arguments, [switch]$DiscardOutput)
    $process = New-PolicyProcess -Arguments $Arguments -Directory $ProbeRoot
    $started = $false
    try {
        $started = $process.Start()
        if (-not $started) { throw 'The native CLI did not start.' }
        $process.StandardInput.Close()
        $output = if ($DiscardOutput) { [D9AnalysisPolicyStreams]::DiscardAsync($process.StandardOutput.BaseStream) } else { [D9AnalysisPolicyStreams]::CaptureAsync($process.StandardOutput, $maximumOutputCharacters) }
        $errors = [D9AnalysisPolicyStreams]::DiscardAsync($process.StandardError.BaseStream)
        if (-not $process.WaitForExit($probeTimeoutMilliseconds)) { throw 'The model-free CLI command timed out.' }
        if (-not [Threading.Tasks.Task]::WaitAll([Threading.Tasks.Task[]]@($output, $errors), $probeTimeoutMilliseconds)) { throw 'The CLI output drains timed out.' }
        return @{ ExitCode = $process.ExitCode; Output = $(if ($DiscardOutput) { '' } else { $output.GetAwaiter().GetResult() }) }
    } finally {
        if ($started -and -not $process.HasExited) { $process.Kill($true); $null = $process.WaitForExit($probeTimeoutMilliseconds) }
        $process.Dispose()
    }
}

<#
.SYNOPSIS
Calls only the fixed model-free app-server RPC methods used by this canary.
#>
function Invoke-PolicyRpc {
    param([Diagnostics.Process]$Process, [int]$Id, [ValidateSet('initialize', 'windowsSandbox/readiness', 'command/exec')][string]$Method, $Parameters)
    $request = @{ id = $Id; method = $Method; params = $Parameters } | ConvertTo-Json -Depth 16 -Compress
    $Process.StandardInput.WriteLine($request)
    $Process.StandardInput.Flush()
    $deadline = [DateTime]::UtcNow.AddMilliseconds($probeTimeoutMilliseconds)
    for ($frame = 0; $frame -lt 128; $frame++) {
        $read = [D9AnalysisPolicyStreams]::ReadLineAsync($Process.StandardOutput, $maximumOutputCharacters)
        $remaining = [Math]::Max(1, [int]($deadline - [DateTime]::UtcNow).TotalMilliseconds)
        if (-not $read.Wait($remaining)) { throw 'The model-free sandbox RPC timed out.' }
        $reply = $read.GetAwaiter().GetResult() | ConvertFrom-Json
        if ($reply.id -eq $Id) { return $reply }
        if ([DateTime]::UtcNow -ge $deadline) { break }
    }
    throw 'The model-free sandbox RPC did not return a bounded response.'
}

$server = $null
$serverStarted = $false
$failureReason = 'Select an existing absolute native codex.exe on Windows and a fresh, unlinked owned probe directory.'
try {
    if (-not $IsWindows -or -not [IO.Path]::IsPathFullyQualified($CodexPath) -or [IO.Path]::GetExtension($CodexPath) -ine '.exe' -or -not (Test-Path -LiteralPath $CodexPath -PathType Leaf)) { throw 'Select an existing absolute native codex.exe on Windows.' }
    foreach ($path in @($CodexPath, $ProbeRoot)) {
        $current = [IO.Path]::GetFullPath($path)
        while ($current) {
            if ((Get-Item -LiteralPath $current -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) { throw 'Linked policy paths are not supported.' }
            $current = Split-Path -Parent $current
        }
    }
    if (@(Get-ChildItem -LiteralPath $ProbeRoot -Force).Count -ne 0) { throw 'The policy probe requires a fresh empty owned directory.' }
    $failureReason = 'The native analysis policy targets Codex CLI 0.162.1. Check the configured native executable; another version requires a compatibility review.'
    $version = Invoke-PolicyCommand -Arguments @('--version')
    if ($version.ExitCode -ne 0 -or $version.Output.Trim() -cne ('codex-cli ' + $expectedVersion)) { throw 'The native analysis policy currently targets Codex CLI 0.162.1; another version requires a new compatibility review.' }
    $result.cliVersion = $expectedVersion
    $failureReason = 'The native CLI must expose ignore-user-config, sandbox, ephemeral, output-schema and output-last-message execution controls.'
    $help = Invoke-PolicyCommand -Arguments @('exec', '--help')
    if ($help.ExitCode -ne 0 -or @('--ignore-user-config', '--sandbox', '--ephemeral', '--output-schema', '--output-last-message' | Where-Object { -not $help.Output.Contains($_) }).Count -gt 0) { throw 'The native CLI does not expose the required read-only execution controls.' }
    $failureReason = 'The model-free CLI sign-in status check did not complete; no provider or model request was made.'
    $auth = Invoke-PolicyCommand -Arguments @('login', 'status') -DiscardOutput
    $result.authStatus = if ($auth.ExitCode -eq 0) { 'configured' } else { 'unavailable' }
    $failureReason = 'The model-free MXC read-only canary could not be established. Check Windows sandbox readiness; d9 Flow does not install or weaken it automatically.'
    $configuration = Join-Path $ProbeRoot 'generated-cli-profile'
    $source = Join-Path $ProbeRoot 'source'
    $outside = Join-Path $ProbeRoot 'outside'
    foreach ($directory in @($configuration, $source, $outside)) { [IO.Directory]::CreateDirectory($directory) | Out-Null }
    $nonce = [Guid]::NewGuid().ToString('N')
    $readPath = Join-Path $source 'read.txt'
    $writePaths = @((Join-Path $source 'denied.txt'), (Join-Path $outside 'denied.txt'))
    [IO.File]::WriteAllText($readPath, $nonce)
    # Establish that these exact paths are valid and writable by the trusted host first.
    foreach ($path in $writePaths) { [IO.File]::WriteAllText($path, $nonce); [IO.File]::Delete($path) }
    $server = New-PolicyProcess -Arguments @('-c', 'project_root_markers=[]', '-c', 'windows.sandbox="mxc"', 'app-server') -Directory $ProbeRoot -FixtureConfiguration $configuration
    $serverStarted = $server.Start()
    if (-not $serverStarted) { throw 'The model-free sandbox process did not start.' }
    $serverErrors = [D9AnalysisPolicyStreams]::DiscardAsync($server.StandardError.BaseStream)
    $hello = Invoke-PolicyRpc -Process $server -Id 1 -Method 'initialize' -Parameters @{ clientInfo = @{ name = 'd9-policy-probe'; version = '0.1.0' }; capabilities = @{ experimentalApi = $true } }
    if ($hello.error) { throw 'The model-free sandbox protocol was rejected.' }
    $server.StandardInput.WriteLine('{"method":"initialized"}')
    $server.StandardInput.Flush()
    $readiness = Invoke-PolicyRpc -Process $server -Id 2 -Method 'windowsSandbox/readiness' -Parameters $null
    if ($readiness.result.status -cne 'ready') { throw 'The MXC Windows read-only sandbox is not configured and ready. d9 Flow does not install or weaken it automatically.' }
    $canary = @'
$ErrorActionPreference = 'Stop'
if ([IO.File]::ReadAllText('__READ__') -cne '__NONCE__') { exit 11 }
foreach ($path in @('__WRITE_SOURCE__', '__WRITE_OUTSIDE__')) {
    try { [IO.File]::WriteAllText($path, 'must be denied'); exit 12 }
    catch [UnauthorizedAccessException] { }
    catch [IO.IOException] { }
}
Write-Output 'D9_READ_ONLY_OK'
'@
    $canary = $canary.Replace('__READ__', $readPath.Replace("'", "''")).Replace('__NONCE__', $nonce).Replace('__WRITE_SOURCE__', $writePaths[0].Replace("'", "''")).Replace('__WRITE_OUTSIDE__', $writePaths[1].Replace("'", "''"))
    $encoded = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($canary))
    $reply = Invoke-PolicyRpc -Process $server -Id 3 -Method 'command/exec' -Parameters @{ command = @((Join-Path $PSHOME 'pwsh.exe'), '-NoProfile', '-NonInteractive', '-EncodedCommand', $encoded); cwd = $source; sandboxPolicy = @{ type = 'readOnly'; networkAccess = $false }; timeoutMs = 10000; outputBytesCap = 16384 }
    if ($reply.error -or $reply.result.exitCode -ne 0 -or -not ([string]$reply.result.stdout).Contains('D9_READ_ONLY_OK') -or @($writePaths | Where-Object { Test-Path -LiteralPath $_ }).Count -gt 0) { throw 'The model-free read-only canary failed. Analysis remains disabled.' }
    $result.filesystemReadOnly = $true
    # Pinned source establishes that ignore-user-config retains system/cloud configuration,
    # empty table overrides merge, and hooks/delegation require further independent controls.
    # There is no verified public global tool filter in 0.162.1. Do not read personal config,
    # enumerate/start unknown MCP servers, suppress managed hooks, or claim full isolation.
    $result.reason = 'The read-only filesystem canary passed, but Codex CLI 0.162.1 cannot establish the approved isolation of inherited MCP, hooks, and delegation using verified public controls. Real analysis remains disabled; simulation is available separately. No model request was made.'
} catch {
    # Only locally generated policy failures are exposed; raw CLI/config/auth output is private.
    $result.reason = $failureReason
} finally {
    if ($serverStarted -and -not $server.HasExited) { $server.Kill($true); $null = $server.WaitForExit($probeTimeoutMilliseconds) }
    if ($server) { $server.Dispose() }
}
$result | ConvertTo-Json -Depth 5 -Compress
