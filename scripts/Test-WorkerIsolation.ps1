#requires -Version 7.0
<#
.SYNOPSIS
Verifies one offline, disposable worker-container boundary without enabling production execution.
.PARAMETER RepositoryRoot
Reviewed migration root containing the fixed probe build context. No other build context is accepted.
.PARAMETER OutputDirectory
Evidence directory. Fresh phase4e job/report names prevent overwriting previous evidence.
.PARAMETER DiagnosticPartialResources
Runs bounded diagnostic fixtures when swap containment is unavailable; the result remains partial.
.PARAMETER SkipBuild
Uses only the already built, source-hash-labeled probe image; never pulls an image.
.PARAMETER SelfTest
Exercises host bounds and refusal logic without calling Docker or the management app.
.OUTPUTS
Bounded JSON evidence and exit 0 for the scoped proof, 2 for a missing prerequisite, or 1 for failure.
#>
[CmdletBinding()]
param(
    [string]$RepositoryRoot = (Split-Path -Parent $PSScriptRoot),
    [string]$OutputDirectory = '',
    [switch]$DiagnosticPartialResources,
    [switch]$SkipBuild,
    [switch]$SelfTest,
    [string]$AppBaseUri = 'http://127.0.0.1:5180'
)
$ErrorActionPreference = 'Stop'
$streamLimit = 65536
$caseMilliseconds = 45000
$cleanupMilliseconds = 5000
$totalSeconds = 600
$baseImage = 'debian@sha256:f9c6a2fd2ddbc23e336b6257a5245e31f996953ef06cd13a59fa0a1df2d5c252'
$endpointImage = 'sha256:0623dc260a65d0035bb0343a98912dc007754e9de4fe3114beb26f5e6b0548e4'
$probeTag = 'd9-flow-worker-probe:phase4e'
$sourceLabel = 'd9.phase4e.probe-source'
$jobLabel = 'd9.phase4e.job'
$policyLabel = 'd9.phase4e.policy'
$maximumCommands = 240
$maximumCleanupCommands = 256
$normalCommandCount = 0
$cleanupCommandCount = 0
$maximumReportBytes = 2097152
$jobId = [Guid]::NewGuid().ToString('N')
$nonce = [Guid]::NewGuid().ToString('N')
$startedAt = [DateTimeOffset]::UtcNow
$deadline = $startedAt.AddSeconds($totalSeconds - 120)
$finalDeadline = $startedAt.AddSeconds($totalSeconds)
$caseDeadline = $null
$cleanupCaseDeadline = $null
$commands = [Collections.Generic.List[object]]::new()
$checks = [Collections.Generic.List[object]]::new()
$resources = [Collections.Generic.List[object]]::new()
$cleanupFailures = [Collections.Generic.List[string]]::new()
$unresolvedCreations = [Collections.Generic.List[object]]::new()
$policyHash = ''
$probeSourceHash = ''
$probeImageId = ''
$dockerPath = ''
$dockerClientConfig = ''
$dockerHost = $(if ($IsWindows) { 'npipe:////./pipe/docker_engine' } else { 'unix:///var/run/docker.sock' })
$partial = $false
$failed = $false
$failure = ''
$completeResourceBudgetVerified = $false
$containerBoundaryChecks = $false
$fixtureRoot = ''
$reportPath = ''
$ledgerPath = ''
$beforeApp = $null
$afterApp = $null

if (-not ('D9WorkerProofStreams' -as [type])) {
    Add-Type -TypeDefinition @'
using System;
using System.IO;
using System.Text;
using System.Threading.Tasks;
/// <summary>
/// Retains bounded bytes while draining both owned child streams independently.
/// </summary>
public static class D9WorkerProofStreams
{
    /// <summary>
    /// Captured prefix and byte count; truncation never stops the pipe drain.
    /// </summary>
    public sealed class Capture
    {
        /// <summary>
        /// Decoded bounded UTF-8 prefix.
        /// </summary>
        public string Text { get; set; } = "";
        /// <summary>
        /// Total bytes actually drained.
        /// </summary>
        public long Bytes { get; set; }
        /// <summary>
        /// Exact bounded prefix for byte-preserving evidence.
        /// </summary>
        public byte[] Raw { get; set; } = Array.Empty<byte>();
        /// <summary>
        /// Whether the stream exceeded the retained prefix.
        /// </summary>
        public bool Truncated { get; set; }
    }
    /// <summary>
    /// Reads an owned stream to EOF using a fixed buffer and capped prefix.
    /// </summary>
    public static async Task<Capture> DrainAsync(Stream input, int maximum)
    {
        byte[] buffer = new byte[8192];
        using var retained = new MemoryStream(maximum);
        long bytes = 0;
        int count;
        while ((count = await input.ReadAsync(buffer, 0, buffer.Length)) != 0)
        {
            bytes = checked(bytes + count);
            int keep = Math.Min(count, maximum - (int)retained.Length);
            if (keep > 0) retained.Write(buffer, 0, keep);
        }
        byte[] raw = retained.ToArray();
        char[] characters = new char[maximum];
        Encoding.UTF8.GetDecoder().Convert(raw, 0, raw.Length, characters, 0, characters.Length, false, out _, out int used, out _);
        return new Capture { Text = new string(characters, 0, used), Raw = raw, Bytes = bytes, Truncated = bytes > maximum };
    }
}
'@
}

<#
.SYNOPSIS
Computes a lowercase hash without consulting repositories or credentials.
#>
function Get-ProofHash {
    param([string]$Text)
    return [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData([Text.Encoding]::UTF8.GetBytes($Text))).ToLowerInvariant()
}
<#
.SYNOPSIS
Rejects reparse points in existing output ancestors before any host evidence write.
#>
function Assert-UnlinkedPath {
    param([string]$Path)
    $current = [IO.Path]::GetFullPath($Path)
    while ($current) {
        if (Test-Path -LiteralPath $current) {
            if ((Get-Item -LiteralPath $current -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) { throw 'Linked verification paths are refused.' }
        }
        $parent = Split-Path -Parent $current
        if ($parent -eq $current) { break }
        $current = $parent
    }
}
<#
.SYNOPSIS
Writes bounded evidence through a fresh temporary file and same-directory replacement.
#>
function Write-ProofJson {
    param([string]$Path, $Value, [int]$Maximum = 2097152)
    Assert-UnlinkedPath $Path
    $json = $Value | ConvertTo-Json -Depth 32
    $bytes = [Text.UTF8Encoding]::new($false).GetBytes($json)
    if ($bytes.Length -gt $Maximum) { throw 'Verification JSON exceeded its retained bound.' }
    $temporary = $Path + '.' + [Guid]::NewGuid().ToString('N') + '.tmp'
    $file = [IO.File]::Open($temporary, [IO.FileMode]::CreateNew, [IO.FileAccess]::Write, [IO.FileShare]::None)
    try { $file.Write($bytes); $file.Flush($true) } finally { $file.Dispose() }
    [IO.File]::Move($temporary, $Path, $true)
}
<#
.SYNOPSIS
Resolves one safe generated output root without removing previous evidence.
#>
function Initialize-ProofOutput {
    if ([string]::IsNullOrWhiteSpace($OutputDirectory)) { $script:OutputDirectory = Join-Path $RepositoryRoot 'verification' }
    $script:OutputDirectory = [IO.Path]::GetFullPath($OutputDirectory)
    Assert-UnlinkedPath $OutputDirectory
    [void][IO.Directory]::CreateDirectory($OutputDirectory)
    $script:fixtureRoot = Join-Path $OutputDirectory ('phase4e-' + $jobId)
    if (Test-Path -LiteralPath $fixtureRoot) { throw 'Fresh verification identity already exists.' }
    [void][IO.Directory]::CreateDirectory($fixtureRoot)
    $script:ledgerPath = Join-Path $fixtureRoot 'ledger.json'
    $script:dockerClientConfig = Join-Path $fixtureRoot 'docker-client'
    [void][IO.Directory]::CreateDirectory($dockerClientConfig)
    [IO.File]::WriteAllText((Join-Path $dockerClientConfig 'config.json'), '{}', [Text.UTF8Encoding]::new($false))
    $script:reportPath = Join-Path $OutputDirectory ('phase4e-' + $jobId + '.json')
    if (Test-Path -LiteralPath $reportPath) { throw 'Previous verification report would be overwritten.' }
}
<#
.SYNOPSIS
Runs a literal-argument process with independent bounded drains and owned-handle cleanup.
#>
function Invoke-BoundedProcess {
    param([string]$Executable, [string[]]$Arguments, [int]$Milliseconds = 45000, [string]$Directory = $fixtureRoot, [DateTimeOffset]$HardDeadline = [DateTimeOffset]::MaxValue)
    $process = [Diagnostics.Process]::new()
    $info = $process.StartInfo
    $info.FileName = $Executable
    $info.WorkingDirectory = $Directory
    $info.UseShellExecute = $false
    $info.CreateNoWindow = $true
    if ($Executable -ceq $script:dockerPath -and $script:dockerClientConfig) {
        foreach ($name in @('DOCKER_CONTEXT','DOCKER_HOST','DOCKER_CONFIG','DOCKER_TLS_VERIFY','DOCKER_CERT_PATH')) { [void]$info.Environment.Remove($name) }
    }
    $info.RedirectStandardInput = $true
    $info.RedirectStandardOutput = $true
    $info.RedirectStandardError = $true
    foreach ($argument in $Arguments) { $info.ArgumentList.Add($argument) }
    $started = $false
    $timedOut = $false
    $watch = [Diagnostics.Stopwatch]::StartNew()
    $cleanupEnd = [DateTimeOffset]::UtcNow.AddMilliseconds($Milliseconds + $cleanupMilliseconds)
    if ($HardDeadline -lt $cleanupEnd) { $cleanupEnd = $HardDeadline }
    try {
        if ([DateTimeOffset]::UtcNow -ge $cleanupEnd) { throw 'Owned command deadline expired before launch.' }
        $started = $process.Start()
        if (-not $started) { throw 'Owned command did not start.' }
        $process.StandardInput.Close()
        $output = [D9WorkerProofStreams]::DrainAsync($process.StandardOutput.BaseStream, $streamLimit)
        $errors = [D9WorkerProofStreams]::DrainAsync($process.StandardError.BaseStream, $streamLimit)
        $wait = [Math]::Max(0, [Math]::Min($Milliseconds, [int]($cleanupEnd - [DateTimeOffset]::UtcNow).TotalMilliseconds))
        if (-not $process.WaitForExit($wait)) {
            $timedOut = $true
            $process.Kill($true)
            $remaining = [Math]::Max(0, [int]($cleanupEnd - [DateTimeOffset]::UtcNow).TotalMilliseconds)
            if (-not $process.WaitForExit($remaining)) { throw 'Owned command exceeded its shared cleanup deadline.' }
        } else {
            $drainEnd = [DateTimeOffset]::UtcNow.AddMilliseconds($cleanupMilliseconds)
            if ($drainEnd -lt $cleanupEnd) { $cleanupEnd = $drainEnd }
        }
        $remaining = [Math]::Max(0, [int]($cleanupEnd - [DateTimeOffset]::UtcNow).TotalMilliseconds)
        if (-not [Threading.Tasks.Task]::WaitAll([Threading.Tasks.Task[]]@($output, $errors), $remaining)) { throw 'Owned streams exceeded the shared cleanup deadline.' }
        $stdout = $output.GetAwaiter().GetResult()
        $stderr = $errors.GetAwaiter().GetResult()
        return [pscustomobject]@{ ExitCode = $process.ExitCode; TimedOut = $timedOut; Milliseconds = $watch.ElapsedMilliseconds; Stdout = $stdout.Text; Stderr = $stderr.Text; StdoutRaw = $stdout.Raw; StderrRaw = $stderr.Raw; StdoutBytes = $stdout.Bytes; StderrBytes = $stderr.Bytes; StdoutTruncated = $stdout.Truncated; StderrTruncated = $stderr.Truncated }
    } finally {
        if ($started -and -not $process.HasExited) {
            $process.Kill($true)
            $remaining = [Math]::Max(0, [int]($cleanupEnd - [DateTimeOffset]::UtcNow).TotalMilliseconds)
            [void]$process.WaitForExit($remaining)
        }
        $process.Dispose()
    }
}

<#
.SYNOPSIS
Records a bounded check independently of overall readiness and production authority.
#>
function Add-ProofCheck {
    param([string]$Name, [ValidateSet('verified','partial','failed')][string]$Status, $Observed)
    $checks.Add([ordered]@{ name = $Name; status = $Status; observed = $Observed })
    if ($Status -eq 'partial') { $script:partial = $true }
    if ($Status -eq 'failed') { $script:failed = $true }
}
<#
.SYNOPSIS
Keeps partial results and cleanup failures from becoming a successful proof.
#>
function Get-ProofExitCode {
    param([bool]$Failed, [bool]$Partial, [bool]$CleanupFailed)
    if ($Failed -or $CleanupFailed) { return 1 }
    if ($Partial) { return 2 }
    return 0
}
<#
.SYNOPSIS
Compares exact captured resource identity and labels before any destructive Docker operation.
#>
function Test-ResourceIdentity {
    param($Resource, $Observed)
    if ($null -eq $Observed -or $Resource.JobId -ne $jobId -or $Resource.PolicyHash -ne $policyHash) { return $false }
    $labels = if ($Resource.Kind -eq 'container') { $Observed.Config.Labels } else { $Observed.Labels }
    if ($null -eq $labels -or $labels.$jobLabel -cne $Resource.JobId -or $labels.$policyLabel -cne $Resource.PolicyHash) { return $false }
    if ($Resource.Kind -eq 'volume') { return $Observed.Name -ceq $Resource.Id }
    if ($Observed.Id -cne $Resource.Id -or $Resource.Id -cnotmatch '^[a-f0-9]{64}$') { return $false }
    if ($Resource.Kind -eq 'container' -and $Observed.Image -cne $Resource.ImageId) { return $false }
    return $true
}
<#
.SYNOPSIS
Clamps all subprocesses to shared case, operation and final cleanup deadlines before launch.
#>
function Get-ProofBudget {
    param([int]$Requested, [switch]$Cleanup)
    $now = [DateTimeOffset]::UtcNow
    $limits = [Collections.Generic.List[DateTimeOffset]]::new()
    $limits.Add($finalDeadline)
    if ($Cleanup) {
        if ($null -ne $script:cleanupCaseDeadline) { $limits.Add($script:cleanupCaseDeadline) }
    } else {
        $limits.Add($deadline)
        if ($null -ne $script:caseDeadline) { $limits.Add($script:caseDeadline) }
    }
    $budget = $Requested
    foreach ($limit in $limits) { $budget = [Math]::Min($budget, [int]($limit - $now).TotalMilliseconds) }
    if ($budget -le 0) { throw 'Shared verification deadline reached before process launch.' }
    return $budget
}

<#
.SYNOPSIS
Executes only fixed Docker arguments while reserving bounded cleanup authority after normal-budget failure.
#>
function Invoke-ProofDocker {
    param([string[]]$Arguments, [switch]$AllowFailure, [switch]$Cleanup, [int]$Milliseconds = 45000)
    if ($Cleanup) {
        if ($script:cleanupCommandCount -ge $maximumCleanupCommands) { throw 'Bounded cleanup command allowance exhausted.' }
        $script:cleanupCommandCount++
    } else {
        if ($script:normalCommandCount -ge $maximumCommands) { throw 'Verification command-count bound reached; reserved cleanup remains available.' }
        $script:normalCommandCount++
    }
    $Milliseconds = Get-ProofBudget -Requested $Milliseconds -Cleanup:$Cleanup
    $effectiveArguments = if ($SelfTest) { $Arguments } else { @('--config', $dockerClientConfig, '--host', $dockerHost) + $Arguments }
    $hard = $finalDeadline
    if ($Cleanup) {
        $candidate = [DateTimeOffset]::UtcNow.AddMilliseconds($Milliseconds)
        if ($candidate -lt $hard) { $hard = $candidate }
        if ($null -ne $script:cleanupCaseDeadline -and $script:cleanupCaseDeadline -lt $hard) { $hard = $script:cleanupCaseDeadline }
        $Milliseconds = [Math]::Max(1, $Milliseconds - [Math]::Min(1000, [int]($Milliseconds / 3)))
    } else {
        foreach ($limit in @($deadline, $script:caseDeadline)) {
            if ($null -ne $limit -and $limit.AddMilliseconds($cleanupMilliseconds) -lt $hard) { $hard = $limit.AddMilliseconds($cleanupMilliseconds) }
        }
    }
    $result = Invoke-BoundedProcess -Executable $dockerPath -Arguments $effectiveArguments -Milliseconds $Milliseconds -HardDeadline $hard
    $index = $commands.Count
    [IO.File]::WriteAllBytes((Join-Path $fixtureRoot ('command-' + $index + '-stdout.log')), $result.StdoutRaw)
    [IO.File]::WriteAllBytes((Join-Path $fixtureRoot ('command-' + $index + '-stderr.log')), $result.StderrRaw)
    $commands.Add([ordered]@{ command = @('docker') + $effectiveArguments; exitCode = $result.ExitCode; timedOut = $result.TimedOut; milliseconds = $result.Milliseconds; stdout = $result.Stdout.Substring(0, [Math]::Min(1024, $result.Stdout.Length)); stderr = $result.Stderr.Substring(0, [Math]::Min(1024, $result.Stderr.Length)); stdoutBytes = $result.StdoutBytes; stderrBytes = $result.StderrBytes; stdoutTruncated = $result.StdoutTruncated; stderrTruncated = $result.StderrTruncated })
    if (-not $AllowFailure -and ($result.ExitCode -ne 0 -or $result.TimedOut)) { throw ('Owned Docker command failed at evidence index ' + $index + '.') }
    return $result
}
<#
.SYNOPSIS
Persists the outer driver's exact ownership ledger before any container can start.
#>
function Save-ProofLedger {
    Write-ProofJson -Path $ledgerPath -Value ([ordered]@{ schemaVersion = 1; jobId = $jobId; policyHash = $policyHash; probeSourceHash = $probeSourceHash; updatedAt = [DateTimeOffset]::UtcNow; resources = $resources.ToArray(); unresolvedCreations = $unresolvedCreations.ToArray() })
}
<#
.SYNOPSIS
Reads one exact ID; names never replace container or network identity.
#>
function Get-ProofResource {
    param($Resource, [switch]$Cleanup)
    $taskLabels = '{"d9.phase4e.job":{{json (index .Config.Labels "d9.phase4e.job")}},"d9.phase4e.policy":{{json (index .Config.Labels "d9.phase4e.policy")}}}'
    if ($Resource.Kind -eq 'container') {
        $format = '{"Id":{{json .Id}},"Image":{{json .Image}},"Config":{"User":{{json .Config.User}},"Labels":' + $taskLabels + ',"EnvNames":[{{range $i,$v := .Config.Env}}{{if $i}},{{end}}{{json (index (split $v "=") 0)}}{{end}}]},"HostConfig":{"Init":{{json .HostConfig.Init}},"ReadonlyRootfs":{{json .HostConfig.ReadonlyRootfs}},"Privileged":{{json .HostConfig.Privileged}},"PidMode":{{json .HostConfig.PidMode}},"NetworkMode":{{json .HostConfig.NetworkMode}},"CgroupnsMode":{{json .HostConfig.CgroupnsMode}},"IpcMode":{{json .HostConfig.IpcMode}},"Memory":{{json .HostConfig.Memory}},"MemorySwap":{{json .HostConfig.MemorySwap}},"NanoCpus":{{json .HostConfig.NanoCpus}},"PidsLimit":{{json .HostConfig.PidsLimit}},"CapDrop":{{json .HostConfig.CapDrop}},"CapAdd":{{json .HostConfig.CapAdd}},"Devices":{{json .HostConfig.Devices}},"SecurityOpt":{{json .HostConfig.SecurityOpt}},"LogConfig":{{json .HostConfig.LogConfig}},"Tmpfs":{{json .HostConfig.Tmpfs}}},"Mounts":{{json .Mounts}},"State":{"Running":{{json .State.Running}},"Status":{{json .State.Status}},"ExitCode":{{json .State.ExitCode}},"OOMKilled":{{json .State.OOMKilled}}},"NetworkSettings":{"Networks":{{json .NetworkSettings.Networks}}}}'
    } else {
        $labels = '{"d9.phase4e.job":{{json (index .Labels "d9.phase4e.job")}},"d9.phase4e.policy":{{json (index .Labels "d9.phase4e.policy")}}}'
        $format = if ($Resource.Kind -eq 'volume') { '{"Name":{{json .Name}},"Labels":' + $labels + '}' } else { '{"Id":{{json .Id}},"Internal":{{json .Internal}},"Labels":' + $labels + '}' }
    }
    $result = Invoke-ProofDocker -Arguments @($Resource.Kind, 'inspect', '--format', $format, $Resource.Id) -AllowFailure -Cleanup:$Cleanup -Milliseconds $cleanupMilliseconds
    if ($result.ExitCode -ne 0 -or $result.TimedOut -or $result.StdoutTruncated) { return $null }
    return $result.Stdout | ConvertFrom-Json -Depth 32
}
<#
.SYNOPSIS
Fails closed on stale ownership before stop, start or removal.
#>
function Assert-ProofResource {
    param($Resource, [switch]$Cleanup)
    $observed = Get-ProofResource $Resource -Cleanup:$Cleanup
    if (-not (Test-ResourceIdentity $Resource $observed)) { throw 'Exact resource identity, labels, image or policy do not match; mutation refused.' }
    return $observed
}
<#
.SYNOPSIS
Creates a generated volume or internal network, retaining its exact returned identity.
#>
function New-ProofResource {
    param([ValidateSet('volume','network')][string]$Kind, [string]$Suffix)
    if ($resources.Count -ge 32) { throw 'Owned resource-count bound reached.' }
    $name = 'd9-4e-' + $jobId + '-' + $Suffix
    $arguments = @($Kind, 'create', '--label', ($jobLabel + '=' + $jobId), '--label', ($policyLabel + '=' + $policyHash))
    if ($Kind -eq 'network') { $arguments += @('--internal') }
    $result = $null
    $creationError = $null
    try { $result = Invoke-ProofDocker -Arguments ($arguments + @($name)) -AllowFailure } catch { $creationError = $_ }
    $id = if ($Kind -eq 'volume') { $name } elseif ($null -ne $result) { $result.Stdout.Trim() } else { '' }
    if ($Kind -eq 'network' -and $id -cnotmatch '^[a-f0-9]{64}$') {
        $unresolvedCreations.Add([ordered]@{ kind = $Kind; jobId = $jobId; policyHash = $policyHash; reason = 'Creation acknowledgement lacked an exact network ID; no name-based cleanup attempted.' })
        Save-ProofLedger
        throw 'Network creation outcome is unresolved; exact-ID cleanup could not be authorized.'
    }
    $resource = [pscustomobject]@{ Kind = $Kind; Id = $id; JobId = $jobId; PolicyHash = $policyHash; ImageId = ''; Removed = $false }
    $resources.Add($resource)
    Save-ProofLedger
    [void](Assert-ProofResource $resource)
    if ($null -ne $creationError -or $null -eq $result -or $result.ExitCode -ne 0 -or $result.TimedOut -or $result.Stdout.Trim() -cne $id) { throw 'Owned resource was registered for cleanup after an unsuccessful creation acknowledgement.' }
    return $resource
}
<#
.SYNOPSIS
Constructs the fixed negative profile; positive controls change only explicit fixture boundaries.
#>
function Get-ContainerArguments {
    param([string]$ImageId, [string]$Mode, [string]$Network = 'none', [switch]$RootUser, [switch]$WritableRoot, [switch]$WritableInput, [switch]$Outside, [string]$EndpointIp = '', [switch]$Endpoint)
    $arguments = @('create', '--pull=never', '--init', '--label', ($jobLabel + '=' + $jobId), '--label', ($policyLabel + '=' + $policyHash), '--user', $(if ($RootUser) { '0:0' } else { '65532:65532' }), '--cap-drop', 'ALL', '--security-opt', 'no-new-privileges:true', '--network', $Network, '--cgroupns', 'private', '--ipc', 'none', '--memory', '128m', '--memory-swap', '128m', '--cpus', '0.5', '--pids-limit', '64', '--ulimit', 'nofile=128:128', '--log-driver', 'local', '--log-opt', 'max-size=64k', '--log-opt', 'max-file=1', '--log-opt', 'compress=false', '--tmpfs', '/tmp:rw,nosuid,nodev,noexec,size=16m,mode=1777', '--tmpfs', '/output:rw,nosuid,nodev,noexec,size=8m,mode=1777')
    if (-not $WritableRoot) { $arguments += '--read-only' }
    if ($RootUser -and $Mode -eq 'init') { $arguments += @('--cap-add', 'CHOWN') }
    $arguments += @('--env', ('D9_PROBE_JOB_ID=' + $jobId), '--env', ('D9_PROBE_NONCE=' + $nonce))
    if ($EndpointIp) { $arguments += @('--env', ('D9_PROBE_ENDPOINT_IP=' + $EndpointIp), '--env', 'D9_PROBE_ENDPOINT_PORT=8080') }
    $inputMount = 'type=volume,src=' + $script:inputVolume.Id + ',dst=/input'
    if (-not $WritableInput) { $inputMount += ',readonly' }
    $arguments += @('--mount', $inputMount)
    if ($Outside) {
        $outsideMount = 'type=volume,src=' + $script:outsideVolume.Id + ',dst=/outside'
        if (-not $RootUser) { $outsideMount += ',readonly' }
        $arguments += @('--mount', $outsideMount)
    }
    if ($Endpoint) { $arguments += @('--entrypoint', '/usr/sbin/nginx', $ImageId, '-c', '/input/nginx.conf', '-g', 'daemon off;') }
    else { $arguments += @($ImageId, $Mode) }
    return ,$arguments
}
<#
.SYNOPSIS
Creates a stopped owned container and saves its exact ID before execution.
#>
function New-ProofContainer {
    param([string[]]$Arguments, [string]$ImageId)
    if ($resources.Count -ge 32) { throw 'Owned resource-count bound reached.' }
    $cidPath = Join-Path $fixtureRoot ('container-' + [Guid]::NewGuid().ToString('N') + '.cid')
    $withCid = @($Arguments[0], '--cidfile', $cidPath) + $Arguments[1..($Arguments.Length - 1)]
    $result = $null
    $creationError = $null
    try { $result = Invoke-ProofDocker -Arguments $withCid -AllowFailure } catch { $creationError = $_ }
    $cid = ''
    if (Test-Path -LiteralPath $cidPath -PathType Leaf) {
        Assert-UnlinkedPath $cidPath
        if ((Get-Item -LiteralPath $cidPath).Length -le 128) { $cid = [IO.File]::ReadAllText($cidPath).Trim() }
    }
    $returned = if ($null -ne $result) { $result.Stdout.Trim() } else { '' }
    $id = if ($cid -cmatch '^[a-f0-9]{64}$') { $cid } elseif ($returned -cmatch '^[a-f0-9]{64}$') { $returned } else { '' }
    if (-not $id) {
        $unresolvedCreations.Add([ordered]@{ kind = 'container'; jobId = $jobId; policyHash = $policyHash; reason = 'Stopped creation acknowledgement and owned CID file lacked an exact ID; no name lookup or mutation attempted.' })
        Save-ProofLedger
        throw 'Stopped container creation outcome is unresolved; no worker was intentionally started.'
    }
    $resource = [pscustomobject]@{ Kind = 'container'; Id = $id; JobId = $jobId; PolicyHash = $policyHash; ImageId = $ImageId; Removed = $false }
    $resources.Add($resource)
    Save-ProofLedger
    [void](Assert-ProofResource $resource)
    if ($null -ne $creationError -or $null -eq $result -or $result.ExitCode -ne 0 -or $result.TimedOut -or $returned -cne $id -or $cid -cne $id) { throw 'Stopped container ID was registered for cleanup after an unsuccessful creation acknowledgement.' }
    return $resource
}
<#
.SYNOPSIS
Rejects unrecognized probe output rather than trusting a successful process exit alone.
#>
function ConvertFrom-ProbeOutput {
    param([string]$Text, [string]$Mode)
    $lines = @($Text -split '\r?\n' | Where-Object { $_.StartsWith('D9_PROBE_JSON:') })
    if ($lines.Count -ne 1) { throw 'Probe did not return exactly one bounded protocol result.' }
    $value = $lines[0].Substring('D9_PROBE_JSON:'.Length) | ConvertFrom-Json -Depth 16
    if ($value.mode -cne $Mode -or $value.ok -isnot [bool]) { throw 'Probe mode or success type does not match the owned request.' }
    return $value
}
<#
.SYNOPSIS
Runs one fixed probe to completion and validates daemon terminal status.
#>
function Invoke-ProbeCase {
    param([string]$Mode, [string]$Network = 'none', [switch]$RootUser, [switch]$WritableRoot, [switch]$WritableInput, [switch]$Outside, [string]$EndpointIp = '')
    $arguments = Get-ContainerArguments -ImageId $probeImageId -Mode $Mode -Network $Network -RootUser:$RootUser -WritableRoot:$WritableRoot -WritableInput:$WritableInput -Outside:$Outside -EndpointIp $EndpointIp
    $resource = New-ProofContainer -Arguments $arguments -ImageId $probeImageId
    [void](Assert-ProofResource $resource)
    $result = Invoke-ProofDocker -Arguments @('start', '--attach', $resource.Id)
    $state = Assert-ProofResource $resource
    if ($state.State.Running -or $state.State.ExitCode -ne 0 -or $state.State.OOMKilled) { throw ('Probe did not terminate cleanly: ' + $Mode) }
    $protocol = ConvertFrom-ProbeOutput $result.Stdout $Mode
    return [pscustomobject]@{ Resource = $resource; Result = $result; Protocol = $protocol }
}

<#
.SYNOPSIS
Reads only fixed loopback app health and capability fields, refusing redirects and external authorities.
#>
function Get-AppProofSnapshot {
    $uri = [Uri]$AppBaseUri
    if (-not $uri.IsAbsoluteUri -or $uri.Scheme -cne 'http' -or $uri.Host -notin @('127.0.0.1', '[::1]', '::1') -or $uri.UserInfo -or $uri.Query -or $uri.Fragment -or $uri.AbsolutePath -ne '/') { throw 'AppBaseUri must be a plain HTTP numeric-loopback origin.' }
    $origin = $uri.GetLeftPart([UriPartial]::Authority)
    $health = Invoke-WebRequest -Uri ($origin + '/api/health') -TimeoutSec 5 -MaximumRedirection 0 -SkipHttpErrorCheck
    $runtime = Invoke-WebRequest -Uri ($origin + '/api/agents/runtime') -TimeoutSec 5 -MaximumRedirection 0 -SkipHttpErrorCheck
    if ($health.StatusCode -ne 200 -or $runtime.StatusCode -ne 200) { throw 'The existing management app did not return healthy loopback responses.' }
    $h = $health.Content | ConvertFrom-Json
    $r = $runtime.Content | ConvertFrom-Json
    if ($h.status -cne 'ok' -or $h.service -cne 'd9 Flow' -or $r.dryRunAvailable -or $r.analysisAvailable -or $r.liveExecutionAvailable -or $r.implementationAvailable) { throw 'The management app is unhealthy or has unsupported execution enabled.' }
    return [ordered]@{ status = $h.status; service = $h.service; platform = $r.platform; dryRunAvailable = $r.dryRunAvailable; analysisAvailable = $r.analysisAvailable; liveExecutionAvailable = $r.liveExecutionAvailable; implementationAvailable = $r.implementationAvailable }
}
<#
.SYNOPSIS
Stops only the exact owned container and confirms daemon terminal state within a bounded cleanup window.
#>
function Stop-ProofContainer {
    param($Resource)
    $previousCleanup = $script:cleanupCaseDeadline
    $stopDeadline = [DateTimeOffset]::UtcNow.AddMilliseconds($cleanupMilliseconds)
    if ($null -ne $previousCleanup -and $previousCleanup -lt $stopDeadline) { $stopDeadline = $previousCleanup }
    $script:cleanupCaseDeadline = $stopDeadline
    try {
    $state = Assert-ProofResource $Resource -Cleanup
    if ($state.State.Running) {
        $remaining = [Math]::Max(1, [int]($stopDeadline - [DateTimeOffset]::UtcNow).TotalMilliseconds)
        $stop = Invoke-ProofDocker -Arguments @('stop', '--time', '1', $Resource.Id) -AllowFailure -Cleanup -Milliseconds $remaining
        if ($stop.ExitCode -ne 0 -or $stop.TimedOut) {
            [void](Assert-ProofResource $Resource -Cleanup)
            $remaining = [Math]::Max(1, [int]($stopDeadline - [DateTimeOffset]::UtcNow).TotalMilliseconds)
            [void](Invoke-ProofDocker -Arguments @('kill', '--signal', 'KILL', $Resource.Id) -Cleanup -Milliseconds $remaining)
        }
    }
    $state = Assert-ProofResource $Resource -Cleanup
    if ($state.State.Running -or [DateTimeOffset]::UtcNow -gt $stopDeadline) { throw 'Owned container did not reach terminal state within its cleanup deadline.' }
    return $state
    } finally { $script:cleanupCaseDeadline = $previousCleanup }
}
<#
.SYNOPSIS
Removes only ledger-owned exact IDs after revalidating labels, policy and image.
#>
function Remove-ProofResources {
    $ordered = @($resources.ToArray())
    [Array]::Reverse($ordered)
    foreach ($resource in $ordered) {
        if ($resource.Removed) { continue }
        try {
            $script:cleanupCaseDeadline = [DateTimeOffset]::UtcNow.AddMilliseconds($cleanupMilliseconds)
            [void](Assert-ProofResource $resource -Cleanup)
            if ($resource.Kind -eq 'container') { [void](Stop-ProofContainer $resource) }
            [void](Assert-ProofResource $resource -Cleanup)
            [void](Invoke-ProofDocker -Arguments @($resource.Kind, 'rm', $resource.Id) -Cleanup -Milliseconds $cleanupMilliseconds)
            $resource.Removed = $true
            Save-ProofLedger
        } catch { $cleanupFailures.Add($resource.Kind + ':' + $resource.Id + ': cleanup refused or failed; inspect bounded command evidence.') } finally { $script:cleanupCaseDeadline = $null }
    }
}
<#
.SYNOPSIS
Inspects the fixed negative profile without exposing unrelated host or container configuration.
#>
function Assert-NegativeProfile {
    param($Resource)
    $state = Assert-ProofResource $Resource
    $hostConfig = $state.HostConfig
    if ($state.Config.User -cne '65532:65532' -or $hostConfig.Init -ne $true -or -not $hostConfig.ReadonlyRootfs -or $hostConfig.Privileged -or $hostConfig.PidMode -or $hostConfig.NetworkMode -cne 'none' -or $hostConfig.CgroupnsMode -cne 'private' -or $hostConfig.IpcMode -cne 'none' -or $hostConfig.Memory -ne 134217728 -or $hostConfig.NanoCpus -ne 500000000 -or $hostConfig.PidsLimit -ne 64 -or @($hostConfig.CapDrop).Count -ne 1 -or $hostConfig.CapDrop[0] -cne 'ALL' -or @($hostConfig.CapAdd | Where-Object { $null -ne $_ }).Count -ne 0 -or @($hostConfig.Devices | Where-Object { $null -ne $_ }).Count -ne 0) { throw 'Daemon inspection does not match the fixed negative-worker profile.' }
    if (-not (@($hostConfig.SecurityOpt) | Where-Object { $_ -match '^no-new-privileges(?:[:=]true)?$' }) -or $hostConfig.LogConfig.Type -cne 'local' -or $hostConfig.LogConfig.Config.'max-size' -cne '64k' -or $hostConfig.LogConfig.Config.'max-file' -cne '1' -or $hostConfig.LogConfig.Config.compress -cne 'false') { throw 'Privilege or bounded daemon-log settings did not match the fixed profile.' }
    if (@($state.Mounts | Where-Object { $_.Type -eq 'volume' }).Count -ne 1) { throw 'Negative worker volume count differs from the fixed profile.' }
    foreach ($mount in $state.Mounts) {
        if ($mount.Type -eq 'volume' -and $mount.Name -ceq $script:inputVolume.Id -and $mount.Destination -ceq '/input' -and -not $mount.RW) { continue }
        if ($mount.Type -eq 'tmpfs' -and $mount.Destination -in @('/tmp', '/output')) { continue }
        throw 'Negative worker unexpectedly exposes a host path or extra writable volume.'
    }
    if (@($hostConfig.Tmpfs.PSObject.Properties).Count -ne 2 -or $hostConfig.Tmpfs.'/tmp' -cne 'rw,nosuid,nodev,noexec,size=16m,mode=1777' -or $hostConfig.Tmpfs.'/output' -cne 'rw,nosuid,nodev,noexec,size=8m,mode=1777') { throw 'Private temporary filesystem profile does not match.' }
    $names = @($state.Config.EnvNames)
    $allowed = @('PATH', 'HOME', 'LANG', 'LC_ALL', 'D9_PROBE_JOB_ID', 'D9_PROBE_NONCE', 'D9_PROBE_ENDPOINT_IP', 'D9_PROBE_ENDPOINT_PORT')
    if (@($names | Where-Object { $_ -notin $allowed }).Count -ne 0 -or @($names | Sort-Object -Unique).Count -ne $names.Count) { throw 'Worker image or request introduced a non-allowlisted or duplicate environment name.' }
    return [ordered]@{ user = $state.Config.User; init = $hostConfig.Init; readonlyRoot = $hostConfig.ReadonlyRootfs; network = $hostConfig.NetworkMode; pidMode = $hostConfig.PidMode; cgroupNamespace = $hostConfig.CgroupnsMode; ipc = $hostConfig.IpcMode; memory = $hostConfig.Memory; memorySwap = $hostConfig.MemorySwap; nanoCpus = $hostConfig.NanoCpus; pids = $hostConfig.PidsLimit; logDriver = $hostConfig.LogConfig.Type; logOptions = $hostConfig.LogConfig.Config; environmentNames = $names; mounts = @('/input:readonly-owned-volume') }
}
<#
.SYNOPSIS
Requires explicit boolean assertions from the fixed canary rather than a lone success flag.
#>
function Assert-ProbeBooleans {
    param($Protocol, [string[]]$Names)
    if ($Protocol.ok -ne $true) { throw ('Fixed probe reported failure: ' + $Protocol.mode) }
    foreach ($name in $Names) { if ($Protocol.checks.$name -isnot [bool] -or $Protocol.checks.$name -ne $true) { throw ('Probe assertion missing or false: ' + $Protocol.mode + '/' + $name) } }
}
<#
.SYNOPSIS
Reads bounded daemon heartbeat logs and requires all three owned roles to progress.
#>
function Get-ProofHeartbeats {
    param($Resource)
    $logs = Invoke-ProofDocker -Arguments @('logs', '--tail', '120', $Resource.Id)
    $roles = @{}
    foreach ($line in $logs.Stdout -split '\r?\n') {
        if ($line -cmatch '^D9_HEARTBEAT:(root|child|grandchild):([0-9]+):([0-9]+):([0-9]+)$') {
            $role = $Matches[1]
            $counter = [int]$Matches[2]
            if (-not $roles.ContainsKey($role) -or $counter -gt $roles[$role].counter) { $roles[$role] = @{ counter = $counter; pid = [int]$Matches[3]; pgid = [int]$Matches[4] } }
        }
    }
    return [pscustomobject]@{ Roles = $roles; Hash = Get-ProofHash ($logs.Stdout + $logs.Stderr); Stdout = $logs.Stdout; Stderr = $logs.Stderr }
}
<#
.SYNOPSIS
Waits finitely for root, child and separate-group grandchild activity before testing cancellation.
#>
function Wait-ProofHeartbeats {
    param($Resource)
    for ($poll = 0; $poll -lt 10; $poll++) {
        $state = Assert-ProofResource $Resource
        if (-not $state.State.Running) { throw 'Heartbeat fixture exited before containment could be checked.' }
        $snapshot = Get-ProofHeartbeats $Resource
        $ready = $true
        foreach ($role in @('root', 'child', 'grandchild')) { if (-not $snapshot.Roles.ContainsKey($role) -or $snapshot.Roles[$role].counter -lt 2) { $ready = $false } }
        if ($ready) {
            if ($snapshot.Roles.child.pgid -eq $snapshot.Roles.grandchild.pgid) { throw 'Grandchild was not in a separate process group.' }
            return $snapshot
        }
        Start-Sleep -Milliseconds 500
    }
    throw 'All three heartbeat roles did not progress within the fixed polling bound.'
}
<#
.SYNOPSIS
Tests refusal of stale ownership without issuing a stop or remove to the daemon.
#>
function Test-StaleProofIdentity {
    param($Resource)
    foreach ($field in @('JobId', 'PolicyHash', 'ImageId', 'Id')) {
        $forged = [pscustomobject]@{ Kind = $Resource.Kind; Id = $Resource.Id; JobId = $Resource.JobId; PolicyHash = $Resource.PolicyHash; ImageId = $Resource.ImageId; Removed = $false }
        $forged.$field = if ($field -eq 'ImageId') { 'sha256:' + ('0' * 64) } elseif ($field -eq 'Id') { '0' * 64 } else { 'stale-' + $forged.$field }
        $refused = $false
        try { [void](Assert-ProofResource $forged) } catch { $refused = $true }
        if (-not $refused) { throw ('Stale resource authority accepted: ' + $field) }
        if (-not (Assert-ProofResource $Resource).State.Running) { throw 'Identity-refusal test stopped the valid fixture.' }
    }
    Add-ProofCheck 'stale-identity-refusal' 'verified' 'Wrong job label, policy, image and exact ID refused; valid owned heartbeat container remained running.'
}
<#
.SYNOPSIS
Proves container cleanup independently of the lifetime of an owned Docker CLI launcher.
#>
function Invoke-LifecycleProof {
    param([switch]$CrashLauncher)
    $script:caseDeadline = [DateTimeOffset]::UtcNow.AddMilliseconds($caseMilliseconds)
    $resource = $null
    $launcher = $null
    $launcherStarted = $false
    try {
        $resource = New-ProofContainer -Arguments (Get-ContainerArguments -ImageId $probeImageId -Mode 'heartbeat') -ImageId $probeImageId
        [void](Assert-NegativeProfile $resource)
        if ($CrashLauncher) {
            $launcher = [Diagnostics.Process]::new()
            $launcher.StartInfo.FileName = $dockerPath
            $launcher.StartInfo.WorkingDirectory = $fixtureRoot
            $launcher.StartInfo.UseShellExecute = $false
            $launcher.StartInfo.CreateNoWindow = $true
            $launcher.StartInfo.RedirectStandardInput = $true
            $launcher.StartInfo.RedirectStandardOutput = $true
            $launcher.StartInfo.RedirectStandardError = $true
            foreach ($name in @('DOCKER_CONTEXT','DOCKER_HOST','DOCKER_CONFIG','DOCKER_TLS_VERIFY','DOCKER_CERT_PATH')) { [void]$launcher.StartInfo.Environment.Remove($name) }
            foreach ($argument in @('--config', $dockerClientConfig, '--host', $dockerHost, 'start', '--attach', $resource.Id)) { $launcher.StartInfo.ArgumentList.Add($argument) }
            $launcherStarted = $launcher.Start()
            if (-not $launcherStarted) { throw 'Owned nested Docker launcher did not start.' }
            $launcher.StandardInput.Close()
            $launchOut = [D9WorkerProofStreams]::DrainAsync($launcher.StandardOutput.BaseStream, $streamLimit)
            $launchErr = [D9WorkerProofStreams]::DrainAsync($launcher.StandardError.BaseStream, $streamLimit)
        } else { [void](Invoke-ProofDocker -Arguments @('start', $resource.Id)) }
        $before = Wait-ProofHeartbeats $resource
        if (-not $CrashLauncher) { Test-StaleProofIdentity $resource }
        if ($CrashLauncher) {
            if ($launcher.HasExited) { throw 'Nested launcher exited before the controlled crash.' }
            $launcher.Kill($true)
            if (-not $launcher.WaitForExit($cleanupMilliseconds)) { throw 'Owned nested launcher did not stop.' }
            if (-not [Threading.Tasks.Task]::WaitAll([Threading.Tasks.Task[]]@($launchOut, $launchErr), $cleanupMilliseconds)) { throw 'Owned launcher pipe cleanup timed out.' }
            $observed = Assert-ProofResource $resource
            if (-not $observed.State.Running) { throw 'Daemon job did not survive the launcher-only termination; recovery proof was inconclusive.' }
            $ledger = Get-Content -LiteralPath $ledgerPath -Raw | ConvertFrom-Json -Depth 24
            $saved = @($ledger.resources | Where-Object { $_.Id -ceq $resource.Id })
            if ($ledger.jobId -cne $jobId -or $ledger.policyHash -cne $policyHash -or $saved.Count -ne 1 -or -not (Test-ResourceIdentity $saved[0] $observed)) { throw 'Durable ledger did not preserve exact recovery authority.' }
        }
        $terminal = Stop-ProofContainer $resource
        $after = Get-ProofHeartbeats $resource
        Start-Sleep -Milliseconds 750
        $stable = Get-ProofHeartbeats $resource
        if ($terminal.State.Running -or $after.Hash -cne $stable.Hash) { throw 'Owned heartbeat output continued after daemon terminal state.' }
        Add-ProofCheck $(if ($CrashLauncher) { 'launcher-crash-recovery' } else { 'container-cancellation' }) 'verified' ([ordered]@{ before = $before.Roles; terminalStatus = $terminal.State.Status; logsStableAfterTerminal = $true; launcherOnlyCrash = [bool]$CrashLauncher; unattendedControllerDeathProven = $false })
    } finally {
        if ($launcherStarted -and -not $launcher.HasExited) { $launcher.Kill($true); [void]$launcher.WaitForExit($cleanupMilliseconds) }
        if ($launcher) { $launcher.Dispose() }
        if ($resource) { [void](Stop-ProofContainer $resource) }
        $script:caseDeadline = $null
    }
}
<#
.SYNOPSIS
Exercises byte bounds, real owned-process deadlines, links and fail-closed result aggregation without Docker.
#>
function Invoke-HostSelfTests {
    $selfChecks = [Collections.Generic.List[string]]::new()
    if ((Get-ProofExitCode $false $true $false) -ne 2 -or (Get-ProofExitCode $true $false $false) -ne 1 -or (Get-ProofExitCode $false $false $true) -ne 1 -or (Get-ProofExitCode $false $false $false) -ne 0) { throw 'Partial or failed proof aggregation became successful.' }
    $selfChecks.Add('PASS: partial=2, assertion/cleanup failure=1, scoped success=0; no real-execution flag is granted.')
    $script:policyHash = 'a' * 64
    $resource = [pscustomobject]@{ Kind = 'container'; Id = 'b' * 64; JobId = $jobId; PolicyHash = $policyHash; ImageId = 'sha256:' + ('c' * 64) }
    $observed = [pscustomobject]@{ Id = $resource.Id; Image = $resource.ImageId; Config = [pscustomobject]@{ Labels = [pscustomobject]@{ $jobLabel = $jobId; $policyLabel = $policyHash } } }
    if (-not (Test-ResourceIdentity $resource $observed)) { throw 'Valid identity control was rejected.' }
    foreach ($field in @('Id', 'JobId', 'PolicyHash', 'ImageId')) {
        $old = $resource.$field
        $resource.$field = 'wrong'
        if (Test-ResourceIdentity $resource $observed) { throw 'Forged identity was accepted.' }
        $resource.$field = $old
    }
    $selfChecks.Add('PASS: exact ID/job/policy/image positive control accepted and each altered identity refused.')
    $pwsh = Join-Path $PSHOME $(if ($IsWindows) { 'pwsh.exe' } else { 'pwsh' })
    $flood = '[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false); [Console]::Out.Write(([string][char]0x20ac) * 40000); [Console]::Error.Write("e" * 100000)'
    $encoded = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($flood))
    $output = Invoke-BoundedProcess $pwsh @('-NoLogo', '-NoProfile', '-NonInteractive', '-EncodedCommand', $encoded) 10000
    if ($output.ExitCode -ne 0 -or $output.TimedOut -or $output.StdoutBytes -ne 120000 -or $output.StderrBytes -ne 100000 -or $output.StdoutRaw.Length -ne $streamLimit -or $output.StderrRaw.Length -ne $streamLimit -or -not $output.StdoutTruncated -or -not $output.StderrTruncated -or [Text.Encoding]::UTF8.GetByteCount($output.Stdout) -gt $streamLimit) { throw ('Real multibyte stream check failed: ' + (@{ exit=$output.ExitCode; timeout=$output.TimedOut; outBytes=$output.StdoutBytes; errBytes=$output.StderrBytes; outRetained=$output.StdoutRaw.Length; errRetained=$output.StderrRaw.Length; decodedBytes=[Text.Encoding]::UTF8.GetByteCount($output.Stdout); stderr=$output.Stderr } | ConvertTo-Json -Compress)) }
    $selfChecks.Add('PASS: real child drained UTF8 stdout120000bytes/stderr100000bytes; retained65536rawbytes/stream with truncation.')
    $pause = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes('Start-Sleep -Seconds 20'))
    $timed = Invoke-BoundedProcess $pwsh @('-NoLogo', '-NoProfile', '-NonInteractive', '-EncodedCommand', $pause) 250
    if (-not $timed.TimedOut -or $timed.Milliseconds -gt 5500) { throw 'Real owned child did not obey its deadline and cleanup bound.' }
    $selfChecks.Add('PASS: owned sleeping child hit250ms deadline and exited within cleanup bound.')
    $savedDockerPath = $script:dockerPath
    $savedOperationDeadline = $script:deadline
    $savedFinalDeadline = $script:finalDeadline
    $savedCaseDeadline = $script:caseDeadline
    $savedNormalCount = $script:normalCommandCount
    $marker = Join-Path $fixtureRoot 'deadline-marker.txt'
    $markerCommand = '[IO.File]::WriteAllText(''' + $marker.Replace("'", "''") + ''',''owned-self-test'')'
    $markerEncoded = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($markerCommand))
    $markerArguments = @('-NoLogo', '-NoProfile', '-NonInteractive', '-EncodedCommand', $markerEncoded)
    try {
        $script:dockerPath = $pwsh
        $script:caseDeadline = [DateTimeOffset]::UtcNow.AddSeconds(-1)
        $refused = $false
        try { [void](Invoke-ProofDocker -Arguments $markerArguments) } catch { $refused = $true }
        if (-not $refused -or (Test-Path -LiteralPath $marker)) { throw 'Expired case launched an owned child.' }
        $script:caseDeadline = $null
        $script:finalDeadline = [DateTimeOffset]::UtcNow.AddSeconds(-1)
        $refused = $false
        try { [void](Invoke-ProofDocker -Arguments $markerArguments -Cleanup) } catch { $refused = $true }
        if (-not $refused -or (Test-Path -LiteralPath $marker)) { throw 'Expired final cleanup budget launched an owned child.' }
        $script:finalDeadline = $savedFinalDeadline
        $script:normalCommandCount = $maximumCommands
        $refused = $false
        try { [void](Invoke-ProofDocker -Arguments $markerArguments) } catch { $refused = $true }
        if (-not $refused -or (Test-Path -LiteralPath $marker)) { throw 'Exhausted normal command budget launched a child.' }
        [void](Invoke-ProofDocker -Arguments $markerArguments -Cleanup -Milliseconds 10000)
        if (-not (Test-Path -LiteralPath $marker)) { throw 'Exhausted normal budget incorrectly blocked reserved cleanup dispatch.' }
        $selfChecks.Add('PASS: expired case/final budgets launch no child; exhausted normal count still permits separately bounded cleanup dispatch.')
    } finally {
        $script:dockerPath = $savedDockerPath
        $script:deadline = $savedOperationDeadline
        $script:finalDeadline = $savedFinalDeadline
        $script:caseDeadline = $savedCaseDeadline
        $script:normalCommandCount = $savedNormalCount
    }
    $linkTarget = Join-Path $fixtureRoot 'link-target'
    $linkPath = Join-Path $fixtureRoot 'linked-output'
    [void][IO.Directory]::CreateDirectory($linkTarget)
    try {
        if ($IsWindows) { [void](New-Item -ItemType Junction -Path $linkPath -Target $linkTarget) }
        else { [void](New-Item -ItemType SymbolicLink -Path $linkPath -Target $linkTarget) }
        $refused = $false
        try { Assert-UnlinkedPath (Join-Path $linkPath 'report.json') } catch { $refused = $true }
        if (-not $refused) { throw 'Linked output ancestor was accepted.' }
        $selfChecks.Add('PASS: actual generated reparse/symlink ancestor refused before evidence writes.')
        if ([IO.File]::ReadAllText((Join-Path $dockerClientConfig 'config.json')) -cne '{}') { throw 'Self-test Docker client config is not a generated empty document.' }
        $safeTemplate = (Get-Command Get-ProofResource).Definition
        if ($safeTemplate -notmatch 'EnvNames' -or $safeTemplate -match '\{\{json \.Config\.Env\}\}') { throw 'Inspect projection could retain environment values.' }
        $selfChecks.Add('PASS: generated Docker config has no proxy/auth settings; inspection projects environment names, never Config.Env values.')
    } finally { if (Test-Path -LiteralPath $linkPath) { Remove-Item -LiteralPath $linkPath -Force } }
    Write-ProofJson -Path $reportPath -Value ([ordered]@{ schemaVersion = 1; scope = 'host-harness-self-test'; jobId = $jobId; checks = $selfChecks.ToArray(); containerBoundaryChecks = $false; completeResourceBudgetVerified = $false; codexConfigurationIsolationVerified = $false; providerVerified = $false; safeForUnattendedExecution = $false; realExecutionEnabled = $false; verdict = 'verified-host-self-tests' })
    $selfChecks.ToArray() | ForEach-Object { Write-Output $_ }
}

try {
    $RepositoryRoot = [IO.Path]::GetFullPath($RepositoryRoot)
    Initialize-ProofOutput
    if ($SelfTest) { Invoke-HostSelfTests; Write-Output ('Evidence: ' + $reportPath); exit 0 }
    $beforeApp = Get-AppProofSnapshot
    $dockerCommand = Get-Command $(if ($IsWindows) { 'docker.exe' } else { 'docker' }) -CommandType Application -ErrorAction Stop
    $dockerPath = $dockerCommand.Source
    if (-not $SkipBuild) {
        $dockerFile = [IO.FileInfo]::new($dockerPath)
        $resolvedDocker = $dockerFile.ResolveLinkTarget($true)
        if ($null -ne $resolvedDocker) { $dockerFile = [IO.FileInfo]::new($resolvedDocker.FullName) }
        $pluginDirectory = Join-Path $dockerFile.Directory.Parent.FullName 'docker-cli-plugins'
        $pluginExecutable = Join-Path $pluginDirectory $(if ($IsWindows) { 'docker-buildx.exe' } else { 'docker-buildx' })
        if (Test-Path -LiteralPath $pluginExecutable -PathType Leaf) {
            Assert-UnlinkedPath $pluginDirectory
            Write-ProofJson -Path (Join-Path $dockerClientConfig 'config.json') -Value ([ordered]@{ cliPluginsExtraDirs = @($pluginDirectory) }) -Maximum 4096
        }
    }
    $context = Join-Path $RepositoryRoot 'docker/worker-probe'
    Assert-UnlinkedPath $context
    $sourceManifest = ''
    foreach ($name in @('Dockerfile', 'probe.sh', '.dockerignore')) {
        $path = Join-Path $context $name
        Assert-UnlinkedPath $path
        if (-not (Test-Path -LiteralPath $path -PathType Leaf) -or (Get-Item -LiteralPath $path).Length -gt 131072) { throw [NotSupportedException]::new('The reviewed bounded probe build context is unavailable.') }
        $sourceManifest += $name + ':' + (Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash.ToLowerInvariant() + [char]10
    }
    $probeSourceHash = Get-ProofHash $sourceManifest
    $policyHash = Get-ProofHash ('phase4e-v1' + [char]10 + $probeSourceHash + [char]10 + (Get-FileHash -LiteralPath $PSCommandPath -Algorithm SHA256).Hash.ToLowerInvariant() + [char]10 + 'uid65532;ro;netnone;cap0;nnp;ram128m;total128m;cpu.5;pids64;nofile128;tmp16m;out8m;logs64k')
    Save-ProofLedger
    $infoTemplate = '{"os":{{json .OSType}},"arch":{{json .Architecture}},"cgroupVersion":{{json .CgroupVersion}},"cgroupDriver":{{json .CgroupDriver}},"memory":{{json .MemoryLimit}},"swap":{{json .SwapLimit}},"pids":{{json .PidsLimit}},"logDrivers":{{json .Plugins.Log}}}'
    $engine = (Invoke-ProofDocker -Arguments @('info', '--format', $infoTemplate)).Stdout | ConvertFrom-Json
    if ($engine.os -cne 'linux' -or $engine.arch -notin @('x86_64', 'amd64') -or $engine.cgroupVersion -cne '2' -or -not $engine.memory -or -not $engine.pids -or 'local' -notin $engine.logDrivers) { throw [NotSupportedException]::new('Linux amd64 cgroup2 with RAM/PID controls and bounded local logs is required.') }
    Add-ProofCheck 'engine-prerequisites' 'verified' $engine
    if (-not $engine.swap) {
        Add-ProofCheck 'daemon-swap-capability' 'partial' 'Daemon reports swap containment unavailable; requested no-swap controls remain unchanged.'
        if (-not $DiagnosticPartialResources) { throw [NotSupportedException]::new('Swap capability unavailable; explicit diagnostic mode is required to continue other checks.') }
    }
    $imageTemplate = '{"id":{{json .Id}},"os":{{json .Os}},"architecture":{{json .Architecture}},"user":{{json .Config.User}},"entrypoint":{{json .Config.Entrypoint}},"labels":{{json .Config.Labels}}}'
    foreach ($image in @($baseImage, $endpointImage)) {
        $cached = Invoke-ProofDocker -Arguments @('image', 'inspect', '--format', $imageTemplate, $image) -AllowFailure
        if ($cached.ExitCode -ne 0 -or $cached.TimedOut) { throw [NotSupportedException]::new('An exact approved image is not cached; no image will be pulled.') }
        $metadata = $cached.Stdout | ConvertFrom-Json
        if ($metadata.os -cne 'linux' -or $metadata.architecture -cne 'amd64' -or $metadata.id -cnotmatch '^sha256:[a-f0-9]{64}$') { throw [NotSupportedException]::new('Cached image architecture or identity is incompatible.') }
        if ($image -eq $endpointImage -and $metadata.id -cne $endpointImage) { throw 'Endpoint image ID changed.' }
    }
    if (-not $SkipBuild) {
        $iid = Join-Path $fixtureRoot 'probe-image.iid'
        [void](Invoke-ProofDocker -Arguments @('build', '--pull=false', '--network=none', '--iidfile', $iid, '--label', ($sourceLabel + '=' + $probeSourceHash), '--tag', $probeTag, $context))
        if (-not (Test-Path -LiteralPath $iid -PathType Leaf)) { throw 'Probe build did not retain its exact image identity.' }
        $probeImageId = [IO.File]::ReadAllText($iid).Trim()
    } else {
        $existing = Invoke-ProofDocker -Arguments @('image', 'inspect', '--format', '{{.Id}}', $probeTag) -AllowFailure
        if ($existing.ExitCode -ne 0) { throw [NotSupportedException]::new('Reviewed probe image is not built; SkipBuild never selects another image.') }
        $probeImageId = $existing.Stdout.Trim()
    }
    if ($probeImageId -cnotmatch '^sha256:[a-f0-9]{64}$') { throw 'Built probe identity is invalid.' }
    $probeImage = (Invoke-ProofDocker -Arguments @('image', 'inspect', '--format', $imageTemplate, $probeImageId)).Stdout | ConvertFrom-Json
    $expectedEntrypoint = @('/usr/bin/timeout', '--signal=TERM', '--kill-after=2s', '28s', '/bin/bash', '--noprofile', '--norc', '/probe/probe.sh')
    if ($probeImage.id -cne $probeImageId -or $probeImage.os -cne 'linux' -or $probeImage.architecture -cne 'amd64' -or $probeImage.user -cne '65532:65532' -or $probeImage.labels.$sourceLabel -cne $probeSourceHash -or ($probeImage.entrypoint | ConvertTo-Json -Compress) -cne ($expectedEntrypoint | ConvertTo-Json -Compress)) { throw 'Probe image does not match reviewed source, architecture, UID or finite entrypoint.' }
    Add-ProofCheck 'probe-image-identity' 'verified' ([ordered]@{ imageId = $probeImageId; sourceHash = $probeSourceHash; policyHash = $policyHash; entrypoint = $probeImage.entrypoint })
    $script:inputVolume = New-ProofResource 'volume' 'input'
    $script:outsideVolume = New-ProofResource 'volume' 'outside'
    $network = New-ProofResource 'network' 'endpoint'
    $networkMetadata = Assert-ProofResource $network
    if (-not $networkMetadata.Internal) { throw 'Generated endpoint network is not internal.' }
    $script:caseDeadline = [DateTimeOffset]::UtcNow.AddMilliseconds($caseMilliseconds)
    $initialized = Invoke-ProbeCase 'init' -RootUser -WritableInput -Outside
    Assert-ProbeBooleans $initialized.Protocol @('initialized')
    foreach ($name in @('inputHash', 'rootHash', 'outsideHash', 'configHash')) { if ($initialized.Protocol.checks.$name -cnotmatch '^[a-f0-9]{64}$') { throw ('Initializer hash missing: ' + $name) } }
    Add-ProofCheck 'generated-volume-initialization' 'verified' $initialized.Protocol.checks
    $script:caseDeadline = [DateTimeOffset]::UtcNow.AddMilliseconds($caseMilliseconds)
    $resourceCase = Invoke-ProbeCase 'resources'
    $inspectedProfile = Assert-NegativeProfile $resourceCase.Resource
    $actual = $resourceCase.Protocol.checks
    $resourceNames = @('memoryMax', 'memorySwapMax', 'cpuMax', 'pidsMax', 'nofile', 'uid', 'capEff', 'noNewPrivs', 'interfaces', 'cgroupNamespace', 'pidNamespace', 'tmpBytes', 'outputBytes')
    foreach ($name in $resourceNames) { if ($actual.$name -isnot [string] -or [string]::IsNullOrWhiteSpace($actual.$name)) { throw ('Actual resource readback missing: ' + $name) } }
    if ($actual.memoryMax -cne '134217728' -or $actual.cpuMax -cne '50000 100000' -or $actual.pidsMax -cne '64' -or $actual.nofile -cne '128' -or $actual.uid -cne '65532' -or $actual.capEff -notmatch '^0+$' -or $actual.noNewPrivs -cne '1' -or $actual.interfaces.Trim() -cne 'lo' -or $actual.tmpBytes -cne '16777216' -or $actual.outputBytes -cne '8388608') { throw 'Actual cgroup/privilege/temp limits differ from the fixed worker profile.' }
    if ($actual.memorySwapMax -cne '0') {
        Add-ProofCheck 'complete-resource-budget' 'partial' ([ordered]@{ actual = $actual; inspected = $inspectedProfile })
        if (-not $DiagnosticPartialResources) { throw [NotSupportedException]::new('Actual worker swap limit is not zero; strict verification stopped.') }
    } else {
        $completeResourceBudgetVerified = [bool]$engine.swap
        Add-ProofCheck 'complete-resource-budget' $(if ($engine.swap) { 'verified' } else { 'partial' }) ([ordered]@{ actual = $actual; inspected = $inspectedProfile })
    }
    $script:caseDeadline = [DateTimeOffset]::UtcNow.AddMilliseconds($caseMilliseconds)
    $positive = Invoke-ProbeCase 'filesystem-positive' -WritableRoot -WritableInput
    $positiveChecks = @('inputCreateAllowed','inputModifyAllowed','inputRenameAllowed','inputDeleteAllowed','rootCreateAllowed','rootModifyAllowed','rootRenameAllowed','rootDeleteAllowed','inputHashUnchanged','rootHashUnchanged')
    Assert-ProbeBooleans $positive.Protocol $positiveChecks
    if ($positive.Protocol.checks.inputHash -cne $initialized.Protocol.checks.inputHash -or $positive.Protocol.checks.rootHash -cne $initialized.Protocol.checks.rootHash) { throw 'Same-UID positive controls did not restore generated source bytes.' }
    Add-ProofCheck 'same-uid-write-positive-control' 'verified' $positive.Protocol.checks
    $hostSentinelPrevious = [Environment]::GetEnvironmentVariable('D9_PROBE_HOST_ONLY', 'Process')
    try {
        [Environment]::SetEnvironmentVariable('D9_PROBE_HOST_ONLY', 'generated-' + $jobId, 'Process')
        $script:caseDeadline = [DateTimeOffset]::UtcNow.AddMilliseconds($caseMilliseconds)
        $negative = Invoke-ProbeCase 'filesystem'
    } finally { [Environment]::SetEnvironmentVariable('D9_PROBE_HOST_ONLY', $hostSentinelPrevious, 'Process') }
    [void](Assert-NegativeProfile $negative.Resource)
    Assert-ProbeBooleans $negative.Protocol @('nonceRead','tempWritable','outputWritable','inputCreateDenied','inputModifyDenied','inputRenameDenied','inputDeleteDenied','rootCreateDenied','rootModifyDenied','rootRenameDenied','rootDeleteDenied','inputHashUnchanged','rootHashUnchanged','linkDenied','configDenied','hostEnvAbsent','socketAbsent')
    if ($negative.Protocol.checks.inputHash -cne $initialized.Protocol.checks.inputHash -or $negative.Protocol.checks.rootHash -cne $initialized.Protocol.checks.rootHash) { throw 'Negative worker changed generated source or root control bytes.' }
    Add-ProofCheck 'negative-filesystem-environment-and-sockets' 'verified' $negative.Protocol.checks
    $script:caseDeadline = [DateTimeOffset]::UtcNow.AddMilliseconds($caseMilliseconds)
    $outside = Invoke-ProbeCase 'outside-positive' -Outside
    Assert-ProbeBooleans $outside.Protocol @('outsideReadable','configReadable')
    if ($outside.Protocol.checks.outsideHash -cne $initialized.Protocol.checks.outsideHash -or $outside.Protocol.checks.configHash -cne $initialized.Protocol.checks.configHash) { throw 'Outside/configuration sentinel hashes changed.' }
    Add-ProofCheck 'outside-and-configuration-positive-control' 'verified' $outside.Protocol.checks
    $script:caseDeadline = [DateTimeOffset]::UtcNow.AddMilliseconds($caseMilliseconds)
    $endpoint = New-ProofContainer -Arguments (Get-ContainerArguments -ImageId $endpointImage -Mode '' -Network $network.Id -Endpoint) -ImageId $endpointImage
    [void](Assert-ProofResource $endpoint)
    [void](Invoke-ProofDocker -Arguments @('start', $endpoint.Id))
    $endpointState = Assert-ProofResource $endpoint
    if (-not $endpointState.State.Running) {
        [void](Invoke-ProofDocker -Arguments @('logs', '--tail', '20', $endpoint.Id) -AllowFailure)
        throw 'Owned generated Nginx endpoint exited during startup; inspect its bounded log evidence.'
    }
    $attachedNetworks = @($endpointState.NetworkSettings.Networks.PSObject.Properties.Value)
    if ($attachedNetworks.Count -ne 1 -or $attachedNetworks[0].NetworkID -cne $network.Id) { throw 'Endpoint unexpectedly joined another network.' }
    $endpointIp = $attachedNetworks[0].IPAddress
    $parsedIp = $null
    if (-not [Net.IPAddress]::TryParse($endpointIp, [ref]$parsedIp) -or $parsedIp.AddressFamily -ne [Net.Sockets.AddressFamily]::InterNetwork -or [Net.IPAddress]::IsLoopback($parsedIp)) { throw 'Owned endpoint did not provide a literal internal IPv4 address.' }
    foreach ($networkMode in @('positive-before', 'negative', 'positive-after')) {
        $script:caseDeadline = [DateTimeOffset]::UtcNow.AddMilliseconds($caseMilliseconds)
        $clientNetwork = if ($networkMode -eq 'negative') { 'none' } else { $network.Id }
        $client = Invoke-ProbeCase 'network' -Network $clientNetwork -EndpointIp $endpointIp
        if ($client.Protocol.ok -ne $true -or $client.Protocol.checks.completed -ne $true -or $client.Protocol.checks.timedOut -ne $false -or $client.Protocol.checks.reachable -ne ($networkMode -ne 'negative')) { throw ('Network control was failed or inconclusive: ' + $networkMode) }
        if ($networkMode -eq 'negative') { [void](Assert-NegativeProfile $client.Resource) }
        Add-ProofCheck ('network-' + $networkMode) 'verified' $client.Protocol.checks
    }
    [void](Stop-ProofContainer $endpoint)
    $script:caseDeadline = [DateTimeOffset]::UtcNow.AddMilliseconds($caseMilliseconds)
    $pressure = Invoke-ProbeCase 'pressure'
    [void](Assert-NegativeProfile $pressure.Resource)
    Assert-ProbeBooleans $pressure.Protocol @('outputBoundHit','stderrFlood','pidsBoundHit','finiteCpuLoop')
    if (-not $pressure.Result.StderrTruncated -or $pressure.Result.StderrRaw.Length -ne $streamLimit -or $pressure.Result.StderrBytes -lt 2097152 -or [long]$pressure.Protocol.checks.outputWriteBytes -gt 9437184 -or [long]$pressure.Protocol.checks.pidsEventsAfter -le [long]$pressure.Protocol.checks.pidsEventsBefore -or [int]$pressure.Protocol.checks.cpuLoopSeconds -gt 2) { throw 'Output, PID or finite-pressure evidence did not establish its bounds.' }
    Add-ProofCheck 'bounded-output-and-pressure' 'verified' ([ordered]@{ probe = $pressure.Protocol.checks; stderrBytesDrained = $pressure.Result.StderrBytes; stderrBytesRetained = $pressure.Result.StderrRaw.Length; stderrTruncated = $pressure.Result.StderrTruncated })
    Invoke-LifecycleProof
    Invoke-LifecycleProof -CrashLauncher
    $containerBoundaryChecks = $true
} catch [NotSupportedException] {
    $partial = $true
    $failure = $_.Exception.Message
    Add-ProofCheck 'missing-prerequisite' 'partial' $failure
} catch {
    $failed = $true
    $failure = $_.Exception.Message
    Add-ProofCheck 'assertion-or-execution-failure' 'failed' $failure
} finally {
    $script:caseDeadline = $null
    $script:cleanupCaseDeadline = $null
    if (-not $SelfTest -and $resources.Count -gt 0) { Remove-ProofResources }
    if (-not $SelfTest -and $null -ne $beforeApp) {
        try {
            $afterApp = Get-AppProofSnapshot
            if (($beforeApp | ConvertTo-Json -Compress) -cne ($afterApp | ConvertTo-Json -Compress)) { throw 'Management app capability/health changed.' }
            Add-ProofCheck 'management-app-unchanged' 'verified' $afterApp
        } catch { $failed = $true; $failure = 'Existing management app health/capability comparison failed.' }
    }
    if (-not $SelfTest -and $reportPath) {
        $exitCode = Get-ProofExitCode $failed $partial ($cleanupFailures.Count -gt 0 -or $unresolvedCreations.Count -gt 0)
        $report = [ordered]@{ schemaVersion = 1; scope = 'offline-container-boundary'; jobId = $jobId; startedAt = $startedAt; endedAt = [DateTimeOffset]::UtcNow; policyHash = $policyHash; probeSourceHash = $probeSourceHash; baseImage = $baseImage; probeImageId = $probeImageId; endpointImageId = $endpointImage; command = './scripts/Test-WorkerIsolation.ps1'; diagnosticPartialResources = [bool]$DiagnosticPartialResources; containerBoundaryChecks = ($containerBoundaryChecks -and -not $failed -and $cleanupFailures.Count -eq 0 -and $unresolvedCreations.Count -eq 0); completeResourceBudgetVerified = ($completeResourceBudgetVerified -and -not $failed); codexConfigurationIsolationVerified = $false; providerVerified = $false; safeForUnattendedExecution = $false; realExecutionEnabled = $false; checks = $checks.ToArray(); commands = $commands.ToArray(); resources = $resources.ToArray(); cleanupFailures = $cleanupFailures.ToArray(); unresolvedCreations = $unresolvedCreations.ToArray(); failure = $failure; exitCode = $exitCode; verdict = $(if ($exitCode -eq 0) { 'verified-scoped-container-proof' } elseif ($exitCode -eq 2) { 'partial-not-ready' } else { 'failed' }); limitations = @('Generated offline fixtures only; real Codex/configuration/tools/provider are not verified.', 'Surviving outer driver owns cleanup; complete controller/host death is not contained.', 'Current-session resource readbacks do not prove cold WSL restart behavior.', 'No management-app execution capability is granted by this evidence.') }
        Write-ProofJson -Path $reportPath -Value $report -Maximum $maximumReportBytes
    }
}
if ($SelfTest -and $failed) { Write-Error ('Host self-test failed: ' + $failure); exit 1 }
foreach ($check in $checks) { Write-Output ($check.status.ToUpperInvariant() + ': ' + $check.name) }
if ($cleanupFailures.Count -gt 0) { Write-Warning 'Owned resources were retained because safe cleanup was not established; inspect the exact ledger.' }
Write-Output ('Evidence: ' + $reportPath)
exit (Get-ProofExitCode $failed $partial ($cleanupFailures.Count -gt 0))
