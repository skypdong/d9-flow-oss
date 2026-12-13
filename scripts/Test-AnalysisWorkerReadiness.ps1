#requires -Version 7.0
<#
.SYNOPSIS
Runs explicitly requested, generated-only offline analysis-runtime probes without enabling application execution.
.PARAMETER ImageId
Exact reviewed local readiness image ID; tags and arbitrary worker commands are refused.
.PARAMETER SourceHash
Closed build-input digest supplied as d9.analysis-readiness.source-sha256 on the reviewed image.
.PARAMETER OutputDirectory
Parent for a fresh private evidence directory. No previous report or ownership ledger is reused.
.PARAMETER IncludeDiagnostic
Also measures the separately labelled 512MiB/90s profile. Baseline128MiB/28s always runs first.
.PARAMETER NamespaceDiagnostics
Runs fixed child namespace attempts and existing source/startup controls; built-in seccomp remains the default.
.PARAMETER SeccompCandidate
Uses only the reviewed two-rule profile on the pinned engine; requires NamespaceDiagnostics and never enables real execution.
.PARAMETER BubblewrapCandidate
Uses only the separately reviewed clone/mount profile; requires NamespaceDiagnostics and is exclusive with SeccompCandidate.
.PARAMETER IsolationDiagnostics
Adds baseline-only immutable startup and generated provenance controls to the reviewed Bubblewrap selection.
.PARAMETER SelfTest
Exercises generated local fixtures and fake daemon responses without Docker, HTTP or runtime package calls.
.OUTPUTS
Evidence location and scoped proof status. No provider, login, model, thread, turn or app-data write occurs.
#>
[CmdletBinding()]
param([string]$ImageId = '', [string]$SourceHash = '', [string]$OutputDirectory = '', [switch]$IncludeDiagnostic, [switch]$NamespaceDiagnostics, [switch]$SelfTest, [switch]$SeccompCandidate, [switch]$BubblewrapCandidate, [switch]$IsolationDiagnostics,
    [string]$AppBaseUri = 'http://127.0.0.1:5180')
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'lib/WorkerDocker.ps1')
$packageHash = 'a676f5722aae0d86cbe3764332f08eab1fdd89dc0a300b3ad4ffbf48611fa3e3'
$seccompHash = if ($BubblewrapCandidate) { '9fa1686a9040f72795ad4176eee5d3adb77a9d04ea635cc3f4e6cd589e044150' } else { 'caf718df997f94093554a52dd4388dc739e2174e095b0062caab0a4fe26a78fa' }
$seccompFile = if ($BubblewrapCandidate) { 'bubblewrap-offline.json' } else { 'namespace-two-rule.json' }
$seccompId = if ($BubblewrapCandidate) { 'bubblewrap-offline-v1' } elseif ($SeccompCandidate) { 'namespace-two-rule-v1' } else { 'docker-builtin' }
$seccompMaximum = 32768
$reviewedEngine = @{ version = '29.1.3'; commit = 'fbf3ed25f893e6ce21336f1101590e40a13934f4'; os = 'linux'; arch = 'amd64' }
$candidateRequested = [bool]($SeccompCandidate -or $BubblewrapCandidate)
$script:customPolicy = $candidateRequested
$script:seccompText = ''
$script:seccompSnapshot = ''
$script:seccompEngine = $null
$script:daemonBuiltinVerified = $false
$entrypoint = @('/usr/bin/timeout','--signal=TERM','--kill-after=2s')
$executable = '/worker/d9-flow-analysis-readiness'
$isolationModes = @('configuration-control','configuration-unexpected','configuration-isolation')
$labels = @{ Job = 'd9.analysis-readiness.job'; Policy = 'd9.analysis-readiness.policy'; Case = 'd9.analysis-readiness.case'; Profile = 'd9.analysis-readiness.profile' }
$profiles = @{
    baseline = @{ Hash = '84cb78c9d79c52cf76c695e9a7e30758b395321ea35bdd2e0b864da3c261a54f'; Memory = 134217728; Cpu = 500000000; CpuMax = '50000 100000'; Pids = 64; Nofile = 128; Tmp = 16777216; Seconds = 28 }
    diagnostic = @{ Hash = '81b769ce5cf32163d579f11bd46d3364eacf09a16e273d3a392a43a6158cca06'; Memory = 536870912; Cpu = 1000000000; CpuMax = '100000 100000'; Pids = 128; Nofile = 256; Tmp = 33554432; Seconds = 90 }
}
$maximumReport = 1048576
$operationMs = 45000
$cleanupMs = 30000
$maximumCommands = 240
$maximumCleanupCommands = 128
$script:normalCommands = 0
$script:cleanupCommands = 0
$jobId = [Guid]::NewGuid().ToString('N')
$nonce = [Guid]::NewGuid().ToString('N')
$startedAt = [DateTimeOffset]::UtcNow
$workDeadline = $startedAt.AddSeconds(480)
$finalDeadline = $startedAt.AddSeconds(600)
$script:caseDeadline = $null
$script:cleanupDeadline = $null
$script:evidenceRoot = ''
$script:ledgerPath = ''
$script:policyHash = ''
$script:manifestHash = '0' * 64
$script:sourceVolume = $null
$script:activeCommand = $null
$resources = [Collections.Generic.List[object]]::new()
$commands = [Collections.Generic.List[object]]::new()
$observations = [Collections.Generic.List[object]]::new()
$cleanupFailures = [Collections.Generic.List[string]]::new()
$unresolved = [Collections.Generic.List[string]]::new()
$script:failed = $false
$script:notReady = $false
$failure = ''
$beforeApp = $null

<#
.SYNOPSIS
Hashes only reviewed public inputs; this is not an authentication capability.
#>
function Get-ReadinessHash {
    param([string]$Text)
    return [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData([Text.Encoding]::UTF8.GetBytes($Text))).ToLowerInvariant()
}
<#
.SYNOPSIS
Accepts only the reviewed complete profile bytes; no operator-selected profile path or policy content is accepted.
#>
function Read-ReadinessSeccomp {
    param([byte[]]$Bytes)
    if ($Bytes.Length -gt $seccompMaximum -or [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($Bytes)).ToLowerInvariant() -cne $seccompHash) { throw 'The reviewed seccomp profile bytes differ.' }
    $text = [Text.UTF8Encoding]::new($false,$true).GetString($Bytes)
    Assert-ReadinessJson $text
    [void](ConvertFrom-WorkerJson $text @('defaultAction','defaultErrnoRet','archMap','syscalls') $seccompMaximum)
    return $text
}
<#
.SYNOPSIS
Compares every bounded profile property and ordered rule without depending on JSON whitespace or object-property order.
#>
function Assert-ReadinessSeccompElement {
    param([Text.Json.JsonElement]$Expected, [Text.Json.JsonElement]$Actual)
    if ($Expected.ValueKind -ne $Actual.ValueKind) { throw 'Inspected seccomp JSON type differs.' }
    if ($Expected.ValueKind -eq [Text.Json.JsonValueKind]::Object) {
        if (@($Expected.EnumerateObject()).Count -ne @($Actual.EnumerateObject()).Count) { throw 'Inspected seccomp property set differs.' }
        foreach ($property in $Expected.EnumerateObject()) { Assert-ReadinessSeccompElement $property.Value ($Actual.GetProperty($property.Name)) }
    } elseif ($Expected.ValueKind -eq [Text.Json.JsonValueKind]::Array) {
        if ($Expected.GetArrayLength() -ne $Actual.GetArrayLength()) { throw 'Inspected seccomp rule array differs.' }
        for ($index = 0; $index -lt $Expected.GetArrayLength(); $index++) { Assert-ReadinessSeccompElement $Expected[$index] $Actual[$index] }
    } elseif ($Expected.ValueKind -eq [Text.Json.JsonValueKind]::String) {
        if ($Expected.GetString() -cne $Actual.GetString()) { throw 'Inspected seccomp string differs.' }
    } elseif ($Expected.GetRawText() -cne $Actual.GetRawText()) { throw 'Inspected seccomp scalar differs.' }
}
<#
.SYNOPSIS
Requires no-new-privileges and either the unchanged default or exactly the reviewed complete candidate body.
#>
function Assert-ReadinessSecurity {
    param([object[]]$Options, [bool]$Candidate = [bool]$customPolicy)
    $expectedCount = if ($Candidate) { 2 } else { 1 }
    if ($Options.Count -ne $expectedCount -or @($Options | Where-Object { $_ -isnot [string] }).Count -or @($Options | Where-Object { $_ -cmatch '^no-new-privileges(?:[:=]true)?$' }).Count -ne 1) { throw 'Readiness security-option set differs.' }
    if (-not $Candidate) { return }
    $entries = @($Options | Where-Object { $_.StartsWith('seccomp=',[StringComparison]::Ordinal) })
    if ($entries.Count -ne 1 -or -not $seccompText) { throw 'The exact reviewed seccomp body is missing.' }
    $body = $entries[0].Substring('seccomp='.Length)
    if ([Text.Encoding]::UTF8.GetByteCount($body) -gt $seccompMaximum) { throw 'Inspected seccomp body exceeds its bound.' }
    Assert-ReadinessJson $body
    $expected = [Text.Json.JsonDocument]::Parse($seccompText)
    try {
        $actual = [Text.Json.JsonDocument]::Parse($body)
        try { Assert-ReadinessSeccompElement $expected.RootElement $actual.RootElement } finally { $actual.Dispose() }
    } finally { $expected.Dispose() }
}
<#
.SYNOPSIS
Rejects an engine other than the exact Linux amd64 build used to review the candidate.
#>
function Assert-ReadinessSeccompEngine {
    param($Value)
    if ($Value.Count -ne $reviewedEngine.Count) { throw 'The engine identity field set differs.' }
    foreach ($key in $reviewedEngine.Keys) { if ($Value[$key] -isnot [string] -or $Value[$key] -cne $reviewedEngine[$key]) { throw 'The engine differs from the reviewed seccomp target.' } }
}
<#
.SYNOPSIS
Requires the daemon to advertise its built-in seccomp default before comparing default and candidate fixtures.
#>
function Assert-ReadinessBuiltinSeccomp {
    param($Options)
    if ($Options -isnot [Array] -or $Options.Count -gt 16 -or @($Options | Where-Object { $_ -isnot [string] }).Count) { throw 'Daemon security-option types differ.' }
    $entries = @($Options | Where-Object { $_.StartsWith('name=seccomp,',[StringComparison]::Ordinal) })
    if ($entries.Count -ne 1 -or $entries[0] -cne 'name=seccomp,profile=builtin') { throw 'Daemon does not advertise the built-in seccomp default.' }
}
<#
.SYNOPSIS
Captures verified public policy bytes in a fresh private file before any generated Docker work resource exists.
#>
function Initialize-ReadinessSeccomp {
    $path = Join-Path $PSScriptRoot ('../docker/analysis-readiness/seccomp/' + $seccompFile)
    Assert-WorkerUnlinkedPath $path
    if ((Get-Item -LiteralPath $path).Length -gt $seccompMaximum) { throw 'Reviewed seccomp profile exceeds its bound.' }
    $bytes = [IO.File]::ReadAllBytes($path)
    $script:seccompText = Read-ReadinessSeccomp $bytes
    $script:seccompSnapshot = Join-Path $evidenceRoot $seccompFile
    Assert-WorkerUnlinkedPath $seccompSnapshot
    $file = [IO.File]::Open($seccompSnapshot,[IO.FileMode]::CreateNew,[IO.FileAccess]::Write,[IO.FileShare]::None)
    try { $file.Write($bytes); $file.Flush($true) } finally { $file.Dispose() }
    Assert-WorkerPrivatePath $seccompSnapshot
}
<#
.SYNOPSIS
Refuses changed or linked snapshot bytes before the Docker CLI can read a profile for a stopped container.
#>
function Assert-ReadinessSeccompSnapshot {
    Assert-WorkerPrivatePath $seccompSnapshot
    if ((Get-Item -LiteralPath $seccompSnapshot).Length -gt $seccompMaximum) { throw 'Seccomp snapshot exceeds its bound.' }
    [void](Read-ReadinessSeccomp ([IO.File]::ReadAllBytes($seccompSnapshot)))
}
<#
.SYNOPSIS
Persists exact ownership before creation/start and after every terminal/removal transition.
#>
function Save-ReadinessLedger {
    Write-WorkerJson $ledgerPath ([ordered]@{ schemaVersion = 1; jobId = $jobId; nonce = $nonce; policyHash = $policyHash; imageId = $ImageId; sourceHash = $SourceHash; manifestHash = $manifestHash; resources = $resources.ToArray(); unresolved = $unresolved.ToArray() }) $maximumReport
}
<#
.SYNOPSIS
Clamps work and cleanup separately to their one absolute deadline before any dispatch.
#>
function Get-ReadinessBudget {
    param([int]$Requested, [switch]$Cleanup)
    $limit = $finalDeadline
    if ($Cleanup) { if ($null -ne $cleanupDeadline -and $cleanupDeadline -lt $limit) { $limit = $cleanupDeadline } }
    else {
        if ($workDeadline -lt $limit) { $limit = $workDeadline }
        if ($null -ne $caseDeadline -and $caseDeadline -lt $limit) { $limit = $caseDeadline }
    }
    $remaining = [int]($limit - [DateTimeOffset]::UtcNow).TotalMilliseconds
    if ($remaining -le 0) { throw 'The absolute offline-proof deadline expired before launch.' }
    return [pscustomobject]@{ Milliseconds = [Math]::Min($Requested,$remaining); Deadline = $limit }
}
<#
.SYNOPSIS
Uses the unchanged private-client/process primitive and retains only bounded safe command evidence.
#>
function Invoke-ReadinessDocker {
    param([string[]]$Arguments, [int]$Milliseconds = 45000, [switch]$Cleanup, [switch]$AllowFailure)
    if ($Cleanup) {
        if ($script:cleanupCommands -ge $maximumCleanupCommands) { throw 'The reserved cleanup command allowance was exhausted.' }
        $script:cleanupCommands++
    } else {
        if ($script:normalCommands -ge $maximumCommands) { throw 'The finite ordinary command allowance was exhausted.' }
        $script:normalCommands++
    }
    $budget = Get-ReadinessBudget $Milliseconds -Cleanup:$Cleanup
    $watch = [Diagnostics.Stopwatch]::StartNew()
    try {
        $result = Invoke-WorkerDocker -Arguments $Arguments -Milliseconds $budget.Milliseconds -HardDeadline $budget.Deadline -AllowFailure
        $commands.Add([ordered]@{ arguments = $Arguments; exitCode = $result.ExitCode; timedOut = $result.TimedOut; milliseconds = $watch.ElapsedMilliseconds; stdoutBytes = $result.StdoutBytes; stderrBytes = $result.StderrBytes; stdoutTruncated = $result.StdoutTruncated; stderrTruncated = $result.StderrTruncated; stdout = $result.Stdout.Substring(0,[Math]::Min(1024,$result.Stdout.Length)); stderr = $result.Stderr.Substring(0,[Math]::Min(1024,$result.Stderr.Length)) })
    } catch {
        $commands.Add([ordered]@{ arguments = $Arguments; exception = $_.Exception.GetType().FullName; milliseconds = $watch.ElapsedMilliseconds; outcome = 'unconfirmed'; diagnostic = 'Bounded command did not return a complete result; exact ownership remains reserved.' })
        throw
    }
    if (-not $AllowFailure -and ($result.ExitCode -ne 0 -or $result.TimedOut -or $result.StdoutTruncated)) { throw 'An offline Docker operation failed; inspect its bounded evidence.' }
    return $result
}
<#
.SYNOPSIS
Reads public loopback health/capabilities with no proxy, redirects, cookies or mutation.
#>
function Get-ReadinessApp {
    $uri = [Uri]$AppBaseUri
    if (-not $uri.IsAbsoluteUri -or $uri.Scheme -cne 'http' -or $uri.Host -cne '127.0.0.1' -or $uri.UserInfo -or $uri.Query -or $uri.Fragment -or $uri.AbsolutePath -cne '/') { throw 'Only an explicit numeric-loopback application origin is allowed.' }
    $handler = [Net.Http.HttpClientHandler]::new()
    $handler.UseProxy = $false; $handler.AllowAutoRedirect = $false; $handler.UseCookies = $false
    $client = [Net.Http.HttpClient]::new($handler)
    $client.Timeout = [TimeSpan]::FromSeconds(5)
    try {
        $values = @()
        foreach ($path in @('/api/health','/api/agents/runtime')) {
            $remaining = [int]($finalDeadline - [DateTimeOffset]::UtcNow).TotalMilliseconds
            if ($remaining -le 0) { throw 'The final deadline expired before the application comparison request.' }
            $cancel = [Threading.CancellationTokenSource]::new([Math]::Min(5000,$remaining))
            $response = $null
            try {
                $response = $client.GetAsync($AppBaseUri.TrimEnd('/') + $path,[Net.Http.HttpCompletionOption]::ResponseHeadersRead,$cancel.Token).GetAwaiter().GetResult()
                if (-not $response.IsSuccessStatusCode) { throw 'Application comparison request failed.' }
                $stream = $response.Content.ReadAsStreamAsync($cancel.Token).GetAwaiter().GetResult()
                $text = [D9BrokerStreams]::ReadBoundedAsync($stream,65536,$cancel.Token).GetAwaiter().GetResult()
                $values += ($text | ConvertFrom-Json -AsHashtable -Depth 16)
            } finally { if ($response) { $response.Dispose() }; $cancel.Dispose() }
        }
        if ($values[0].status -cne 'ok' -or $values[1].analysisAvailable -ne $false -or $values[1].liveExecutionAvailable -ne $false -or $values[1].implementationAvailable -ne $false) { throw 'The comparison app is unhealthy or advertises real execution.' }
        return [ordered]@{ status = $values[0].status; service = $values[0].service; platform = $values[1].platform; dryRunAvailable = $values[1].dryRunAvailable; analysisAvailable = $values[1].analysisAvailable; liveExecutionAvailable = $values[1].liveExecutionAvailable; implementationAvailable = $values[1].implementationAvailable }
    } finally { $client.Dispose(); $handler.Dispose() }
}
<#
.SYNOPSIS
Inspects only projected metadata, never image/container environment values or personal configuration.
#>
function Get-ReadinessResource {
    param($Resource, [switch]$Cleanup)
    $taskLabels = '{"d9.analysis-readiness.job":{{json (index .Labels "d9.analysis-readiness.job")}},"d9.analysis-readiness.policy":{{json (index .Labels "d9.analysis-readiness.policy")}}}'
    if ($Resource.Kind -ceq 'volume') { $format = '{"Name":{{json .Name}},"Labels":' + $taskLabels + '}' }
    else {
        $taskLabels = '{"d9.analysis-readiness.job":{{json (index .Config.Labels "d9.analysis-readiness.job")}},"d9.analysis-readiness.policy":{{json (index .Config.Labels "d9.analysis-readiness.policy")}},"d9.analysis-readiness.case":{{json (index .Config.Labels "d9.analysis-readiness.case")}},"d9.analysis-readiness.profile":{{json (index .Config.Labels "d9.analysis-readiness.profile")}}}'
        $format = '{"Id":{{json .Id}},"Image":{{json .Image}},"Labels":' + $taskLabels + ',"Config":{"User":{{json .Config.User}},"Entrypoint":{{json .Config.Entrypoint}},"Cmd":{{json .Config.Cmd}},"EnvNames":[{{range $i,$v := .Config.Env}}{{if $i}},{{end}}{{json (index (split $v "=") 0)}}{{end}}]},"HostConfig":{"Init":{{json .HostConfig.Init}},"ReadonlyRootfs":{{json .HostConfig.ReadonlyRootfs}},"Privileged":{{json .HostConfig.Privileged}},"PidMode":{{json .HostConfig.PidMode}},"NetworkMode":{{json .HostConfig.NetworkMode}},"CgroupnsMode":{{json .HostConfig.CgroupnsMode}},"IpcMode":{{json .HostConfig.IpcMode}},"Memory":{{json .HostConfig.Memory}},"MemorySwap":{{json .HostConfig.MemorySwap}},"NanoCpus":{{json .HostConfig.NanoCpus}},"PidsLimit":{{json .HostConfig.PidsLimit}},"Ulimits":{{json .HostConfig.Ulimits}},"CapDrop":{{json .HostConfig.CapDrop}},"CapAdd":{{json .HostConfig.CapAdd}},"Devices":{{json .HostConfig.Devices}},"SecurityOpt":{{json .HostConfig.SecurityOpt}},"LogConfig":{{json .HostConfig.LogConfig}},"Tmpfs":{{json .HostConfig.Tmpfs}}},"Mounts":{{json .Mounts}},"State":{"Running":{{json .State.Running}},"Status":{{json .State.Status}},"ExitCode":{{json .State.ExitCode}},"OOMKilled":{{json .State.OOMKilled}}}}'
    }
    $result = Invoke-ReadinessDocker @($Resource.Kind,'inspect','--format',$format,$Resource.Id) 5000 -Cleanup:$Cleanup -AllowFailure
    if ($result.ExitCode -ne 0 -or $result.TimedOut -or $result.StdoutTruncated) { throw 'Exact readiness resource inspection failed.' }
    return $result.Stdout | ConvertFrom-Json -AsHashtable -Depth 24
}
<#
.SYNOPSIS
Checks immutable ID, image, job, policy and case/profile labels before every resource mutation.
#>
function Assert-ReadinessIdentity {
    param($Resource, $Observed)
    if ($null -eq $Observed -or $Resource.JobId -cne $jobId -or $Resource.PolicyHash -cne $policyHash -or $Observed.Labels[$labels.Job] -cne $jobId -or $Observed.Labels[$labels.Policy] -cne $policyHash) { throw 'Readiness ownership labels do not match; mutation refused.' }
    if ($Resource.Kind -ceq 'volume') { if ($Observed.Name -cne $Resource.Id) { throw 'Exact owned volume name differs.' }; return }
    if ($Resource.Id -cnotmatch '^[a-f0-9]{64}$' -or $Observed.Id -cne $Resource.Id -or $Observed.Image -cne $ImageId -or $Observed.Labels[$labels.Case] -cne $Resource.CaseId -or $Observed.Labels[$labels.Profile] -cne $profiles[$Resource.Profile].Hash) { throw 'Exact container/image/case/profile identity differs; mutation refused.' }
}
<#
.SYNOPSIS
Independently validates the fixed daemon profile, including the sole generated source-volume mount.
#>
function Assert-ReadinessProfile {
    param($Resource, $State)
    Assert-ReadinessIdentity $Resource $State
    $p = $profiles[$Resource.Profile]; $h = $State.HostConfig
    $expectedCmd = @(([string]$p.Seconds + 's'),$executable)
    if ($State.Config.User -cne '65532:65532' -or ($State.Config.Entrypoint -join '|') -cne ($entrypoint -join '|') -or ($State.Config.Cmd -join '|') -cne ($expectedCmd -join '|') -or $h.Init -ne $true -or $h.ReadonlyRootfs -ne $true -or $h.Privileged -or $h.PidMode -or $h.NetworkMode -cne 'none' -or $h.CgroupnsMode -cne 'private' -or $h.IpcMode -cne 'none' -or $h.Memory -ne $p.Memory -or $h.MemorySwap -ne $p.Memory -or $h.NanoCpus -ne $p.Cpu -or $h.PidsLimit -ne $p.Pids) { throw 'Readiness daemon profile differs from the selected fixed budget.' }
    if (@($h.CapDrop).Count -ne 1 -or $h.CapDrop[0] -cne 'ALL' -or @($h.CapAdd | Where-Object { $null -ne $_ }).Count -or @($h.Devices | Where-Object { $null -ne $_ }).Count) { throw 'Readiness privilege policy differs.' }
    Assert-ReadinessSecurity @($h.SecurityOpt)
    $nofile = @($h.Ulimits | Where-Object { $_.Name -ceq 'nofile' -and $_.Soft -eq $p.Nofile -and $_.Hard -eq $p.Nofile })
    if ($nofile.Count -ne 1 -or @($h.Ulimits).Count -ne 1 -or $h.LogConfig.Type -cne 'local' -or $h.LogConfig.Config.'max-size' -cne '64k' -or $h.LogConfig.Config.'max-file' -cne '1' -or $h.LogConfig.Config.compress -cne 'false') { throw 'Descriptor/log limits differ.' }
    $mounted = @($State.Mounts | Where-Object Type -cne 'tmpfs')
    if ($mounted.Count -ne 1 -or $mounted[0].Type -cne 'volume' -or $mounted[0].Name -cne $sourceVolume.Id -or $mounted[0].Destination -cne '/source' -or $mounted[0].RW -ne $Resource.Writable -or $h.Tmpfs.Count -ne 2 -or $h.Tmpfs.'/tmp' -cne ('rw,nosuid,nodev,noexec,size=' + $p.Tmp + ',mode=1777') -or $h.Tmpfs.'/output' -cne 'rw,nosuid,nodev,noexec,size=8388608,mode=1777') { throw 'Unexpected readiness source/scratch mount.' }
    $scratch = @($State.Mounts | Where-Object Type -ceq 'tmpfs')
    if (@($h.Tmpfs.Keys | Where-Object { $_ -cnotin @('/tmp','/output') }).Count -or $scratch.Count -notin @(0,2) -or @($scratch | Where-Object { $_.Destination -cnotin @('/tmp','/output') }).Count -or ($scratch.Count -eq 2 -and @($scratch.Destination | Sort-Object -Unique).Count -ne 2)) { throw 'Unexpected or duplicate tmpfs mount.' }
    $names = @($State.Config.EnvNames)
    if ($names.Count -ne 5 -or @($names | Sort-Object -Unique).Count -ne 5 -or @($names | Where-Object { $_ -cnotin @('PATH','HOME','CODEX_HOME','LANG','LC_ALL') }).Count) { throw 'Unexpected image environment names.' }
    $Resource.SecurityPolicyVerified = $true
}
<#
.SYNOPSIS
Creates a durable generated source-volume intent and validates both create acknowledgement and labels.
#>
function New-ReadinessVolume {
    $resource = [ordered]@{ Kind = 'volume'; Id = 'd9-4ga-' + $jobId + '-source'; JobId = $jobId; PolicyHash = $policyHash; CreateIntent = $true; Removed = $false }
    $resources.Add($resource); Save-ReadinessLedger
    $result = Invoke-ReadinessDocker @('volume','create','--label',($labels.Job + '=' + $jobId),'--label',($labels.Policy + '=' + $policyHash),$resource.Id) -AllowFailure
    $state = Get-ReadinessResource $resource
    Assert-ReadinessIdentity $resource $state
    $script:sourceVolume = $resource
    if ($result.ExitCode -ne 0 -or $result.TimedOut -or $result.Stdout.Trim() -cne $resource.Id) { throw 'Volume acknowledgement is uncertain; exact generated ownership was retained.' }
}
<#
.SYNOPSIS
Recovers only one exact uniquely case-labelled container after a lost creation acknowledgement.
#>
function Find-ReadinessContainer {
    param($Resource, [switch]$Cleanup)
    $result = Invoke-ReadinessDocker @('container','ls','--all','--no-trunc','--filter',('label=' + $labels.Job + '=' + $jobId),'--filter',('label=' + $labels.Case + '=' + $Resource.CaseId),'--format','{{.ID}}') 5000 -Cleanup:$Cleanup
    $ids = @($result.Stdout -split '\r?\n' | Where-Object { $_ })
    if ($ids.Count -ne 1 -or $ids[0] -cnotmatch '^[a-f0-9]{64}$') {
        $identity = 'container-case:' + $Resource.CaseId + ':unresolved-create'
        if (-not $unresolved.Contains($identity)) { $unresolved.Add($identity); Save-ReadinessLedger }
        throw 'Create intent has no unique exact identity; it remains unresolved.'
    }
    $Resource.Id = $ids[0]
    $state = Get-ReadinessResource $Resource -Cleanup:$Cleanup
    Assert-ReadinessIdentity $Resource $state
    Save-ReadinessLedger
}
<#
.SYNOPSIS
Creates only a stopped finite worker; caller data supplies identities, never commands or mounts.
#>
function New-ReadinessContainer {
    param([ValidateSet('baseline','diagnostic')][string]$Profile, [ValidateSet('init','filesystem-positive','filesystem','runtime','startup','lifecycle','namespace','namespace-candidate','configuration-control','configuration-unexpected','configuration-isolation')][string]$Mode)
    if ($Mode -cin $isolationModes -and (-not $IsolationDiagnostics -or $Profile -cne 'baseline')) { throw 'Configuration diagnostics require the exact baseline selection.' }
    if (@($resources | Where-Object { $_.Kind -ceq 'container' -and -not $_.Removed }).Count) { throw 'A previous fixture is unresolved; another container is refused.' }
    if ($customPolicy) { Assert-ReadinessSeccompSnapshot }
    $p = $profiles[$Profile]
    $resource = [ordered]@{ Kind = 'container'; Id = ''; JobId = $jobId; PolicyHash = $policyHash; CaseId = [Guid]::NewGuid().ToString('N'); Profile = $Profile; Mode = $Mode; Writable = ($Mode -cin @('init','filesystem-positive')); CreateIntent = $true; Terminal = $false; Removed = $false }
    $resources.Add($resource); Save-ReadinessLedger
    $cid = Join-Path $evidenceRoot ('create-' + $resource.CaseId + '.cid')
    Assert-WorkerUnlinkedPath $cid
    if (Test-Path -LiteralPath $cid) { throw 'Fresh CID path already exists.' }
    $mount = 'type=volume,src=' + $sourceVolume.Id + ',dst=/source' + $(if ($resource.Writable) { '' } else { ',readonly' })
    $arguments = @('create','--pull=never','--interactive','--init','--cidfile',$cid,'--label',($labels.Job + '=' + $jobId),'--label',($labels.Policy + '=' + $policyHash),'--label',($labels.Case + '=' + $resource.CaseId),'--label',($labels.Profile + '=' + $p.Hash),'--user','65532:65532','--read-only','--cap-drop','ALL','--security-opt','no-new-privileges:true','--network','none','--cgroupns','private','--ipc','none','--memory',[string]$p.Memory,'--memory-swap',[string]$p.Memory,'--cpus',$(if ($Profile -ceq 'baseline') { '0.5' } else { '1' }),'--pids-limit',[string]$p.Pids,'--ulimit',('nofile=' + $p.Nofile + ':' + $p.Nofile),'--log-driver','local','--log-opt','max-size=64k','--log-opt','max-file=1','--log-opt','compress=false','--tmpfs',('/tmp:rw,nosuid,nodev,noexec,size=' + $p.Tmp + ',mode=1777'),'--tmpfs','/output:rw,nosuid,nodev,noexec,size=8388608,mode=1777','--mount',$mount,$ImageId,([string]$p.Seconds + 's'),$executable)
    if ($customPolicy) {
        $imageIndex = [Array]::IndexOf($arguments,$ImageId)
        $arguments = @($arguments[0..($imageIndex - 1)]) + @('--security-opt',('seccomp=' + $seccompSnapshot)) + @($arguments[$imageIndex..($arguments.Count - 1)])
    }
    $result = $null
    try { $result = Invoke-ReadinessDocker $arguments -AllowFailure } catch { }
    $saved = ''
    if (Test-Path -LiteralPath $cid) { Assert-WorkerPrivatePath $cid; if ((Get-Item -LiteralPath $cid).Length -le 128) { $saved = [IO.File]::ReadAllText($cid).Trim() } }
    if ($saved -cmatch '^[a-f0-9]{64}$') { $resource.Id = $saved }
    elseif ($null -ne $result -and $result.Stdout.Trim() -cmatch '^[a-f0-9]{64}$') { $resource.Id = $result.Stdout.Trim() }
    else { Find-ReadinessContainer $resource }
    Save-ReadinessLedger
    $state = Get-ReadinessResource $resource
    Assert-ReadinessProfile $resource $state
    if ($null -eq $result -or $result.ExitCode -ne 0 -or $result.TimedOut -or $saved -cne $resource.Id -or $result.Stdout.Trim() -cne $resource.Id) { throw 'Container acknowledgement was incomplete; only exact cleanup is allowed.' }
    return $resource
}
<#
.SYNOPSIS
Confirms terminal state, exact removal and stream cleanup within one shared thirty-second window.
#>
function Remove-ReadinessResource {
    param($Resource)
    if ($Resource.Removed) { return }
    $previous = $script:cleanupDeadline
    $script:cleanupDeadline = [DateTimeOffset]::UtcNow.AddMilliseconds($cleanupMs)
    if ($null -ne $previous -and $previous -lt $cleanupDeadline) { $script:cleanupDeadline = $previous }
    try {
        if ($Resource.Kind -ceq 'container' -and -not $Resource.Id) { Find-ReadinessContainer $Resource -Cleanup }
        if ($Resource.Kind -ceq 'container' -and $Resource.Terminal -and (Test-ReadinessAbsent $Resource)) {
            Complete-ReadinessAttachment
            $Resource.Removed = $true; Save-ReadinessLedger
            return
        }
        $state = Get-ReadinessResource $Resource -Cleanup
        Assert-ReadinessIdentity $Resource $state
        if ($Resource.Kind -ceq 'container') {
            if ($state.State.Running) {
                $stop = Invoke-ReadinessDocker @('stop','--time','1',$Resource.Id) 5000 -Cleanup -AllowFailure
                if ($stop.ExitCode -ne 0 -or $stop.TimedOut) {
                    $state = Get-ReadinessResource $Resource -Cleanup; Assert-ReadinessIdentity $Resource $state
                    [void](Invoke-ReadinessDocker @('kill','--signal','KILL',$Resource.Id) 5000 -Cleanup)
                }
                $state = Get-ReadinessResource $Resource -Cleanup; Assert-ReadinessIdentity $Resource $state
            }
            if ($state.State.Running) { throw 'Exact container did not reach terminal state.' }
            $Resource.Terminal = $true; Save-ReadinessLedger
        }
        $rm = $null
        try { $rm = Invoke-ReadinessDocker @($Resource.Kind,'rm',$Resource.Id) 5000 -Cleanup -AllowFailure } catch { }
        if (-not (Test-ReadinessAbsent $Resource)) { throw 'Exact removal remains unconfirmed.' }
        Complete-ReadinessAttachment
        $Resource.Removed = $true; Save-ReadinessLedger
        if ($null -eq $rm -or $rm.ExitCode -ne 0 -or $rm.TimedOut) { $observations.Add(@{ check = 'removal-ack-reconciled'; id = $Resource.Id; terminal = $true; exactReachableAbsence = $true }) }
    } finally { $script:cleanupDeadline = $previous }
}
<#
.SYNOPSIS
Requires reachable exact-ID absence and no surviving case label before reconciling a lost removal ACK.
#>
function Test-ReadinessAbsent {
    param($Resource)
    if ($Resource.Kind -ceq 'container') {
        if (-not $Resource.Terminal -or $Resource.Id -cnotmatch '^[a-f0-9]{64}$') { throw 'Absence cannot replace durable terminal identity.' }
        $exact = Invoke-ReadinessDocker @('container','ls','--all','--no-trunc','--filter',('id=' + $Resource.Id),'--format','{{.ID}}') 5000 -Cleanup
        if ($exact.Stdout.Trim()) { return $false }
        $case = Invoke-ReadinessDocker @('container','ls','--all','--no-trunc','--filter',('label=' + $labels.Job + '=' + $jobId),'--filter',('label=' + $labels.Case + '=' + $Resource.CaseId),'--format','{{.ID}}') 5000 -Cleanup
        return -not $case.Stdout.Trim()
    }
    $remaining = Invoke-ReadinessDocker @('volume','ls','--filter',('label=' + $labels.Job + '=' + $jobId),'--filter',('label=' + $labels.Policy + '=' + $policyHash),'--format','{{.Name}}') 5000 -Cleanup
    return @($remaining.Stdout -split '\r?\n' | Where-Object { $_ -ceq $Resource.Id }).Count -eq 0
}
<#
.SYNOPSIS
Completes an attachment handle exactly once, retaining the caller's absolute cleanup deadline.
#>
function Complete-ReadinessAttachment {
    if ($null -ne $activeCommand) {
        $owned = $activeCommand; $script:activeCommand = $null
        $budget = Get-ReadinessBudget 5000 -Cleanup
        [void](Complete-WorkerProcess $owned $budget.Milliseconds $budget.Deadline)
    }
}
<#
.SYNOPSIS
Builds the complete opaque request; the worker receives no paths, model settings or user content.
#>
function New-ReadinessInput {
    param([string]$Profile, [string]$Mode)
    return [ordered]@{ protocolVersion = 1; jobId = $jobId; nonce = $nonce; profile = $Profile; profileHash = $profiles[$Profile].Hash; manifestHash = $manifestHash; mode = $Mode }
}
<#
.SYNOPSIS
Rejects malformed, duplicate, oversized, stale or authority-granting report envelopes.
#>
function Read-ReadinessReport {
    param([string]$Text, $InputContract)
    Assert-ReadinessJson $Text
    $fields = @('type','protocolVersion','profileVersion','jobId','nonce','profile','profileHash','mode','manifestHash','packageSha256','cliVersion','observed','checks','measurements','providerVerified','realExecutionEnabled','safeForUnattendedExecution','offlineReady')
    $value = ConvertFrom-WorkerJson $Text.Trim() $fields 65536
    if ($value.Count -ne $fields.Count -or $value.type -cne 'readiness' -or $value.protocolVersion -isnot [long] -or $value.protocolVersion -ne 1 -or $value.profileVersion -isnot [long] -or $value.profileVersion -ne 1 -or $value.packageSha256 -isnot [string] -or $value.packageSha256 -cne $packageHash -or $value.manifestHash -isnot [string] -or $value.manifestHash -cnotmatch '^[a-f0-9]{64}$' -or $value.cliVersion -isnot [string] -or $value.cliVersion.Length -gt 256 -or $value.measurements -isnot [Collections.IDictionary]) { throw 'Offline report format/package binding differs.' }
    foreach ($field in @('jobId','nonce','profile','profileHash','mode')) { if ($value[$field] -isnot [string] -or $value[$field] -cne $InputContract[$field]) { throw 'Offline report identity differs from the exact request.' } }
    if ($InputContract.mode -ceq 'init') { if ($value.manifestHash -ceq ('0' * 64)) { throw 'Fixture manifest was not established.' } }
    elseif ($value.manifestHash -cne $InputContract.manifestHash) { throw 'Generated fixture manifest changed.' }
    foreach ($field in @('providerVerified','realExecutionEnabled','safeForUnattendedExecution','offlineReady')) { if ($value[$field] -isnot [bool] -or $value[$field]) { throw 'An offline probe attempted to grant unsupported authority.' } }
    $names = @('package','filesystem','localConfig','nestedSandbox','environment')
    if ($value.checks -isnot [Collections.IDictionary] -or $value.checks.Count -ne $names.Count -or @($value.checks.Keys | Where-Object { $_ -cnotin $names }).Count) { throw 'Offline check set differs.' }
    foreach ($name in $names) {
        $check = $value.checks[$name]
        if ($check -isnot [Collections.IDictionary] -or $check.Count -ne 2 -or @($check.Keys | Where-Object { $_ -cnotin @('state','reason') }).Count -or $check.state -isnot [string] -or $check.state -cnotin @('passed','failed','unverified') -or $check.reason -isnot [string] -or $check.reason.Length -gt 2048) { throw 'Offline check state is malformed.' }
    }
    return $value
}
<#
.SYNOPSIS
Rejects duplicate properties at every nesting level, with fixed depth/node/byte bounds.
#>
function Assert-ReadinessJson {
    param([string]$Text)
    if ([Text.Encoding]::UTF8.GetByteCount($Text) -gt 65536) { throw 'Readiness JSON exceeds its byte bound.' }
    $document = [Text.Json.JsonDocument]::Parse($Text)
    try {
        $nodes = [Collections.Generic.Stack[object]]::new()
        $nodes.Push(@($document.RootElement,0)); $count = 0
        while ($nodes.Count) {
            $current = $nodes.Pop(); $element = $current[0]; $depth = [int]$current[1]; $count++
            if ($depth -gt 24 -or $count -gt 10000) { throw 'Readiness JSON exceeds its depth/node bound.' }
            if ($element.ValueKind -eq [Text.Json.JsonValueKind]::Object) {
                $keys = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
                foreach ($property in $element.EnumerateObject()) { if (-not $keys.Add($property.Name)) { throw 'Duplicate nested readiness property.' }; $nodes.Push(@($property.Value,($depth + 1))) }
            } elseif ($element.ValueKind -eq [Text.Json.JsonValueKind]::Array) { foreach ($value in $element.EnumerateArray()) { $nodes.Push(@($value,($depth + 1))) } }
        }
    } finally { $document.Dispose() }
}
<#
.SYNOPSIS
Validates actual kernel limits and same-UID source ownership independently of accepted daemon flags.
#>
function Assert-ReadinessObserved {
    param($Value, $Resource)
    $o = $Value.observed; $p = $profiles[$Resource.Profile]
    $fields = @('memoryMax','memorySwapMax','cpuMax','pidsMax','nofile','uid','capEff','noNewPrivs','interfaces','tmpBytes','outputBytes','profileMatches','sourceReadOnly','sourceOwnerUid','sourceOwnerGid','mountFlags','environmentNames')
    if ($o -isnot [Collections.IDictionary] -or $o.Count -ne $fields.Count -or @($o.Keys | Where-Object { $_ -cnotin $fields }).Count) { throw 'Kernel observation fields differ from the fixed safe report.' }
    foreach ($key in @('memoryMax','memorySwapMax','cpuMax','pidsMax','capEff')) { if ($o[$key] -isnot [string]) { throw 'Kernel text measurement has the wrong JSON type.' } }
    foreach ($key in @('nofile','uid','noNewPrivs','tmpBytes','outputBytes','sourceOwnerUid','sourceOwnerGid')) { if ($o[$key] -isnot [long]) { throw 'Kernel numeric measurement has the wrong JSON type.' } }
    foreach ($key in @('interfaces','mountFlags','environmentNames')) { if ($o[$key] -isnot [Array] -or @($o[$key]).Count -gt 64 -or @($o[$key] | Where-Object { $_ -isnot [string] -or $_.Length -gt 128 }).Count) { throw 'Kernel array measurement has the wrong JSON type.' } }
    if ($o.profileMatches -isnot [bool] -or $o.sourceReadOnly -isnot [bool] -or @($o.mountFlags | Where-Object { $_ -cin @('ro','rw') }).Count -ne 1 -or (($o.mountFlags -ccontains 'ro') -ne $o.sourceReadOnly)) { throw 'Kernel mount/profile measurements are malformed.' }
    if ($null -eq $o -or $o.memoryMax -cne [string]$p.Memory -or $o.memorySwapMax -cne '0' -or $o.cpuMax -cne $p.CpuMax -or $o.pidsMax -cne [string]$p.Pids -or $o.nofile -ne $p.Nofile -or $o.uid -ne 65532 -or $o.capEff -cne '0000000000000000' -or $o.noNewPrivs -ne 1 -or @($o.interfaces).Count -ne 1 -or $o.interfaces[0] -cne 'lo' -or $o.tmpBytes -ne $p.Tmp -or $o.outputBytes -ne 8388608 -or $o.sourceOwnerUid -ne 65532 -or $o.sourceOwnerGid -ne 65532 -or $o.sourceReadOnly -isnot [bool] -or $o.sourceReadOnly -eq $Resource.Writable) { throw 'Actual resource/source boundary does not match the labelled profile.' }
    if (@($o.environmentNames | Where-Object { $_ -cnotin @('PATH','HOME','CODEX_HOME','LANG','LC_ALL','HOSTNAME') }).Count) { throw 'Unexpected runtime environment name.' }
    if ($Value.checks.environment.state -cne 'passed') { throw 'Generated environment boundary was not established.' }
}
<#
.SYNOPSIS
Requires attachment completion to match the exact daemon-owned terminal container result.
#>
function Assert-ReadinessExit {
    param($Output, $State)
    if ($Output.ExitCode -notin @(0,2) -or $State.State.Running -or $State.State.ExitCode -ne $Output.ExitCode) { throw 'Attachment and exact terminal container results do not agree.' }
}
<#
.SYNOPSIS
Validates diagnostic-only namespace evidence without attributing a denial or granting readiness.
#>
function Assert-ReadinessNamespace {
    param($Value, [bool]$Candidate = $false)
    $metadataBytes = 2048
    $reasonCharacters = 2048
    $childBytes = 4096
    $diagnosticBytes = 1024
    $maximumErrno = 4095
    $maximumExitCode = 255
    $data = $Value.measurements.namespaceDiagnostics
    if ($null -eq $data -or @($data.Keys | Where-Object { $_ -cnotin @('schemaVersion','securityPolicyChanged','parentUnchanged','kernel','attempts','attribution') }).Count -or @($data.attribution.Keys | Where-Object { $_ -cnotin @('state','reason') }).Count) { throw 'Namespace diagnostic contains unknown properties.' }
    if ($null -eq $data -or $data.Count -ne 6 -or $data.parentUnchanged -isnot [bool] -or -not $data.parentUnchanged -or $data.schemaVersion -isnot [long] -or $data.schemaVersion -ne 1 -or $data.securityPolicyChanged -isnot [bool] -or $data.securityPolicyChanged -ne $Candidate -or $data.attribution.Count -ne 2 -or $data.attribution.state -cne 'unverified' -or $data.attribution.reason -isnot [string] -or $data.attribution.reason.Length -gt $reasonCharacters) { throw 'Namespace diagnostic policy context differs or attempted to claim an identified cause.' }
    $names = @('kernelRelease','maxUserNamespaces','maxMountNamespaces','unprivilegedUsernsClone','apparmorRestrictUserns','apparmorEnabled','lsmLabel','uidMap','gidMap','seccomp','noNewPrivs','capEff')
    if ($data.kernel.Count -ne $names.Count -or @($data.kernel.Keys | Where-Object { $_ -cnotin $names }).Count) { throw 'Namespace metadata set differs.' }
    foreach ($name in $names) {
        $field = $data.kernel[$name]
        if ($null -ne $field -and @($field.Keys | Where-Object { $_ -cnotin @('state','value') }).Count) { throw 'Namespace metadata contains unknown properties.' }
        if ($null -eq $field -or $field.Count -ne 2 -or $field.state -cnotin @('observed','unavailable') -or ($field.state -ceq 'observed' -and ($field.value -isnot [string] -or [Text.Encoding]::UTF8.GetByteCount($field.value) -gt $metadataBytes)) -or ($field.state -ceq 'unavailable' -and $null -ne $field.value)) { throw 'Namespace metadata is malformed or unavailable data was invented.' }
    }
    if ($Candidate -and ($data.kernel.seccomp.state -cne 'observed' -or $data.kernel.seccomp.value -cne '2')) { throw 'Candidate namespace process did not observe active seccomp filtering.' }
    $operations = @('unshare-user','unshare-user-mount','bwrap-user-mount')
    if (@($data.attempts).Count -ne $operations.Count) { throw 'Namespace operation set differs.' }
    for ($index = 0; $index -lt $operations.Count; $index++) {
        $attempt = $data.attempts[$index]
        if (@($attempt.Keys | Where-Object { $_ -cnotin @('operation','success','errno','exitCode','stdoutBytes','stderrBytes','stderrPrefix') }).Count) { throw 'Namespace outcome contains unknown properties.' }
        if ($attempt.Count -ne 7 -or $attempt.operation -cne $operations[$index] -or $attempt.success -isnot [bool] -or $attempt.exitCode -isnot [long] -or $attempt.exitCode -lt 0 -or $attempt.exitCode -gt $maximumExitCode -or $attempt.stdoutBytes -isnot [long] -or $attempt.stderrBytes -isnot [long] -or $attempt.stdoutBytes -lt 0 -or $attempt.stdoutBytes -gt $childBytes -or $attempt.stderrBytes -lt 0 -or $attempt.stderrBytes -gt $childBytes -or $attempt.stderrPrefix -isnot [string] -or [Text.Encoding]::UTF8.GetByteCount($attempt.stderrPrefix) -gt $diagnosticBytes) { throw 'Namespace outcome is malformed or exceeds its bound.' }
        if ($index -lt 2) {
            if ($attempt.exitCode -ne 0 -or ($attempt.success -and $null -ne $attempt.errno) -or (-not $attempt.success -and ($attempt.errno -isnot [long] -or $attempt.errno -lt 1 -or $attempt.errno -gt $maximumErrno))) { throw 'Raw namespace errno is inconsistent.' }
        } elseif ($null -ne $attempt.errno -or $attempt.success -ne ($attempt.exitCode -eq 0)) { throw 'Bubblewrap exit status was confused with a syscall errno.' }
    }
    if ($Value.checks.nestedSandbox.state -ceq 'passed') { throw 'Namespace diagnostics cannot establish the complete Codex sandbox.' }
}
<#
.SYNOPSIS
Requires typed and complete local evidence for success while preserving explicit NOT_READY observations.
#>
function Assert-ReadinessIsolation {
    param($Report, [int]$ExitCode)
    $m = $Report.measurements
    $booleans = @('scratchWritable','externalRoutesAbsent','configUnchanged','provenanceValidated')
    if ($Report.mode -ceq 'configuration-isolation') { $booleans += @('configurationImmutable','writeDenied','renameDenied','deleteDenied','replacementDenied','installationLinkProtected','installationStateWritten') }
    if ($Report.mode -ceq 'configuration-unexpected') { $booleans += @('generatedUnexpectedObserved','unexpectedLayerRejected','unexpectedSettingsRejected') }
    $fields = $booleans + @('configSha256','layerCount','originCount','failureStep')
    if (@($m.Keys | Where-Object { $_ -cnotin $fields }).Count) { throw 'Configuration report contains an unexpected measurement.' }
    foreach ($name in $booleans) {
        if (($m.Contains($name) -and $m[$name] -isnot [bool]) -or ($ExitCode -eq 0 -and $m[$name] -ne $true)) { throw 'Configuration report contains an incomplete or non-boolean observation.' }
    }
    if (($m.Contains('configSha256') -and ($m.configSha256 -isnot [string] -or $m.configSha256 -cnotmatch '^[a-f0-9]{64}$')) -or ($ExitCode -eq 0 -and -not $m.Contains('configSha256'))) { throw 'Configuration report is missing its exact fixture digest.' }
    foreach ($name in @('layerCount','originCount')) {
        if (($null -ne $m[$name] -and ($m[$name] -isnot [long] -or $m[$name] -lt 0)) -or ($ExitCode -eq 0 -and ($null -eq $m[$name] -or $m[$name] -lt 1))) { throw 'Configuration report contains an invalid count.' }
    }
    $requiredState = if ($ExitCode -eq 0) { 'passed' } else { 'failed' }
    if ($Report.checks.localConfig.state -cne $requiredState -or $Report.checks.nestedSandbox.state -cne 'unverified') { throw 'Configuration report claimed an unsupported result.' }
    if ($ExitCode -eq 0 -and $m.Contains('failureStep')) { throw 'A successful configuration report contains a failure.' }
    if ($ExitCode -eq 2 -and $m.failureStep -cnotin @('package','version','selection','scratch','fixture','network','filesystem','installation-state','launch','initialize','read','shutdown','provenance')) { throw 'Configuration failure lacks a fixed diagnostic stage.' }
}
<#
.SYNOPSIS
Runs one fixed probe and cleans it before allowing another fixture to start.
#>
function Invoke-ReadinessCase {
    param([string]$Profile, [string]$Mode)
    $script:caseDeadline = [DateTimeOffset]::UtcNow.AddSeconds($profiles[$Profile].Seconds + 45)
    $resource = $null
    try {
        $resource = New-ReadinessContainer $Profile $Mode
        $inputContract = New-ReadinessInput $Profile $Mode
        $text = $inputContract | ConvertTo-Json -Compress
        if ([Text.Encoding]::UTF8.GetByteCount($text) -gt 4096) { throw 'Opaque readiness input exceeded its bound.' }
        $state = Get-ReadinessResource $resource; Assert-ReadinessProfile $resource $state
        $budget = Get-ReadinessBudget (($profiles[$Profile].Seconds + 2) * 1000)
        $script:activeCommand = Start-WorkerProcess $workerDocker.Path (@('--config',$workerDocker.Config,'--host',$workerPolicy.DockerHost,'start','--attach','--interactive',$resource.Id)) $evidenceRoot $text -HardDeadline $budget.Deadline
        $owned = $activeCommand; $script:activeCommand = $null
        $output = Complete-WorkerProcess $owned $budget.Milliseconds $budget.Deadline
        $state = Get-ReadinessResource $resource; Assert-ReadinessProfile $resource $state
        if ($state.State.Running) { throw 'Probe returned before its owned container was terminal.' }
        if ($output.TimedOut -or $state.State.OOMKilled -or $state.State.ExitCode -in @(124,137,143)) {
            $script:notReady = $true
            $stderr = if ($Mode -cnotin $isolationModes) { $output.Stderr.Substring(0,[Math]::Min(2048,$output.Stderr.Length)) } else { '' }
            $observations.Add(@{ profile = $Profile; mode = $Mode; state = 'NOT_READY'; reason = 'The labelled finite resource/lifetime budget was insufficient.'; exitCode = $state.State.ExitCode; oomKilled = $state.State.OOMKilled; stderr = $stderr })
            return $null
        }
        if ($output.StdoutTruncated -or $output.StderrTruncated) { throw 'Probe output was malformed or truncated.' }
        Assert-ReadinessExit $output $state
        $reportText = $output.Stdout
        if ($Mode -ceq 'lifecycle') {
            $lines = @($output.Stdout -split '\r?\n' | Where-Object { $_ })
            if ($lines.Count -ne 13) { throw 'Natural lifecycle output is incomplete.' }
            for ($tick = 0; $tick -lt 12; $tick++) { [void](Assert-ReadinessHeartbeat $lines[$tick] $inputContract $tick) }
            $reportText = $lines[12]
            $observations.Add(@{ check = 'finite-natural-lifecycle'; state = 'passed'; heartbeatTicks = 12; outerTimeoutSeconds = 28; outerTimeoutTriggered = $false; codexDescendantsVerified = $false })
        }
        $value = Read-ReadinessReport $reportText $inputContract
        Assert-ReadinessObserved $value $resource
        if ($Mode -cin @('namespace','namespace-candidate')) { Assert-ReadinessNamespace $value ([bool]$customPolicy) }
        if ($Mode -cin $isolationModes) { Assert-ReadinessIsolation $value $output.ExitCode }
        if ($value.checks.filesystem.state -ceq 'failed') { throw 'Generated filesystem proof failed.' }
        if ($Mode -cin @('init','filesystem-positive','filesystem') -and $value.checks.filesystem.state -cne 'passed') { throw 'Required generated filesystem proof is incomplete.' }
        if ($Mode -ceq 'init') { $script:manifestHash = $value.manifestHash; Save-ReadinessLedger }
        if ($output.ExitCode -eq 2 -or ($Mode -ceq 'runtime' -and $value.checks.package.state -cne 'passed') -or ($Mode -ceq 'startup' -and ($value.checks.localConfig.state -cne 'passed' -or $value.checks.nestedSandbox.state -cne 'passed'))) { $script:notReady = $true }
        $observations.Add(@{ profile = $Profile; mode = $Mode; exitCode = $output.ExitCode; report = $value })
        return $value
    } finally {
        if ($null -ne $resource) { try { Remove-ReadinessResource $resource } catch { $cleanupFailures.Add($resource.CaseId + ': exact cleanup failed; ' + $_.Exception.GetType().FullName); throw } }
        $script:caseDeadline = $null
    }
}
<#
.SYNOPSIS
Checks identity-bound finite heartbeat ticks without treating them as Codex descendant evidence.
#>
function Get-ReadinessTicks {
    param($Resource, $InputContract)
    $output = Invoke-ReadinessDocker @('logs','--tail','16',$Resource.Id) 5000
    $ticks = [Collections.Generic.HashSet[int]]::new()
    foreach ($line in ($output.Stdout -split '\r?\n' | Where-Object { $_ })) {
        $value = Assert-ReadinessHeartbeat $line $InputContract
        [void]$ticks.Add([int]$value.tick)
    }
    return $ticks.Count
}
<#
.SYNOPSIS
Validates one finite heartbeat without accepting worker-selected timing or process options.
#>
function Assert-ReadinessHeartbeat {
    param([string]$Text, $InputContract, [int]$ExpectedTick = -1)
    Assert-ReadinessJson $Text
    $value = ConvertFrom-WorkerJson $Text @('type','protocolVersion','jobId','nonce','profile','profileHash','mode','manifestHash','tick') 65536
    if ($value.Count -ne 9 -or $value.type -cne 'heartbeat' -or $value.protocolVersion -isnot [long] -or $value.protocolVersion -ne 1 -or $value.tick -isnot [long] -or $value.tick -lt 0 -or $value.tick -gt 11 -or ($ExpectedTick -ge 0 -and $value.tick -ne $ExpectedTick)) { throw 'Lifecycle heartbeat differs from the fixed seam.' }
    foreach ($key in @('jobId','nonce','profile','profileHash','mode','manifestHash')) { if ($value[$key] -isnot [string] -or $value[$key] -cne $InputContract[$key]) { throw 'Lifecycle heartbeat identity differs.' } }
    return $value
}
<#
.SYNOPSIS
Tests cancellation or loss of an owned Docker client while the trusted outer driver survives.
#>
function Test-ReadinessLifecycle {
    param([switch]$CrashLauncher, [switch]$TimeoutLauncher)
    $script:caseDeadline = [DateTimeOffset]::UtcNow.AddSeconds(45)
    $resource = $null
    try {
        $resource = New-ReadinessContainer 'baseline' 'lifecycle'
        $inputContract = New-ReadinessInput 'baseline' 'lifecycle'
        $state = Get-ReadinessResource $resource; Assert-ReadinessProfile $resource $state
        $budget = Get-ReadinessBudget 28000
        $script:activeCommand = Start-WorkerProcess $workerDocker.Path (@('--config',$workerDocker.Config,'--host',$workerPolicy.DockerHost,'start','--attach','--interactive',$resource.Id)) $evidenceRoot ($inputContract | ConvertTo-Json -Compress) -HardDeadline $budget.Deadline
        $ready = $false
        for ($poll = 0; $poll -lt 8; $poll++) {
            $state = Get-ReadinessResource $resource; Assert-ReadinessIdentity $resource $state
            if (-not $state.State.Running) { throw 'Lifecycle fixture exited before the ownership test.' }
            if ((Get-ReadinessTicks $resource $inputContract) -ge 2) { $ready = $true; break }
            Start-Sleep -Milliseconds 200
        }
        if (-not $ready) { throw 'Finite lifecycle ticks were not observed.' }
        if ($CrashLauncher -or $TimeoutLauncher) {
            if ($activeCommand.Process.HasExited) { throw 'The launcher was already terminal; crash evidence is inconclusive.' }
            if ($CrashLauncher) { $activeCommand.Process.Kill($true) }
            $owned = $activeCommand; $script:activeCommand = $null
            $limit = [DateTimeOffset]::UtcNow.AddSeconds(2)
            if ($caseDeadline -lt $limit) { $limit = $caseDeadline }
            $closed = Complete-WorkerProcess $owned $(if ($TimeoutLauncher) { 100 } else { 1000 }) $limit
            if ($TimeoutLauncher -and -not $closed.TimedOut) { throw 'The owned launcher did not exercise the requested finite timeout.' }
            $state = Get-ReadinessResource $resource; Assert-ReadinessIdentity $resource $state
            if (-not $state.State.Running) { throw 'The daemon fixture did not survive the launcher-only crash.' }
            $disk = ConvertFrom-WorkerJson ([IO.File]::ReadAllText($ledgerPath)) @('schemaVersion','jobId','nonce','policyHash','imageId','sourceHash','manifestHash','resources','unresolved') $maximumReport
            $saved = @($disk.resources | Where-Object { $_.Id -ceq $resource.Id })
            if ($disk.jobId -cne $jobId -or $disk.policyHash -cne $policyHash -or $saved.Count -ne 1) { throw 'Durable recovery authority differs.' }
            Assert-ReadinessIdentity $saved[0] $state
        }
        Remove-ReadinessResource $resource
        $observations.Add(@{ check = $(if ($CrashLauncher) { 'launcher-crash-cleanup' } elseif ($TimeoutLauncher) { 'owned-launcher-timeout-cleanup' } else { 'cancellation-cleanup' }); state = 'passed'; exactTerminalRemoval = $true; outerDriverSurvived = $true; codexDescendantsVerified = $false; wholeControllerDeathVerified = $false })
    } finally {
        if ($null -ne $resource -and -not $resource.Removed) { try { Remove-ReadinessResource $resource } catch { $cleanupFailures.Add($resource.CaseId + ': lifecycle cleanup failed'); throw } }
        $script:caseDeadline = $null
    }
}
<#
.SYNOPSIS
Verifies the immutable image's safe metadata before allocating any generated work volume.
#>
function Assert-ReadinessImage {
    $format = '{"Id":{{json .Id}},"Os":{{json .Os}},"Architecture":{{json .Architecture}},"User":{{json .Config.User}},"Entrypoint":{{json .Config.Entrypoint}},"Cmd":{{json .Config.Cmd}},"Volumes":{{json .Config.Volumes}},"Labels":{"protocol":{{json (index .Config.Labels "d9.analysis-readiness.protocol")}},"version":{{json (index .Config.Labels "d9.analysis-readiness.runtime-version")}},"package":{{json (index .Config.Labels "d9.analysis-readiness.runtime-sha256")}},"source":{{json (index .Config.Labels "d9.analysis-readiness.source-sha256")}}}}'
    $result = Invoke-ReadinessDocker @('image','inspect','--format',$format,$ImageId)
    $value = $result.Stdout | ConvertFrom-Json -AsHashtable -Depth 16
    if ($value.Id -cne $ImageId -or $value.Os -cne 'linux' -or $value.Architecture -cne 'amd64' -or $value.User -cne '65532:65532' -or ($value.Entrypoint -join '|') -cne ($entrypoint -join '|') -or ($value.Cmd -join '|') -cne ('28s|' + $executable) -or $value.Volumes.Count -gt 0 -or $value.Labels.protocol -cne '1' -or $value.Labels.version -cne '0.162.1' -or $value.Labels.package -cne $packageHash -or $value.Labels.source -cne $SourceHash) { throw 'The selected image does not match the reviewed offline runtime/source identity.' }
}
<#
.SYNOPSIS
Exercises fixed protocol, deadlines, private paths and cleanup ambiguity without Docker or HTTP.
#>
function Test-ReadinessHost {
    $selection = $customPolicy
    $script:customPolicy = $false
    $checks = [Collections.Generic.List[string]]::new()
    $inputContract = New-ReadinessInput 'baseline' 'filesystem'
    $fake = [ordered]@{ type = 'readiness'; protocolVersion = 1; profileVersion = 1; jobId = $jobId; nonce = $nonce; profile = 'baseline'; profileHash = $profiles.baseline.Hash; mode = 'filesystem'; manifestHash = $manifestHash; packageSha256 = $packageHash; cliVersion = ''; observed = @{}; checks = @{}; measurements = @{}; providerVerified = $false; realExecutionEnabled = $false; safeForUnattendedExecution = $false; offlineReady = $false }
    foreach ($name in @('package','filesystem','localConfig','nestedSandbox','environment')) { $fake.checks[$name] = @{ state = 'unverified'; reason = 'Generated fixture only.' } }
    [void](Read-ReadinessReport ($fake | ConvertTo-Json -Depth 12 -Compress) $inputContract)
    foreach ($field in @('jobId','nonce','profileHash','manifestHash','providerVerified','offlineReady')) {
        $copy = $fake | ConvertTo-Json -Depth 12 | ConvertFrom-Json -AsHashtable
        $copy[$field] = if ($field -cin @('providerVerified','offlineReady')) { $true } else { 'wrong' }
        $refused = $false; try { [void](Read-ReadinessReport ($copy | ConvertTo-Json -Depth 12 -Compress) $inputContract) } catch { $refused = $true }
        if (-not $refused) { throw 'Wrong or authority-granting report was accepted.' }
    }
    foreach ($text in @('{"type":"x","type":"x"}','[]',('{"type":"' + ('x' * 65536) + '"}'))) { $refused = $false; try { [void](Read-ReadinessReport $text $inputContract) } catch { $refused = $true }; if (-not $refused) { throw 'Malformed report was accepted.' } }
    $nested = ($fake | ConvertTo-Json -Depth 12 -Compress).Replace('"state":"unverified"','"state":"unverified","state":"passed"')
    $refused = $false; try { [void](Read-ReadinessReport $nested $inputContract) } catch { $refused = $true }
    if (-not $refused) { throw 'Nested duplicate state was accepted.' }
    $fake.protocolVersion = '1'
    $refused = $false; try { [void](Read-ReadinessReport ($fake | ConvertTo-Json -Depth 12 -Compress) $inputContract) } catch { $refused = $true }
    $fake.protocolVersion = 1
    if (-not $refused) { throw 'String protocol version was accepted.' }
    $checks.Add('PASS: exact opaque identity, duplicate/unknown/oversize report bounds and false execution authority.')
    if ($IsolationDiagnostics) {
        $fake.mode = 'configuration-isolation'
        $fake.checks.localConfig.state = 'passed'
        $fake.measurements = @{ scratchWritable=$true; externalRoutesAbsent=$true; configUnchanged=$true; provenanceValidated=$true; configurationImmutable=$true; writeDenied=$true; renameDenied=$true; deleteDenied=$true; replacementDenied=$true; installationLinkProtected=$true; installationStateWritten=$true; configSha256=('a' * 64); layerCount=[long]2; originCount=[long]3 }
        Assert-ReadinessIsolation $fake 0
        $fake.measurements.Remove('installationStateWritten')
        $refused = $false; try { Assert-ReadinessIsolation $fake 0 } catch { $refused = $true }
        if (-not $refused) { throw 'Incomplete configuration isolation evidence was accepted.' }
        $fake.checks.localConfig.state = 'failed'
        $fake.measurements = @{ failureStep='initialize'; configUnchanged=$true; configurationImmutable=$true }
        Assert-ReadinessIsolation $fake 2
        $fake.measurements.failureStep = 'unreviewed child response'
        $refused = $false; try { Assert-ReadinessIsolation $fake 2 } catch { $refused = $true }
        if (-not $refused) { throw 'Free-form configuration failure detail was accepted.' }
        $checks.Add('PASS: isolation success needs complete evidence; fixed partial startup failure stays NOT_READY.')
    }
    $oldDeadline = $script:caseDeadline; $script:caseDeadline = [DateTimeOffset]::UtcNow.AddSeconds(-1)
    $refused = $false; try { [void](Get-ReadinessBudget 1000) } catch { $refused = $true }
    $script:caseDeadline = $oldDeadline
    if (-not $refused) { throw 'Expired case budget was accepted.' }
    $marker = Join-Path $evidenceRoot 'expired-marker'
    $pwsh = Join-Path $PSHOME 'pwsh.exe'
    $code = "[IO.File]::WriteAllText('" + $marker.Replace("'","''") + "','unexpected')"
    $refused = $false; try { [void](Start-WorkerProcess $pwsh @('-NoLogo','-NoProfile','-Command',$code) $evidenceRoot -HardDeadline ([DateTimeOffset]::UtcNow.AddSeconds(-1))) } catch { $refused = $true }
    if (-not $refused -or (Test-Path -LiteralPath $marker)) { throw 'Expired deadline launched a process.' }
    $script:dispatches = 0
    function Invoke-WorkerDocker {
        param([string[]]$Arguments,[int]$Milliseconds,[DateTimeOffset]$HardDeadline,[switch]$AllowFailure)
        $script:dispatches++
        return @{ ExitCode = 0; TimedOut = $false; Stdout = ''; Stderr = ''; StdoutBytes = 0; StderrBytes = 0; StdoutTruncated = $false; StderrTruncated = $false }
    }
    $script:caseDeadline = [DateTimeOffset]::UtcNow.AddSeconds(-1)
    $refused = $false; try { [void](Invoke-ReadinessDocker @('expired-must-not-dispatch')) } catch { $refused = $true }
    $script:caseDeadline = $oldDeadline
    if (-not $refused -or $dispatches -ne 0) { throw 'Expired Docker wrapper dispatched a command.' }
    $script:normalCommands = $maximumCommands
    $refused = $false; try { [void](Invoke-ReadinessDocker @('ordinary-budget-exhausted')) } catch { $refused = $true }
    [void](Invoke-ReadinessDocker @('reserved-cleanup-fixture') -Cleanup)
    if (-not $refused -or $dispatches -ne 1) { throw 'Ordinary exhaustion blocked reserved cleanup or dispatched ordinary work.' }
    $script:normalCommands = 0; $script:cleanupCommands = 0; $commands.Clear()
    $checks.Add('PASS: expired wrapper/child deadlines refuse launch and cleanup has an independent command reserve.')
    $owned = Start-WorkerProcess $pwsh @('-NoLogo','-NoProfile','-Command','$b=[byte[]]::new(8192);for($i=0;$i -lt 32;$i++){[Console]::OpenStandardOutput().Write($b);[Console]::OpenStandardError().Write($b)}') $evidenceRoot
    $capture = Complete-WorkerProcess $owned 10000 ([DateTimeOffset]::UtcNow.AddSeconds(15))
    if ($capture.ExitCode -ne 0 -or $capture.StdoutBytes -ne 262144 -or $capture.StderrBytes -ne 262144 -or -not $capture.StdoutTruncated -or -not $capture.StderrTruncated) { throw 'Bounded independent stream capture failed.' }
    $owned = Start-WorkerProcess $pwsh @('-NoLogo','-NoProfile','-Command','Start-Sleep -Seconds 3') $evidenceRoot
    $capture = Complete-WorkerProcess $owned 100 ([DateTimeOffset]::UtcNow.AddSeconds(2))
    if (-not $capture.TimedOut) { throw 'The actual owned timeout was not exercised.' }
    $checks.Add('PASS: both streams drain within64KiB caps and an actual stalled child reaches its finite timeout.')
    $resource = @{ Kind = 'container'; Id = 'a' * 64; JobId = $jobId; PolicyHash = $policyHash; CaseId = 'b' * 32; Profile = 'baseline'; Writable = $false; Terminal = $true; Removed = $false }
    $state = @{ Id = $resource.Id; Image = $ImageId; Labels = @{ $labels.Job = $jobId; $labels.Policy = $policyHash; $labels.Case = $resource.CaseId; $labels.Profile = $profiles.baseline.Hash } }
    Assert-ReadinessIdentity $resource $state
    foreach ($field in @('Id','Image')) { $wrong = $state | ConvertTo-Json -Depth 8 | ConvertFrom-Json -AsHashtable; $wrong[$field] = 'wrong'; $refused = $false; try { Assert-ReadinessIdentity $resource $wrong } catch { $refused = $true }; if (-not $refused) { throw 'Stale identity granted mutation authority.' } }
    foreach ($key in @($labels.Job,$labels.Policy,$labels.Case,$labels.Profile)) { $wrong = $state | ConvertTo-Json -Depth 8 | ConvertFrom-Json -AsHashtable; $wrong.Labels[$key] = 'wrong'; $refused = $false; try { Assert-ReadinessIdentity $resource $wrong } catch { $refused = $true }; if (-not $refused) { throw 'Stale ownership label granted mutation authority.' } }
    $checks.Add('PASS: exact IDs, immutable image and independent job/policy/case/profile labels gate ownership.')
    $script:sourceVolume = @{ Id = 'generated-source-fixture' }
    $profileState = @{ Id = $resource.Id; Image = $ImageId; Labels = $state.Labels; Config = @{ User = '65532:65532'; Entrypoint = $entrypoint; Cmd = @('28s',$executable); EnvNames = @('PATH','HOME','CODEX_HOME','LANG','LC_ALL') }; HostConfig = @{ Init = $true; ReadonlyRootfs = $true; Privileged = $false; PidMode = ''; NetworkMode = 'none'; CgroupnsMode = 'private'; IpcMode = 'none'; Memory = 134217728; MemorySwap = 134217728; NanoCpus = 500000000; PidsLimit = 64; CapDrop = @('ALL'); CapAdd = @(); Devices = @(); SecurityOpt = @('no-new-privileges:true'); Ulimits = @(@{ Name = 'nofile'; Soft = 128; Hard = 128 }); LogConfig = @{ Type = 'local'; Config = @{ 'max-size' = '64k'; 'max-file' = '1'; compress = 'false' } }; Tmpfs = @{ '/tmp' = 'rw,nosuid,nodev,noexec,size=16777216,mode=1777'; '/output' = 'rw,nosuid,nodev,noexec,size=8388608,mode=1777' } }; Mounts = @(@{ Type = 'volume'; Name = $sourceVolume.Id; Destination = '/source'; RW = $false }) }
    Assert-ReadinessProfile $resource $profileState
    $profileState.HostConfig.SecurityOpt += 'seccomp=unconfined'
    $refused = $false; try { Assert-ReadinessProfile $resource $profileState } catch { $refused = $true }
    if (-not $refused) { throw 'An extra unconfined security option was accepted.' }
    $profileState.HostConfig.SecurityOpt = @('no-new-privileges:true')
    $profileState.Mounts += @{ Type = 'tmpfs'; Destination = '/unexpected' }
    $refused = $false; try { Assert-ReadinessProfile $resource $profileState } catch { $refused = $true }
    if (-not $refused) { throw 'An extra tmpfs mount was accepted.' }
    $checks.Add('PASS: extra security options and unexpected tmpfs mounts are refused.')
    $kernel = @{ observed = @{ memoryMax = '134217728'; memorySwapMax = '0'; cpuMax = '50000 100000'; pidsMax = '64'; nofile = 128; uid = 65532; capEff = '0000000000000000'; noNewPrivs = 1; interfaces = @('lo'); tmpBytes = 16777216; outputBytes = 8388608; profileMatches = $true; sourceReadOnly = $true; sourceOwnerUid = 65532; sourceOwnerGid = 65532; mountFlags = @('ro','relatime'); environmentNames = @('PATH','HOME','CODEX_HOME','LANG','LC_ALL','HOSTNAME') }; checks = @{ environment = @{ state = 'passed' } } } | ConvertTo-Json -Depth 12 | ConvertFrom-Json -AsHashtable
    Assert-ReadinessObserved $kernel $resource
    foreach ($field in @('uid','sourceReadOnly','environmentNames','unknown')) {
        $wrong = $kernel | ConvertTo-Json -Depth 12 | ConvertFrom-Json -AsHashtable
        $wrong.observed[$field] = if ($field -ceq 'uid') { '65532' } elseif ($field -ceq 'sourceReadOnly') { 'true' } elseif ($field -ceq 'environmentNames') { @('PATH','PERSONAL_SECRET') } else { $true }
        $refused = $false; try { Assert-ReadinessObserved $wrong $resource } catch { $refused = $true }
        if (-not $refused) { throw 'Malformed or unexpected kernel metadata was accepted.' }
    }
    $checks.Add('PASS: actual kernel fields retain fixed types, mount direction and safe environment names.')
    Assert-ReadinessExit @{ ExitCode = 0 } @{ State = @{ Running = $false; ExitCode = 0 } }
    Assert-ReadinessExit @{ ExitCode = 2 } @{ State = @{ Running = $false; ExitCode = 2 } }
    foreach ($terminal in @(0,1,2)) {
        $attachment = if ($terminal -eq 0) { 2 } else { 0 }
        $refused = $false; try { Assert-ReadinessExit @{ ExitCode = $attachment } @{ State = @{ Running = $false; ExitCode = $terminal } } } catch { $refused = $true }
        if (-not $refused) { throw 'A stale attachment exit code was accepted.' }
    }
    $checks.Add('PASS: attachment success and not-ready exits must match the exact terminal container.')
    $script:fakeMode = 'nonzero-rm'
    $script:fakeGone = $false
    $script:fakeState = $state
    $script:fakeCalls = [Collections.Generic.List[object]]::new()
    function Invoke-ReadinessDocker {
        param([string[]]$Arguments,[int]$Milliseconds = 45000,[switch]$Cleanup,[switch]$AllowFailure)
        $fakeCalls.Add($Arguments)
        if ($script:fakeMode -ceq 'unreachable') { throw 'Generated unreachable daemon.' }
        if ($Arguments[0] -ceq 'container' -and $Arguments[1] -ceq 'inspect') { return @{ Stdout = ($fakeState + @{ State = @{ Running = $false } } | ConvertTo-Json -Depth 12 -Compress); ExitCode = 0; TimedOut = $false; StdoutTruncated = $false } }
        if ($Arguments -contains 'rm') { $script:fakeGone = $true; if ($fakeMode -ceq 'thrown-rm') { throw 'Generated lost removal acknowledgement.' }; return @{ Stdout = ''; ExitCode = 1; TimedOut = $false; StdoutTruncated = $false } }
        return @{ Stdout = $(if ($fakeGone) { '' } else { $fakeState.Id }); ExitCode = 0; TimedOut = $false; StdoutTruncated = $false }
    }
    Remove-ReadinessResource $resource
    if (-not $resource.Removed) { throw 'Reachable exact absence did not reconcile lost rm ACK.' }
    $resource.Removed = $false; $script:fakeMode = 'thrown-rm'; $script:fakeGone = $false
    Remove-ReadinessResource $resource
    if (-not $resource.Removed) { throw 'Thrown rm ACK did not reconcile reachable terminal removal.' }
    $resource.Removed = $false; $fakeCalls.Clear()
    Remove-ReadinessResource $resource
    if (-not $resource.Removed -or @($fakeCalls | Where-Object { $_ -contains 'inspect' -or $_ -contains 'rm' -or $_ -contains 'stop' }).Count) { throw 'Already-absent terminal ownership was mutated or not reconciled.' }
    $resource.Removed = $false; $script:fakeMode = 'unreachable'
    $refused = $false; try { Remove-ReadinessResource $resource } catch { $refused = $true }
    if (-not $refused -or $resource.Removed) { throw 'Unreachable daemon was treated as absence.' }
    $script:fakeGone = $true
    $resource.Removed = $false; $resource.Id = ''; $script:fakeMode = 'absent'
    $refused = $false; try { Find-ReadinessContainer $resource -Cleanup } catch { $refused = $true }
    if (-not $refused -or $resource.Removed) { throw 'An ambiguous creation was released from an empty lookup.' }
    $unresolved.Clear()
    $checks.Add('PASS: returned/thrown rm ACK loss and terminal absence reconcile; unreachable daemon and unknown create stay blocked.')
    $kernel = [ordered]@{}
    foreach ($name in @('kernelRelease','maxUserNamespaces','maxMountNamespaces','unprivilegedUsernsClone','apparmorRestrictUserns','apparmorEnabled','lsmLabel','uidMap','gidMap','seccomp','noNewPrivs','capEff')) { $kernel[$name] = @{ state = 'unavailable'; value = $null } }
    $attempts = @()
    foreach ($operation in @('unshare-user','unshare-user-mount','bwrap-user-mount')) { $attempts += @{ operation = $operation; success = $false; errno = $(if ($operation -ceq 'bwrap-user-mount') { $null } else { 1 }); exitCode = $(if ($operation -ceq 'bwrap-user-mount') { 1 } else { 0 }); stdoutBytes = 0; stderrBytes = 0; stderrPrefix = '' } }
    $namespaceText = @{ checks = @{ nestedSandbox = @{ state = 'failed' } }; measurements = @{ namespaceDiagnostics = @{ schemaVersion = 1; securityPolicyChanged = $false; parentUnchanged = $true; kernel = $kernel; attempts = $attempts; attribution = @{ state = 'unverified'; reason = 'Generated diagnostic only.' } } } } | ConvertTo-Json -Depth 16 -Compress
    Assert-ReadinessNamespace ($namespaceText | ConvertFrom-Json -AsHashtable)
    foreach ($defect in @('policy','parent','attribution','unavailable','unknown-nullable','unknown-attempt','errno','bwrap-errno','overflow','readiness')) {
        $test = $namespaceText | ConvertFrom-Json -AsHashtable
        $data = $test.measurements.namespaceDiagnostics
        switch ($defect) {
            'policy' { $data.securityPolicyChanged = $true }
            'parent' { $data.parentUnchanged = $false }
            'attribution' { $data.attribution.state = 'seccomp-proven' }
            'unavailable' { $data.kernel.maxUserNamespaces.value = 0 }
            'unknown-nullable' { $data.kernel.maxUserNamespaces.Remove('value'); $data.kernel.maxUserNamespaces['unknown'] = $null }
            'unknown-attempt' { $data.attempts[2].Remove('errno'); $data.attempts[2]['unknown'] = $null }
            'errno' { $data.attempts[0].errno = $null }
            'bwrap-errno' { $data.attempts[2].errno = 1 }
            'overflow' { $data.attempts[2].stderrPrefix = 'x' * 1025 }
            'readiness' { $test.checks.nestedSandbox.state = 'passed' }
        }
        $refused = $false; try { Assert-ReadinessNamespace $test } catch { $refused = $true }
        if (-not $refused) { throw ('Namespace diagnostic accepted generated defect: ' + $defect) }
    }
    $checks.Add('PASS: namespace observations retain unavailable values, raw errno/tool-exit separation and unverified attribution without changing policy.')
    if (-not $seccompSnapshot) { Initialize-ReadinessSeccomp }
    Assert-ReadinessSeccompSnapshot
    $validOptions = @('no-new-privileges:true',('seccomp=' + $seccompText))
    Assert-ReadinessSecurity $validOptions -Candidate $true
    $reordered = $seccompText | ConvertFrom-Json -AsHashtable
    $body = [ordered]@{ syscalls = $reordered.syscalls; archMap = $reordered.archMap; defaultErrnoRet = $reordered.defaultErrnoRet; defaultAction = $reordered.defaultAction } | ConvertTo-Json -Depth 24 -Compress
    Assert-ReadinessSecurity @('no-new-privileges:true',('seccomp=' + $body)) -Candidate $true
    foreach ($defect in @('missing','unconfined','path','duplicate-option','missing-nnp','rule','extra-rule','unknown-null','duplicate-key','oversize')) {
        $options = @($validOptions)
        $value = $seccompText | ConvertFrom-Json -AsHashtable
        switch ($defect) {
            'missing' { $options = @('no-new-privileges:true') }
            'unconfined' { $options[1] = 'seccomp=unconfined' }
            'path' { $options[1] = 'seccomp=' + $seccompSnapshot }
            'duplicate-option' { $options += $validOptions[1] }
            'missing-nnp' { $options = @($validOptions[1]) }
            'rule' { $value.syscalls[-1].args[0].value = 0; $options[1] = 'seccomp=' + ($value | ConvertTo-Json -Depth 24 -Compress) }
            'extra-rule' { $value.syscalls += @{ names = @('mount'); action = 'SCMP_ACT_ALLOW' }; $options[1] = 'seccomp=' + ($value | ConvertTo-Json -Depth 24 -Compress) }
            'unknown-null' { $value.syscalls[-1]['unknown'] = $null; $options[1] = 'seccomp=' + ($value | ConvertTo-Json -Depth 24 -Compress) }
            'duplicate-key' { $options[1] = 'seccomp=' + $seccompText.Replace('"defaultErrnoRet": 1','"defaultErrnoRet": 1, "defaultErrnoRet": 1') }
            'oversize' { $options[1] = 'seccomp=' + (' ' * ($seccompMaximum + 1)) }
        }
        $refused = $false; try { Assert-ReadinessSecurity $options -Candidate $true } catch { $refused = $true }
        if (-not $refused) { throw ('Candidate security accepted generated defect: ' + $defect) }
    }
    $refused = $false; try { Assert-ReadinessSecurity $validOptions -Candidate $false } catch { $refused = $true }
    if (-not $refused) { throw 'Baseline accepted the candidate policy.' }
    $checks.Add('PASS: exact candidate JSON survives formatting/property-order changes while altered, missing, duplicate, extra and unconfined policies are refused.')
    Assert-ReadinessSeccompEngine $reviewedEngine
    foreach ($key in $reviewedEngine.Keys) {
        $wrong = $reviewedEngine.Clone(); $wrong[$key] = 'wrong'
        $refused = $false; try { Assert-ReadinessSeccompEngine $wrong } catch { $refused = $true }
        if (-not $refused) { throw 'Candidate accepted an unreviewed engine.' }
        $wrong = $reviewedEngine.Clone(); $wrong[$key] = @($reviewedEngine[$key])
        $refused = $false; try { Assert-ReadinessSeccompEngine $wrong } catch { $refused = $true }
        if (-not $refused) { throw 'Candidate accepted an array as an engine identity string.' }
    }
    Assert-ReadinessBuiltinSeccomp @('name=seccomp,profile=builtin','name=cgroupns')
    foreach ($wrong in @(@(),@('name=cgroupns'),@('name=seccomp,profile=custom'),@('name=seccomp,profile=builtin','name=seccomp,profile=custom'),@('name=seccomp,profile=builtin',1))) {
        $refused = $false; try { Assert-ReadinessBuiltinSeccomp $wrong } catch { $refused = $true }
        if (-not $refused) { throw 'Unverified or malformed daemon default was accepted.' }
    }
    $savedBytes = [IO.File]::ReadAllBytes($seccompSnapshot)
    try {
        [IO.File]::WriteAllText($seccompSnapshot,'{}')
        $refused = $false; try { Assert-ReadinessSeccompSnapshot } catch { $refused = $true }
        if (-not $refused) { throw 'Changed snapshot retained creation authority.' }
    } finally { [IO.File]::WriteAllBytes($seccompSnapshot,$savedBytes) }
    Assert-ReadinessSeccompSnapshot
    $candidateValue = $namespaceText | ConvertFrom-Json -AsHashtable
    $candidateValue.measurements.namespaceDiagnostics.securityPolicyChanged = $true
    $candidateValue.measurements.namespaceDiagnostics.kernel.seccomp = @{ state = 'observed'; value = '2' }
    Assert-ReadinessNamespace $candidateValue -Candidate $true
    $refused = $false; try { Assert-ReadinessNamespace $candidateValue } catch { $refused = $true }
    if (-not $refused) { throw 'Candidate namespace evidence was accepted as baseline.' }
    $refused = $false; try { Assert-ReadinessNamespace ($namespaceText | ConvertFrom-Json -AsHashtable) -Candidate $true } catch { $refused = $true }
    if (-not $refused) { throw 'Baseline namespace evidence was accepted as candidate.' }
    $candidateValue.measurements.namespaceDiagnostics.kernel.seccomp.value = '0'
    $refused = $false; try { Assert-ReadinessNamespace $candidateValue -Candidate $true } catch { $refused = $true }
    if (-not $refused) { throw 'Candidate accepted disabled seccomp filtering.' }
    $checks.Add('PASS: engine pin, exact snapshot bytes and baseline/candidate report context are independently enforced without Docker or provider calls.')
    if ($BubblewrapCandidate) {
        $document = [Text.Json.JsonDocument]::Parse($seccompText)
        try {
            $rules = $document.RootElement.GetProperty('syscalls')
            $argument = $rules[42].GetProperty('args')[0]
            if ($rules.GetArrayLength() -ne 45 -or $argument.GetProperty('value').GetUInt64() -ne [UInt64]::Parse('18446744073707451378') -or $argument.GetProperty('valueTwo').GetUInt64() -ne 36898) { throw 'The reviewed 64-bit mask lost precision.' }
        } finally { $document.Dispose() }
        $checks.Add('PASS: all45 rules and the exact UInt64 remount mask survive profile inspection and JSON roundtrip.')
    }

    $script:customPolicy = $selection
    $checks.ToArray() | ForEach-Object { Write-Output $_ }
}

try {
    if (-not $IsWindows) { throw 'The host harness currently requires Windows PowerShell7; Linux is only the isolated probe runtime.' }
    if ($SeccompCandidate -and $BubblewrapCandidate) { throw 'Candidate selections are mutually exclusive.' }
    if ($customPolicy -and -not $NamespaceDiagnostics) { throw 'A candidate requires NamespaceDiagnostics; full runtime and lifecycle selection is refused.' }
    if ($IsolationDiagnostics -and (-not $BubblewrapCandidate -or -not $NamespaceDiagnostics)) { throw 'IsolationDiagnostics requires NamespaceDiagnostics and the reviewed BubblewrapCandidate.' }
    if ($SelfTest) { $ImageId = 'sha256:' + ('c' * 64); $SourceHash = 'd' * 64 }
    if ($ImageId -cnotmatch '^sha256:[a-f0-9]{64}$' -or $SourceHash -cnotmatch '^[a-f0-9]{64}$') { throw 'Supply exact reviewed image and closed-source hashes.' }
    if (-not $OutputDirectory) { $OutputDirectory = Join-Path (Split-Path -Parent $PSScriptRoot) 'verification' }
    $OutputDirectory = [IO.Path]::GetFullPath($OutputDirectory)
    Assert-WorkerUnlinkedPath $OutputDirectory
    [void][IO.Directory]::CreateDirectory($OutputDirectory)
    $script:evidenceRoot = Join-Path $OutputDirectory ('phase4ga-' + $jobId)
    if (Test-Path -LiteralPath $evidenceRoot) { throw 'Fresh evidence identity already exists.' }
    New-WorkerPrivateDirectory $evidenceRoot
    $script:ledgerPath = Join-Path $evidenceRoot 'ledger.json'
    if ($customPolicy) { Initialize-ReadinessSeccomp }
    $policyIdentity = if ($customPolicy) { $seccompId + '|' + $seccompHash } else { 'docker-builtin' }
    $purpose = if ($IsolationDiagnostics) { 'phase4g-c' } else { 'phase4g-a' }
    $script:policyHash = Get-ReadinessHash ($purpose + '|' + $ImageId + '|' + $SourceHash + '|' + $packageHash + '|' + (Get-FileHash -LiteralPath $PSCommandPath -Algorithm SHA256).Hash.ToLowerInvariant() + '|' + $policyIdentity)
    Save-ReadinessLedger
    if ($SelfTest) { $script:manifestHash = 'e' * 64; Test-ReadinessHost }
    else {
    $beforeApp = Get-ReadinessApp
    Initialize-WorkerDocker $evidenceRoot
    $defaultResult = Invoke-ReadinessDocker @('info','--format','{"securityOptions":{{json .SecurityOptions}}}') 5000
    $defaultValue = ConvertFrom-WorkerJson $defaultResult.Stdout @('securityOptions') 4096
    Assert-ReadinessBuiltinSeccomp $defaultValue.securityOptions
    $script:daemonBuiltinVerified = $true
    if ($customPolicy) {
        $engineResult = Invoke-ReadinessDocker @('version','--format','{"version":{{json .Server.Version}},"commit":{{json .Server.GitCommit}},"os":{{json .Server.Os}},"arch":{{json .Server.Arch}}}') 5000
        $engineValue = ConvertFrom-WorkerJson $engineResult.Stdout @('version','commit','os','arch') 4096
        Assert-ReadinessSeccompEngine $engineValue
        $script:seccompEngine = $engineValue
    }
    Assert-ReadinessImage
    New-ReadinessVolume
    $initialized = Invoke-ReadinessCase 'baseline' 'init'
    if ($null -ne $initialized) {
        $selectedProfiles = @('baseline') + $(if ($IncludeDiagnostic) { @('diagnostic') } else { @() })
        $namespaceMode = if ($customPolicy) { 'namespace-candidate' } else { 'namespace' }
        $selectedModes = if ($NamespaceDiagnostics) { @('filesystem-positive','filesystem',$namespaceMode,'startup') } else { @('filesystem-positive','filesystem','runtime','startup') }
        foreach ($profile in $selectedProfiles) { foreach ($mode in $selectedModes) { [void](Invoke-ReadinessCase $profile $mode) } }
        if ($IsolationDiagnostics) {
            foreach ($mode in $isolationModes) { [void](Invoke-ReadinessCase 'baseline' $mode) }
        }
        if (-not $NamespaceDiagnostics) {
        [void](Invoke-ReadinessCase 'baseline' 'lifecycle')
        Test-ReadinessLifecycle
        Test-ReadinessLifecycle -TimeoutLauncher
        Test-ReadinessLifecycle -CrashLauncher
        }
    }
    }
} catch {
    $script:failed = $true
    $failure = $_.Exception.GetType().FullName + ': ' + $_.Exception.Message
    if ($failure.Length -gt 2048) { $failure = $failure.Substring(0,2048) }
    Write-Warning 'Offline proof failed; exact diagnostic/ownership evidence is retained. No application execution is enabled.'
} finally {
    $script:caseDeadline = $null
    if (-not $SelfTest) {
        $ordered = @($resources.ToArray()); [Array]::Reverse($ordered)
        foreach ($resource in $ordered) { if (-not $resource.Removed) { try { Remove-ReadinessResource $resource } catch { $cleanupFailures.Add($resource.Kind + ':' + $resource.Id + ': ' + $_.Exception.GetType().FullName) } } }
        if ($null -ne $beforeApp) { try { $afterApp = Get-ReadinessApp; if (($beforeApp | ConvertTo-Json -Compress) -cne ($afterApp | ConvertTo-Json -Compress)) { throw 'Application capabilities changed.' }; $observations.Add(@{ check = 'management-app-unchanged'; state = 'passed'; snapshot = $afterApp }) } catch { $script:failed = $true; $failure = 'The unchanged management-app comparison failed.' } }
    }
    if ($evidenceRoot) {
        $remaining = @($resources | Where-Object { -not $_.Removed })
        $exitCode = if ($failed -or $cleanupFailures.Count -or $unresolved.Count -or $remaining.Count) { 1 } elseif ($notReady) { 2 } else { 0 }
        $report = [ordered]@{ schemaVersion = 1; scope = 'offline-analysis-readiness'; selfTest = [bool]$SelfTest; jobId = $jobId; nonce = $nonce; startedAt = $startedAt; endedAt = [DateTimeOffset]::UtcNow; imageId = $ImageId; sourceHash = $SourceHash; packageSha256 = $packageHash; policyHash = $policyHash; manifestHash = $manifestHash; includeDiagnostic = [bool]$IncludeDiagnostic; namespaceDiagnostics = [bool]$NamespaceDiagnostics; seccompPolicy = @{ id = $seccompId; sha256 = $(if ($candidateRequested) { $seccompHash } else { $null }); changedFromBuiltin = $candidateRequested; daemonBuiltinVerified = $daemonBuiltinVerified; engine = $seccompEngine; inspectedResources = @($resources | Where-Object { $_.Kind -ceq 'container' -and $_.SecurityPolicyVerified }).Count }; observations = $observations.ToArray(); commands = $commands.ToArray(); resources = $resources.ToArray(); cleanup = @{ confirmed = ($remaining.Count -eq 0 -and $cleanupFailures.Count -eq 0 -and $unresolved.Count -eq 0); failures = $cleanupFailures.ToArray(); unresolved = $unresolved.ToArray() }; failure = $failure; exitCode = $exitCode; status = $(if ($exitCode -eq 1) { 'PROOF_FAILURE' } elseif ($exitCode -eq 2) { 'NOT_READY' } elseif ($SelfTest) { 'HOST_SELF_TESTS_COMPLETED' } else { 'SCOPED_OFFLINE_CHECKS_COMPLETED' }); offlineReady = $false; providerVerified = $false; realExecutionEnabled = $false; safeForUnattendedExecution = $false; limitations = @('No provider/model/thread/turn/login or application analysis integration was exercised.','Lifecycle evidence is the fixed heartbeat probe, not Codex descendant or whole-controller death proof.','Current-session controls do not prove a cold WSL restart.','No original-app data was imported.') }
        if ($IsolationDiagnostics) { $report.scope = 'offline-configuration-isolation'; $report.configurationDiagnostics = $true }
        try { Write-WorkerJson (Join-Path $evidenceRoot 'report.json') $report $maximumReport } catch { Write-Warning 'The bounded summary could not be saved; retain the private ledger and command evidence.'; $exitCode = 1 }
    } else { $exitCode = 1 }
}
Write-Output ('Evidence: ' + $evidenceRoot)
exit $exitCode
