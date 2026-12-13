#requires -Version 7.0
<#
.SYNOPSIS
Contains the fixed host-side Docker policy and bounded process primitives for the opt-in sample broker.
#>
$script:workerPolicy = @{
    ProtocolVersion = 1
    ProfileHash = '8b8b6a5abfab45d70051730daa5c07cf00d75bb1ee7e0765de7044b1a8257155'
    JobLabel = 'd9.worker-broker.job'
    PolicyLabel = 'd9.worker-broker.policy'
    OwnerLabel = 'd9.worker-broker.owner'
    EntryPoint = @('/usr/bin/timeout','--signal=TERM','--kill-after=2s','28s','/worker/d9-flow-worker-simulator')
    StreamLimit = 65536
    IdentityLimit = 4096
    OperationMilliseconds = 45000
    CleanupMilliseconds = 5000
    WorkerMilliseconds = 28000
    HttpMilliseconds = 5000
    PollMilliseconds = 1000
    HeartbeatMilliseconds = 2000
    PairingFile = 'pairing.json'
    LedgerFile = 'ledger.json'
    StateDirectory = 'state'
    AppOrigin = 'http://127.0.0.1:5196'
    DockerHost = 'npipe:////./pipe/docker_engine'
}
$script:workerDocker = $null

<#
.SYNOPSIS
Selects only the approved model-free fixture entrypoint and protocol; all resource settings stay fixed.
#>
function Use-WorkerAnalysisFixture {
    $script:workerPolicy.ProtocolVersion = 2
    $script:workerPolicy.ProfileHash = '7f1ecacc4d1a6532781ec2a9740f819f3fdd0f39c67ed41eea1b43acd95038e2'
    $script:workerPolicy.EntryPoint = @('/usr/bin/timeout','--signal=TERM','--kill-after=2s','28s','/worker/d9-flow-analysis-worker')
    $script:workerPolicy.PairingFile = 'analysis-fixture-pairing.json'
    $script:workerPolicy.StateDirectory = 'analysis-fixture-state'
}

if (-not ('D9BrokerStreams' -as [type])) {
    Add-Type -TypeDefinition @'
using System;
using System.IO;
using System.Text;
using System.Threading.Tasks;
/// <summary>
/// Drains owned child output without retaining unbounded content or blocking the other pipe.
/// </summary>
public static class D9BrokerStreams
{
    /// <summary>
    /// Reads an HTTP response under the caller's shared cancellation deadline and byte bound.
    /// </summary>
    /// <param name="input">Owned HTTP response stream.</param>
    /// <param name="maximum">Maximum accepted response size.</param>
    /// <param name="cancellationToken">Shared request and response deadline.</param>
    /// <returns>Strict UTF-8 protocol text.</returns>
    public static async Task<string> ReadBoundedAsync(Stream input, int maximum, System.Threading.CancellationToken cancellationToken)
    {
        byte[] buffer = new byte[8192];
        using var retained = new MemoryStream();
        int count;
        while ((count = await input.ReadAsync(buffer, 0, buffer.Length, cancellationToken)) != 0)
        {
            if (retained.Length + count > maximum) throw new InvalidDataException("Broker response exceeded its configured bound.");
            retained.Write(buffer, 0, count);
        }
        return new UTF8Encoding(false, true).GetString(retained.ToArray());
    }
    /// <summary>
    /// Retained prefix and actual drained-byte metadata.
    /// </summary>
    public sealed class Capture
    {
        /// <summary>
        /// Bounded decoded prefix.
        /// </summary>
        public string Text { get; set; } = "";
        /// <summary>
        /// Actual drained bytes, including discarded suffixes.
        /// </summary>
        public long Bytes { get; set; }
        /// <summary>
        /// Whether any bytes were discarded.
        /// </summary>
        public bool Truncated { get; set; }
    }
    /// <summary>
    /// Continues reading to EOF after the retained prefix is full.
    /// </summary>
    /// <param name="input">Owned child stream.</param>
    /// <param name="maximum">Maximum retained bytes.</param>
    /// <returns>Bounded prefix and actual byte count.</returns>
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
        byte[] prefix = retained.ToArray();
        char[] characters = new char[maximum];
        Encoding.UTF8.GetDecoder().Convert(prefix, 0, prefix.Length, characters, 0, characters.Length, false, out _, out int used, out _);
        return new Capture { Text = new string(characters, 0, used), Bytes = bytes, Truncated = bytes > maximum };
    }
}
'@
}

<#
.SYNOPSIS
Rejects linked existing ancestors before private state or ownership files are accessed.
#>
function Assert-WorkerUnlinkedPath {
    param([string]$Path)
    $current = [IO.Path]::GetFullPath($Path)
    while ($current) {
        if (Test-Path -LiteralPath $current) {
            if ((Get-Item -LiteralPath $current -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) { throw 'Linked broker paths are refused.' }
        }
        $parent = Split-Path -Parent $current
        if ($parent -eq $current) { break }
        $current = $parent
    }
}

<#
.SYNOPSIS
Resolves an application-owned pairing directory outside either application source/build tree.
#>
function Resolve-WorkerPairingDirectory {
    param([string]$Path, [string]$RepositoryRoot)
    if (-not $IsWindows) { throw 'This foreground broker launcher currently supports Windows only.' }
    if (-not $Path) { $Path = Join-Path ([Environment]::GetFolderPath('LocalApplicationData')) 'D9Flow/worker-broker' }
    $resolved = [IO.Path]::GetFullPath($Path).TrimEnd([IO.Path]::DirectorySeparatorChar)
    $repository = [IO.Path]::GetFullPath($RepositoryRoot).TrimEnd([IO.Path]::DirectorySeparatorChar)
    if ($resolved.Equals($repository, [StringComparison]::OrdinalIgnoreCase) -or $resolved.StartsWith($repository + [IO.Path]::DirectorySeparatorChar, [StringComparison]::OrdinalIgnoreCase)) { throw 'Pairing material must be outside the source and Docker build context.' }
    Assert-WorkerUnlinkedPath $resolved
    return $resolved
}

<#
.SYNOPSIS
Creates an owner-only Windows directory without inheriting permissive parent access rules.
#>
function New-WorkerPrivateDirectory {
    param([string]$Path)
    Assert-WorkerUnlinkedPath $Path
    if (Test-Path -LiteralPath $Path) { Assert-WorkerPrivatePath $Path; return }
    $identity = [Security.Principal.WindowsIdentity]::GetCurrent().User
    $security = [Security.AccessControl.DirectorySecurity]::new()
    $security.SetOwner($identity)
    $security.SetAccessRuleProtection($true, $false)
    $rule = [Security.AccessControl.FileSystemAccessRule]::new($identity, [Security.AccessControl.FileSystemRights]::FullControl, [Security.AccessControl.InheritanceFlags]'ContainerInherit,ObjectInherit', [Security.AccessControl.PropagationFlags]::None, [Security.AccessControl.AccessControlType]::Allow)
    $security.AddAccessRule($rule)
    [void][IO.FileSystemAclExtensions]::CreateDirectory($security, $Path)
    Assert-WorkerPrivatePath $Path
}

<#
.SYNOPSIS
Refuses foreign ownership, inherited broad access or additional principals on generated private material.
#>
function Assert-WorkerPrivatePath {
    param([string]$Path)
    Assert-WorkerUnlinkedPath $Path
    $item = Get-Item -LiteralPath $Path -Force -ErrorAction Stop
    $security = Get-Acl -LiteralPath $Path
    $owner = $security.GetOwner([Security.Principal.SecurityIdentifier]).Value
    $identity = [Security.Principal.WindowsIdentity]::GetCurrent().User.Value
    if ($owner -cne $identity) { throw 'Generated broker material is not owned by the current user.' }
    $rules = $security.GetAccessRules($true, $true, [Security.Principal.SecurityIdentifier])
    if ($rules.Count -eq 0) { throw 'Generated broker material lacks its explicit owner rule.' }
    foreach ($rule in $rules) {
        if ($rule.IdentityReference.Value -cne $identity -or $rule.AccessControlType -ne [Security.AccessControl.AccessControlType]::Allow) { throw 'Generated broker material has unexpected access rules; permissions will not be weakened.' }
    }
    if ($item.PSIsContainer -and -not $security.AreAccessRulesProtected) { throw 'The private broker directory must reject inherited permissions.' }
}

<#
.SYNOPSIS
Writes bounded generated JSON through a fresh durable file and same-directory replacement.
#>
function Write-WorkerJson {
    param([string]$Path, $Value, [int]$Maximum = 65536, [switch]$CreateOnly)
    Assert-WorkerUnlinkedPath $Path
    Assert-WorkerPrivatePath (Split-Path -Parent $Path)
    if ($CreateOnly -and (Test-Path -LiteralPath $Path)) { throw 'Existing pairing material will not be replaced.' }
    if (Test-Path -LiteralPath $Path) { Assert-WorkerPrivatePath $Path }
    $bytes = [Text.UTF8Encoding]::new($false).GetBytes(($Value | ConvertTo-Json -Depth 24 -Compress))
    if ($bytes.Length -gt $Maximum) { throw 'Broker JSON exceeded its configured bound.' }
    $temporary = $Path + '.' + [Guid]::NewGuid().ToString('N') + '.tmp'
    Assert-WorkerUnlinkedPath $temporary
    $file = [IO.File]::Open($temporary, [IO.FileMode]::CreateNew, [IO.FileAccess]::Write, [IO.FileShare]::None)
    try { $file.Write($bytes); $file.Flush($true) } finally { $file.Dispose() }
    Assert-WorkerPrivatePath $temporary
    [IO.File]::Move($temporary, $Path, -not $CreateOnly)
}

<#
.SYNOPSIS
Rejects duplicate or unknown root properties before using a bounded protocol object.
#>
function ConvertFrom-WorkerJson {
    param([string]$Text, [string[]]$Fields, [int]$Maximum = 65536)
    if ([Text.Encoding]::UTF8.GetByteCount($Text) -gt $Maximum) { throw 'Broker protocol body exceeds its configured bound.' }
    $document = [Text.Json.JsonDocument]::Parse($Text)
    try {
        if ($document.RootElement.ValueKind -ne [Text.Json.JsonValueKind]::Object) { throw 'Broker protocol requires an object.' }
        $names = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
        foreach ($property in $document.RootElement.EnumerateObject()) {
            if (-not $names.Add($property.Name) -or $property.Name -cnotin $Fields) { throw 'Broker protocol contains duplicate or unknown properties.' }
        }
        return ConvertFrom-Json -InputObject $Text -AsHashtable -Depth 24
    } finally { $document.Dispose() }
}

<#
.SYNOPSIS
Reads only the explicitly generated, owner-restricted d9 Flow pairing document.
#>
function Read-WorkerPairing {
    param([string]$Directory)
    Assert-WorkerPrivatePath $Directory
    $path = Join-Path $Directory $workerPolicy.PairingFile
    Assert-WorkerPrivatePath $path
    if ((Get-Item -LiteralPath $path).Length -gt $workerPolicy.IdentityLimit) { throw 'The d9 Flow pairing document exceeds its configured bound.' }
    $pairing = ConvertFrom-WorkerJson ([IO.File]::ReadAllText($path)) (@('protocolVersion','capability','imageId','profileHash') + $(if ($workerPolicy.ProtocolVersion -eq 2) { @('fixtureScenario') } else { @() })) $workerPolicy.IdentityLimit
    if ($pairing.Count -ne $(if ($workerPolicy.ProtocolVersion -eq 2) { 5 } else { 4 }) -or $pairing.protocolVersion -isnot [long] -or $pairing.protocolVersion -ne $workerPolicy.ProtocolVersion -or $pairing.capability -isnot [string] -or $pairing.capability -cnotmatch '^[a-f0-9]{64}$' -or $pairing.imageId -isnot [string] -or $pairing.imageId -cnotmatch '^sha256:[a-f0-9]{64}$' -or $pairing.profileHash -cne $workerPolicy.ProfileHash) { throw 'The d9 Flow pairing document is incompatible or malformed.' }
    if ($workerPolicy.ProtocolVersion -eq 2 -and ($pairing.fixtureScenario -isnot [string] -or $pairing.fixtureScenario -cnotin @('ready','needs-user-input','blocked','no-action-needed','failed'))) { throw 'The fixed fixture scenario is invalid.' }
    return $pairing
}

<#
.SYNOPSIS
Reads only the existing bounded pending-claim journal; it contains no pairing capability.
#>
function Get-WorkerPendingClaim {
    param([string]$Directory)
    $path = Join-Path $Directory 'identity.json'
    if (-not (Test-Path -LiteralPath $path)) { return $null }
    Assert-WorkerPrivatePath $path
    if ((Get-Item -LiteralPath $path).Length -gt $workerPolicy.IdentityLimit) { throw 'Pending-claim journal exceeds its bound.' }
    $file = [IO.File]::Open($path,[IO.FileMode]::Open,[IO.FileAccess]::Read,([IO.FileShare]::ReadWrite -bor [IO.FileShare]::Delete))
    try {
        $bytes = [byte[]]::new($workerPolicy.IdentityLimit + 1); $count = 0
        while ($count -lt $bytes.Length) { $read = $file.Read($bytes,$count,$bytes.Length-$count); if (-not $read) { break }; $count += $read }
        if ($count -gt $workerPolicy.IdentityLimit) { throw 'Pending-claim journal exceeds its bound.' }
        $text = [Text.UTF8Encoding]::new($false,$true).GetString($bytes,0,$count)
    } finally { $file.Dispose() }
    $identity = ConvertFrom-WorkerJson $text @('protocolVersion','brokerId','pendingClaim') $workerPolicy.IdentityLimit
    if ($identity.protocolVersion -ne $workerPolicy.ProtocolVersion -or $identity.brokerId -cnotmatch '^[a-f0-9]{32}$') { throw 'Pending-claim journal is incompatible.' }
    if ($null -eq $identity.pendingClaim) { return $null }
    $claim = ConvertFrom-WorkerJson ($identity.pendingClaim | ConvertTo-Json -Compress) @('protocolVersion','brokerId','sessionId','serverEpoch','requestId','nonce') $workerPolicy.IdentityLimit
    if ($claim.Count -ne 6 -or $claim.protocolVersion -ne $workerPolicy.ProtocolVersion -or $claim.brokerId -cne $identity.brokerId -or $claim.sessionId -cnotmatch '^[a-f0-9]{32}$' -or $claim.requestId -cnotmatch '^[a-f0-9]{32}$' -or $claim.nonce -cnotmatch '^[a-f0-9]{32}$' -or $claim.serverEpoch -isnot [string] -or -not $claim.serverEpoch) { throw 'Pending-claim identity is invalid.' }
    return $claim
}

<#
.SYNOPSIS
Observes readiness only after a new foreground broker journals its own post-registration claim.
This is test synchronization, never cleanup, authentication or execution authority.
#>
function Test-WorkerFreshReadiness {
    param($Runtime, $Pending, [string]$PreviousClaimId)
    return $null -ne $Pending -and $Pending.requestId -cne $PreviousClaimId -and $Runtime.executor -ceq 'docker-broker' -and $Runtime.broker.profileVersion -eq $workerPolicy.ProtocolVersion -and $Runtime.dryRunAvailable -eq $true -and $Runtime.analysisAvailable -is [bool] -and $Runtime.analysisAvailable -eq $false -and $Runtime.liveExecutionAvailable -is [bool] -and $Runtime.liveExecutionAvailable -eq $false -and $Runtime.implementationAvailable -is [bool] -and $Runtime.implementationAvailable -eq $false
}

<#
.SYNOPSIS
Starts literal child arguments with bounded drains while retaining the owned process handle.
#>
function Start-WorkerProcess {
    param([string]$Executable, [string[]]$Arguments, [string]$Directory, [string]$InputText = '', [DateTimeOffset]$HardDeadline = [DateTimeOffset]::MaxValue)
    if ([DateTimeOffset]::UtcNow -ge $HardDeadline) { throw 'The owned command deadline expired before launch.' }
    $process = [Diagnostics.Process]::new()
    $info = $process.StartInfo
    $info.FileName = $Executable
    $info.WorkingDirectory = $Directory
    $info.UseShellExecute = $false
    $info.CreateNoWindow = $true
    foreach ($name in @('DOCKER_CONTEXT','DOCKER_HOST','DOCKER_CONFIG','DOCKER_TLS_VERIFY','DOCKER_CERT_PATH','BUILDX_BUILDER')) { [void]$info.Environment.Remove($name) }
    $info.RedirectStandardInput = $true
    $info.RedirectStandardOutput = $true
    $info.RedirectStandardError = $true
    foreach ($argument in $Arguments) { $info.ArgumentList.Add($argument) }
    $started = $false
    try {
        if ([DateTimeOffset]::UtcNow -ge $HardDeadline) { throw 'The owned command deadline expired before launch.' }
        $started = $process.Start()
        if (-not $started) { throw 'The owned broker command did not start.' }
        $stdout = [D9BrokerStreams]::DrainAsync($process.StandardOutput.BaseStream, $workerPolicy.StreamLimit)
        $stderr = [D9BrokerStreams]::DrainAsync($process.StandardError.BaseStream, $workerPolicy.StreamLimit)
        if ($InputText) { $process.StandardInput.Write($InputText) }
        $process.StandardInput.Close()
        return [pscustomobject]@{ Process = $process; Stdout = $stdout; Stderr = $stderr; StartedAt = [DateTimeOffset]::UtcNow }
    } catch { if ($started -and -not $process.HasExited) { $process.Kill($true) }; $process.Dispose(); throw 'The owned broker command could not start.' }
}

<#
.SYNOPSIS
Bounds process lifetime and both stream drains within a single cleanup deadline.
#>
function Complete-WorkerProcess {
    param($Command, [int]$Milliseconds = 45000, [DateTimeOffset]$HardDeadline = [DateTimeOffset]::MaxValue)
    $process = $Command.Process
    $deadline = [DateTimeOffset]::UtcNow.AddMilliseconds($Milliseconds + $workerPolicy.CleanupMilliseconds)
    if ($HardDeadline -lt $deadline) { $deadline = $HardDeadline }
    $timedOut = $false
    try {
        $wait = [Math]::Max(0, [Math]::Min($Milliseconds, [int]($deadline - [DateTimeOffset]::UtcNow).TotalMilliseconds))
        if (-not $process.WaitForExit($wait)) {
            $timedOut = $true
            $process.Kill($true)
            if (-not $process.WaitForExit([Math]::Max(0, [int]($deadline - [DateTimeOffset]::UtcNow).TotalMilliseconds))) { throw 'Owned broker process cleanup remains uncertain.' }
        }
        $remaining = [Math]::Max(0, [Math]::Min($workerPolicy.CleanupMilliseconds, [int]($deadline - [DateTimeOffset]::UtcNow).TotalMilliseconds))
        if (-not [Threading.Tasks.Task]::WaitAll([Threading.Tasks.Task[]]@($Command.Stdout, $Command.Stderr), $remaining)) { throw 'Owned broker pipe cleanup exceeded its bound.' }
        $stdout = $Command.Stdout.GetAwaiter().GetResult()
        $stderr = $Command.Stderr.GetAwaiter().GetResult()
        return [pscustomobject]@{ ExitCode = $process.ExitCode; TimedOut = $timedOut; Stdout = $stdout.Text; Stderr = $stderr.Text; StdoutBytes = $stdout.Bytes; StderrBytes = $stderr.Bytes; StdoutTruncated = $stdout.Truncated; StderrTruncated = $stderr.Truncated }
    } finally {
        if (-not $process.HasExited) { $process.Kill($true); [void]$process.WaitForExit([Math]::Max(0, [int]($deadline - [DateTimeOffset]::UtcNow).TotalMilliseconds)) }
        $process.Dispose()
    }
}

<#
.SYNOPSIS
Initializes a minimal private Docker client without reading personal client configuration.
#>
function Initialize-WorkerDocker {
    param([string]$StateDirectory)
    $path = (Get-Command docker.exe -CommandType Application -ErrorAction Stop).Source
    $client = Join-Path $StateDirectory 'docker-client'
    New-WorkerPrivateDirectory $client
    Write-WorkerJson (Join-Path $client 'config.json') @{}
    $script:workerDocker = @{ Path = $path; Config = $client; Directory = $StateDirectory }
}

<#
.SYNOPSIS
Runs fixed Docker arguments with the isolated client and no inherited context or proxy defaults.
#>
function Invoke-WorkerDocker {
    param([string[]]$Arguments, [int]$Milliseconds = 45000, [switch]$AllowFailure, [DateTimeOffset]$HardDeadline = [DateTimeOffset]::MaxValue)
    if ([DateTimeOffset]::UtcNow -ge $HardDeadline) { throw 'The Docker deadline expired before any daemon operation was dispatched.' }
    $all = @('--config', $workerDocker.Config, '--host', $workerPolicy.DockerHost) + $Arguments
    $command = Start-WorkerProcess $workerDocker.Path $all $workerDocker.Directory -HardDeadline $HardDeadline
    $result = Complete-WorkerProcess $command $Milliseconds $HardDeadline
    if (-not $AllowFailure -and ($result.ExitCode -ne 0 -or $result.TimedOut -or $result.StdoutTruncated)) { throw 'A bounded Docker operation failed; owned state remains reserved for reconciliation.' }
    return $result
}

<#
.SYNOPSIS
Constructs only the reviewed worker profile; caller data can supply opaque labels, never Docker options.
#>
function Get-WorkerCreateArguments {
    param([string]$ImageId, [string]$JobId, [string]$OwnerId, [string]$CidFile, [switch]$Profile)
    if ($ImageId -cnotmatch '^sha256:[a-f0-9]{64}$' -or $JobId -cnotmatch '^[a-zA-Z0-9-]{1,128}$' -or $OwnerId -cnotmatch '^[a-f0-9]{32}$') { throw 'Worker creation identity is malformed.' }
    $arguments = @('create', '--pull=never', '--interactive', '--init', '--cidfile', $CidFile, '--label', ($workerPolicy.JobLabel + '=' + $JobId), '--label', ($workerPolicy.PolicyLabel + '=' + $workerPolicy.ProfileHash), '--label', ($workerPolicy.OwnerLabel + '=' + $OwnerId), '--user', '65532:65532', '--read-only', '--cap-drop', 'ALL', '--security-opt', 'no-new-privileges:true', '--network', 'none', '--cgroupns', 'private', '--ipc', 'none', '--memory', '128m', '--memory-swap', '128m', '--cpus', '0.5', '--pids-limit', '64', '--ulimit', 'nofile=128:128', '--log-driver', 'local', '--log-opt', 'max-size=64k', '--log-opt', 'max-file=1', '--log-opt', 'compress=false', '--tmpfs', '/tmp:rw,nosuid,nodev,noexec,size=16m,mode=1777', '--tmpfs', '/output:rw,nosuid,nodev,noexec,size=8m,mode=1777', $ImageId)
    if ($Profile) { $arguments += 'profile' }
    return ,$arguments
}

<#
.SYNOPSIS
Projects only ownership, policy and environment names from one exact container identity.
#>
function Get-WorkerContainer {
    param([string]$Id, [DateTimeOffset]$HardDeadline = [DateTimeOffset]::MaxValue)
    if ($Id -cnotmatch '^[a-f0-9]{64}$') { throw 'An exact container identity is required.' }
    $labels = '{"d9.worker-broker.job":{{json (index .Config.Labels "d9.worker-broker.job")}},"d9.worker-broker.policy":{{json (index .Config.Labels "d9.worker-broker.policy")}},"d9.worker-broker.owner":{{json (index .Config.Labels "d9.worker-broker.owner")}}}'
    $format = '{"Id":{{json .Id}},"Image":{{json .Image}},"Config":{"User":{{json .Config.User}},"Entrypoint":{{json .Config.Entrypoint}},"Cmd":{{json .Config.Cmd}},"Labels":' + $labels + ',"EnvNames":[{{range $i,$v := .Config.Env}}{{if $i}},{{end}}{{json (index (split $v "=") 0)}}{{end}}]},"HostConfig":{"Init":{{json .HostConfig.Init}},"ReadonlyRootfs":{{json .HostConfig.ReadonlyRootfs}},"Privileged":{{json .HostConfig.Privileged}},"PidMode":{{json .HostConfig.PidMode}},"NetworkMode":{{json .HostConfig.NetworkMode}},"CgroupnsMode":{{json .HostConfig.CgroupnsMode}},"IpcMode":{{json .HostConfig.IpcMode}},"Memory":{{json .HostConfig.Memory}},"MemorySwap":{{json .HostConfig.MemorySwap}},"NanoCpus":{{json .HostConfig.NanoCpus}},"PidsLimit":{{json .HostConfig.PidsLimit}},"Ulimits":{{json .HostConfig.Ulimits}},"CapDrop":{{json .HostConfig.CapDrop}},"CapAdd":{{json .HostConfig.CapAdd}},"Devices":{{json .HostConfig.Devices}},"SecurityOpt":{{json .HostConfig.SecurityOpt}},"LogConfig":{{json .HostConfig.LogConfig}},"Tmpfs":{{json .HostConfig.Tmpfs}}},"Mounts":{{json .Mounts}},"State":{"Running":{{json .State.Running}},"Status":{{json .State.Status}},"ExitCode":{{json .State.ExitCode}},"OOMKilled":{{json .State.OOMKilled}}}}'
    $result = Invoke-WorkerDocker @('container', 'inspect', '--format', $format, $Id) $workerPolicy.CleanupMilliseconds -AllowFailure -HardDeadline $HardDeadline
    if ($result.ExitCode -ne 0 -or $result.TimedOut -or $result.StdoutTruncated) { return $null }
    return ConvertFrom-Json -InputObject $result.Stdout -AsHashtable -Depth 24
}

<#
.SYNOPSIS
Requires exact ID, image and all durable ownership labels before any container mutation.
#>
function Assert-WorkerContainer {
    param($Ledger, [DateTimeOffset]$HardDeadline = [DateTimeOffset]::MaxValue)
    $state = Get-WorkerContainer $Ledger.containerId $HardDeadline
    if (-not (Test-WorkerContainerIdentity $Ledger $state)) { throw 'Exact worker ownership does not match; container mutation is refused.' }
    return $state
}

<#
.SYNOPSIS
Compares exact durable ownership without granting mutation authority from a name or PID.
#>
function Test-WorkerContainerIdentity {
    param($Ledger, $State)
    return $null -ne $State -and $Ledger.containerId -cmatch '^[a-f0-9]{64}$' -and $State.Id -ceq $Ledger.containerId -and $State.Image -ceq $Ledger.imageId -and $State.Config.Labels[$workerPolicy.JobLabel] -ceq $Ledger.jobId -and $State.Config.Labels[$workerPolicy.PolicyLabel] -ceq $Ledger.profileHash -and $State.Config.Labels[$workerPolicy.OwnerLabel] -ceq $Ledger.ownerId
}

<#
.SYNOPSIS
Checks every daemon policy field instead of trusting accepted Docker command-line arguments.
#>
function Assert-WorkerContainerProfile {
    param($Ledger, [switch]$Profile)
    $state = Assert-WorkerContainer $Ledger
    $hostConfig = $state.HostConfig
    if ($state.Config.User -cne '65532:65532' -or (@($state.Config.Entrypoint) -join [char]10) -cne ($workerPolicy.EntryPoint -join [char]10) -or $hostConfig.Init -ne $true -or $hostConfig.ReadonlyRootfs -ne $true -or $hostConfig.Privileged -or $hostConfig.PidMode -or $hostConfig.NetworkMode -cne 'none' -or $hostConfig.CgroupnsMode -cne 'private' -or $hostConfig.IpcMode -cne 'none' -or $hostConfig.Memory -ne 134217728 -or $hostConfig.MemorySwap -ne 134217728 -or $hostConfig.NanoCpus -ne 500000000 -or $hostConfig.PidsLimit -ne 64) { throw 'Worker daemon policy does not match the reviewed profile.' }
    $expectedCommand = if ($Profile) { @('profile') } else { @() }
    if (@($state.Config.Cmd | Where-Object { $null -ne $_ }).Count -ne @($expectedCommand).Count -or ($Profile -and $state.Config.Cmd[0] -cne 'profile')) { throw 'Worker command differs from the fixed entrypoint contract.' }
    if (@($hostConfig.CapDrop).Count -ne 1 -or $hostConfig.CapDrop[0] -cne 'ALL' -or @($hostConfig.CapAdd | Where-Object { $null -ne $_ }).Count -ne 0 -or @($hostConfig.Devices | Where-Object { $null -ne $_ }).Count -ne 0 -or -not (@($hostConfig.SecurityOpt) | Where-Object { $_ -match '^no-new-privileges(?:[:=]true)?$' })) { throw 'Worker capability or privilege policy differs from the reviewed profile.' }
    $nofile = @($hostConfig.Ulimits | Where-Object { $_.Name -ceq 'nofile' -and $_.Soft -eq 128 -and $_.Hard -eq 128 })
    if ($nofile.Count -ne 1 -or @($hostConfig.Ulimits).Count -ne 1 -or $hostConfig.LogConfig.Type -cne 'local' -or $hostConfig.LogConfig.Config.'max-size' -cne '64k' -or $hostConfig.LogConfig.Config.'max-file' -cne '1' -or $hostConfig.LogConfig.Config.compress -cne 'false') { throw 'Worker descriptor or log bounds differ from the reviewed profile.' }
    if (@($state.Mounts | Where-Object { $_.Type -cne 'tmpfs' -or $_.Destination -cnotin @('/tmp','/output') }).Count -ne 0 -or $hostConfig.Tmpfs.Count -ne 2 -or $hostConfig.Tmpfs.'/tmp' -cne 'rw,nosuid,nodev,noexec,size=16m,mode=1777' -or $hostConfig.Tmpfs.'/output' -cne 'rw,nosuid,nodev,noexec,size=8m,mode=1777') { throw 'Worker exposes an unexpected mount or temporary filesystem.' }
    $names = @($state.Config.EnvNames)
    if (@($names | Where-Object { $_ -cnotin @('PATH','HOME','LANG','LC_ALL') }).Count -ne 0 -or @($names | Sort-Object -Unique).Count -ne $names.Count) { throw 'Worker has an unexpected or duplicate environment name.' }
    return $state
}

<#
.SYNOPSIS
Validates measured cgroup, identity, privilege and temporary filesystem limits from the actual canary.
#>
function Assert-WorkerCanary {
    param([string]$Text)
    $fields = @('type','protocolVersion','profileVersion','memoryMax','memorySwapMax','cpuMax','pidsMax','nofile','uid','capEff','noNewPrivs','interfaces','tmpBytes','outputBytes','profileMatches')
    $value = ConvertFrom-WorkerJson $Text.Trim() $fields
    if ($value.Count -ne $fields.Count -or $value.type -cne 'profile' -or $value.protocolVersion -ne 1 -or $value.profileVersion -ne 1 -or $value.memoryMax -cne '134217728' -or $value.memorySwapMax -cne '0' -or $value.cpuMax -cne '50000 100000' -or $value.pidsMax -cne '64' -or $value.nofile -ne 128 -or $value.uid -ne 65532 -or $value.capEff -cne '0000000000000000' -or $value.noNewPrivs -ne 1 -or @($value.interfaces).Count -ne 1 -or $value.interfaces[0] -cne 'lo' -or $value.tmpBytes -ne 16777216 -or $value.outputBytes -ne 8388608 -or $value.profileMatches -ne $true) { throw 'Actual worker canary measurements do not match the reviewed profile.' }
    return $value
}
