#requires -Version 7.0
<#
.SYNOPSIS
Exercises model-free pipeline queued cancellation and broker/API crash recovery against one explicitly identified isolated Docker app.
.PARAMETER PairingDirectory
Existing generated d9 Flow-only pairing directory owned by the same Windows account as Docker.
.PARAMETER IsolatedAppContainerId
Exact 64-character isolated app container ID. Names are never mutation authority.
.PARAMETER ExpectedImageId
Exact immutable app image ID, distinct from the worker image in the generated pairing file.
.PARAMETER ExpectedComposeProject
Expected isolated Compose project label. The default production project is refused.
.PARAMETER ProjectRoot
Reviewed Phase4G-B source root containing the frozen broker scripts.
.PARAMETER SelfTest
Checks only the closed fixture selection and original resource constants without Docker or pairing reads.
.OUTPUTS
Sanitized checks and a private bounded report path. No pairing capability, raw ledger or environment values are printed.
#>
[CmdletBinding()]
param(
    [string]$PairingDirectory,
    [string]$IsolatedAppContainerId,
    [string]$ExpectedImageId,
    [string]$ExpectedComposeProject,
    [string]$ProjectRoot = (Split-Path -Parent $PSScriptRoot),
    [switch]$SelfTest
)
$ErrorActionPreference = 'Stop'
$ProjectRoot = [IO.Path]::GetFullPath($ProjectRoot)
. (Join-Path $ProjectRoot 'scripts/lib/WorkerDocker.ps1')
Use-WorkerAnalysisFixture
if ($SelfTest) {
    $args = Get-WorkerCreateArguments ('sha256:' + ('a' * 64)) 'fixture-check' ('b' * 32) 'generated.cid'
    if ($workerPolicy.ProtocolVersion -ne 2 -or $workerPolicy.WorkerMilliseconds -ne 28000 -or $args -notcontains '128m' -or $args -notcontains 'nofile=128:128' -or $workerPolicy.EntryPoint[-1] -cne '/worker/d9-flow-analysis-worker') { throw 'Fixture policy or unchanged budgets differ.' }
    Write-Output 'PASS: fixture acceptance selection is closed, model-free and retains the original resource ceilings.'
    exit 0
}
$limits = @{ TotalSeconds = 420; RecoverySeconds = 65; WorkerSeconds = 35; CleanupSeconds = 40; PollMilliseconds = 200; ResponseBytes = 1048576; LedgerBytes = 196608 }
$testId = [Guid]::NewGuid().ToString('N')
$deadline = [DateTimeOffset]::UtcNow.AddSeconds($limits.TotalSeconds)
$checks = [Collections.Generic.List[object]]::new()
$ownedRuns = [Collections.Generic.List[string]]::new()
$ownedWorkerIds = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
$brokers = [Collections.Generic.List[object]]::new()
$pairing = $null
$client = $null
$handler = $null
$evidenceRoot = ''
$reportPath = ''
$script:lastHttpFailure = $null
$script:lastConditionDescription = ''
$script:lastPollFailure = $null
$currentCase = 'preflight'
$appKilled = $false
$success = $false
$cleanupSucceeded = $true
$preflightAccepted = $false
$ledgerFields = @('schemaVersion','ownerId','jobId','imageId','profileHash','job','createIntent','containerId','terminal','removed','exitCode','resultRequest','cleanupRequest','cleanupAcknowledged','canary')

<#
.SYNOPSIS
Records sanitized identity/status facts without copying private protocol bodies or process output.
#>
function Add-RecoveryCheck {
    param([string]$Name, $Detail)
    $checks.Add([ordered]@{ name = $Name; status = 'passed'; detail = $Detail })
    Write-Output ('PASS: ' + $Name)
}

<#
.SYNOPSIS
Clamps every poll and Docker operation to the current acceptance deadline before launch.
#>
function Get-RecoveryDeadline {
    param([int]$Seconds)
    $candidate = [DateTimeOffset]::UtcNow.AddSeconds($Seconds)
    if ($deadline -lt $candidate) { $candidate = $deadline }
    if ($candidate -le [DateTimeOffset]::UtcNow) { throw 'The acceptance deadline expired.' }
    return $candidate
}

<#
.SYNOPSIS
Reads or mutates only the fixed numeric-loopback test app through a direct bounded HTTP client.
#>
function Invoke-RecoveryHttp {
    param([ValidateSet('GET','POST','PUT','DELETE')][string]$Method, [string]$Path, $Body = $null, [switch]$Private, [int[]]$Expected = @(200))
    if (-not $Path.StartsWith('/api/', [StringComparison]::Ordinal) -or $Path.Contains('://') -or $Path.Contains([char]13) -or $Path.Contains([char]10)) { throw 'Only fixed relative application routes are accepted.' }
    $remaining = [Math]::Min($workerPolicy.HttpMilliseconds, [int]($deadline - [DateTimeOffset]::UtcNow).TotalMilliseconds)
    if ($remaining -le 0) { throw 'The HTTP acceptance deadline expired.' }
    $request = [Net.Http.HttpRequestMessage]::new([Net.Http.HttpMethod]::new($Method), $workerPolicy.AppOrigin + $Path)
    $cancellation = [Threading.CancellationTokenSource]::new($remaining)
    $response = $null
    try {
        if ($Private) { $request.Headers.Authorization = [Net.Http.Headers.AuthenticationHeaderValue]::new('Bearer', $pairing.capability) }
        if ($null -ne $Body) {
            $json = $Body | ConvertTo-Json -Depth 24 -Compress
            if ([Text.Encoding]::UTF8.GetByteCount($json) -gt $limits.ResponseBytes) { throw 'The generated test request exceeds its bound.' }
            $request.Content = [Net.Http.StringContent]::new($json, [Text.Encoding]::UTF8, 'application/json')
        }
        $response = $client.SendAsync($request, [Net.Http.HttpCompletionOption]::ResponseHeadersRead, $cancellation.Token).GetAwaiter().GetResult()
        $stream = $response.Content.ReadAsStreamAsync($cancellation.Token).GetAwaiter().GetResult()
        $text = [D9BrokerStreams]::ReadBoundedAsync($stream, $limits.ResponseBytes, $cancellation.Token).GetAwaiter().GetResult()
        $status = [int]$response.StatusCode
        if ($status -notin $Expected) { $script:lastHttpFailure = @{ method=$Method; path=$Path; status=$status; expected=$Expected }; throw 'The isolated app returned an unexpected status.' }
        $value = if ($text) { ConvertFrom-Json -InputObject $text -AsHashtable -Depth 32 } else { $null }
        return [pscustomobject]@{ Status = $status; Value = $value }
    } finally { if ($null -ne $response) { $response.Dispose() }; $request.Dispose(); $cancellation.Dispose() }
}

<#
.SYNOPSIS
Polls a finite condition, tolerating only transient read failures until its absolute deadline.
#>
function Wait-RecoveryCondition {
    param([scriptblock]$Condition, [int]$Seconds, [string]$Description)
    $script:lastConditionDescription = $Description
    $script:lastPollFailure = $null
    $until = Get-RecoveryDeadline $Seconds
    while ([DateTimeOffset]::UtcNow -lt $until) {
        if ($Description -ceq 'fresh actual-profile broker readiness' -and $null -ne $broker -and -not $broker.Closed -and $broker.Command.Process.HasExited) { throw 'The owned fixture broker exited before readiness; retain its bounded diagnostic output.' }
        try { $value = & $Condition; if ($null -ne $value -and $value -ne $false) { $checks.Add(@{name=$Description;status='passed';detail='Bounded condition observed.'}); return $value } } catch { $script:lastPollFailure = @{type=$_.Exception.GetType().FullName;line=$_.InvocationInfo.ScriptLineNumber} }
        Start-Sleep -Milliseconds $limits.PollMilliseconds
    }
    throw ('Timed out waiting for generated acceptance condition: ' + $Description)
}

<#
.SYNOPSIS
Verifies exact isolated app ID, immutable image, Compose labels and loopback port before each app mutation.
#>
function Assert-RecoveryApp {
    $format = '{"Id":{{json .Id}},"Image":{{json .Image}},"Project":{{json (index .Config.Labels "com.docker.compose.project")}},"Service":{{json (index .Config.Labels "com.docker.compose.service")}},"Bindings":{{json .HostConfig.PortBindings}},"Running":{{json .State.Running}}}'
    $result = Invoke-WorkerDocker @('container','inspect','--format',$format,$IsolatedAppContainerId) $workerPolicy.CleanupMilliseconds -HardDeadline (Get-RecoveryDeadline 5)
    $value = ConvertFrom-WorkerJson $result.Stdout @('Id','Image','Project','Service','Bindings','Running')
    $bindings = @($value.Bindings.'8080/tcp')
    if ($value.Id -cne $IsolatedAppContainerId -or $value.Image -cne $ExpectedImageId -or $value.Project -cne $ExpectedComposeProject -or $value.Service -cne 'app' -or $bindings.Count -ne 1 -or $bindings[0].HostIp -cne '127.0.0.1' -or $bindings[0].HostPort -cne '5196' -or $value.Bindings.Count -ne 1) { throw 'Exact isolated app identity, Compose authority or loopback port does not match; mutation refused.' }
    return $value
}

<#
.SYNOPSIS
Reads only the generated bounded broker ledger and checks its immutable worker image/profile.
#>
function Read-RecoveryLedger {
    $path = Join-Path (Join-Path $PairingDirectory $workerPolicy.StateDirectory) $workerPolicy.LedgerFile
    if (-not (Test-Path -LiteralPath $path)) { return $null }
    Assert-WorkerPrivatePath $path
    if ((Get-Item -LiteralPath $path).Length -gt $limits.LedgerBytes) { throw 'Generated ledger exceeds its bound.' }
    $file = [IO.File]::Open($path,[IO.FileMode]::Open,[IO.FileAccess]::Read,([IO.FileShare]::ReadWrite -bor [IO.FileShare]::Delete))
    try {
        $bytes = [byte[]]::new($limits.LedgerBytes + 1)
        $count = 0
        while ($count -lt $bytes.Length) { $read=$file.Read($bytes,$count,$bytes.Length-$count); if(-not $read){break}; $count += $read }
        if ($count -gt $limits.LedgerBytes) { throw 'Generated ledger exceeds its bound.' }
        $text = [Text.UTF8Encoding]::new($false,$true).GetString($bytes,0,$count)
    } finally { $file.Dispose() }
    $value = ConvertFrom-WorkerJson $text $ledgerFields $limits.LedgerBytes
    if ($value.schemaVersion -ne 2 -or $value.ownerId -cnotmatch '^[a-f0-9]{32}$' -or $value.imageId -cne $pairing.imageId -or $value.profileHash -cne $pairing.profileHash) { throw 'Generated ledger identity or profile is incompatible.' }
    return $value
}

<#
.SYNOPSIS
Starts only an owned foreground PowerShell broker with bounded redirected pipes retained in private prefix files.
#>
function Start-RecoveryBroker {
    $previous = Get-WorkerPendingClaim (Join-Path $PairingDirectory $workerPolicy.StateDirectory)
    $path = Join-Path $ProjectRoot 'scripts/Start-WorkerBroker.ps1'
    Assert-WorkerUnlinkedPath $path
    $command = Start-WorkerProcess (Join-Path $PSHOME 'pwsh.exe') @('-NoLogo','-NoProfile','-File',$path,'-PairingDirectory',$PairingDirectory,'-AnalysisFixture') $ProjectRoot -HardDeadline $deadline
    $owned = [pscustomobject]@{ Command = $command; Id = $command.Process.Id; Closed = $false; PreviousClaimId = $previous.requestId; StdoutPath = (Join-Path $evidenceRoot ('broker-' + $brokers.Count + '-stdout.prefix')); StderrPath = (Join-Path $evidenceRoot ('broker-' + $brokers.Count + '-stderr.prefix')) }
    $brokers.Add($owned)
    return $owned
}

<#
.SYNOPSIS
Terminates only the retained owned broker handle and its attached CLI children; daemon containers remain independently observable.
#>
function Stop-RecoveryBroker {
    param($Owned)
    if ($Owned.Closed) { return }
    if ($Owned.Command.Process.Id -ne $Owned.Id) { throw 'Owned broker process handle changed.' }
    if (-not $Owned.Command.Process.HasExited) { $Owned.Command.Process.Kill($true) }
    $result = Complete-WorkerProcess $Owned.Command $workerPolicy.CleanupMilliseconds (Get-RecoveryDeadline 5)
    $Owned.Closed = $true
    [IO.File]::WriteAllText($Owned.StdoutPath, $result.Stdout, [Text.UTF8Encoding]::new($false))
    [IO.File]::WriteAllText($Owned.StderrPath, $result.Stderr, [Text.UTF8Encoding]::new($false))
    Assert-WorkerPrivatePath $Owned.StdoutPath
    Assert-WorkerPrivatePath $Owned.StderrPath
}

<#
.SYNOPSIS
Requires actual broker readiness while independently preserving all real-agent/implementation refusals.
#>
function Wait-RecoveryReady {
    return Wait-RecoveryCondition {
        $runtime = (Invoke-RecoveryHttp GET '/api/agents/runtime').Value
        if ($runtime.analysisAvailable -or $runtime.liveExecutionAvailable -or $runtime.implementationAvailable) { throw 'A real execution capability was enabled.' }
        $current = @($brokers | Where-Object { -not $_.Closed } | Select-Object -Last 1)
        $pending = Get-WorkerPendingClaim (Join-Path $PairingDirectory $workerPolicy.StateDirectory)
        if ($current.Count -eq 1 -and (Test-WorkerFreshReadiness $runtime $pending $current[0].PreviousClaimId) -and $runtime.effectiveWorkerLimit -eq 1) { return $runtime }
        return $null
    } $limits.RecoverySeconds 'fresh actual-profile broker readiness'
}

<#
.SYNOPSIS
Creates generated pathless Manual intake without source mounts, model names or instructions.
#>
function New-RecoveryRun {
    param([string]$Suffix)
    $body = @{ source = 'Manual'; ticket = 'RECOVERY-' + $testId.Substring(0,12) + '-' + $Suffix; mode = 'AnalyzeOnly'; ticketText = 'Generated model-free Docker recovery fixture.'; maxConcurrentWorkers = 1 }
    $value = (Invoke-RecoveryHttp POST '/api/agents/runs' $body -Expected @(200,201)).Value
    if ($value.ticketKey -isnot [string] -or -not $value.ticketKey) { throw 'Generated run identity is unavailable.' }
    $ownedRuns.Add($value.ticketKey)
    return $value
}

<#
.SYNOPSIS
Issues only the existing explicit model-free analysis fixture simulation action with a retained retry identity.
#>
function Start-RecoveryRun {
    param($Run, [string]$RequestId)
    $request = @{ action = 'analyze'; dryRun = $true; confirmCodeChanges = $false; expectedUpdatedAt = $Run.updatedAt; requestId = $RequestId }
    $value = (Invoke-RecoveryHttp POST ('/api/agents/runs/' + [Uri]::EscapeDataString($Run.ticketKey) + '/start') $request -Expected @(202)).Value
    if ($value.dryRun -ne $true -or $value.kind -cne 'simulation' -or -not $value.executionId) { throw 'Start did not acknowledge a SAMPLE simulation.' }
    return $value
}

<#
.SYNOPSIS
Waits for a matching real daemon worker and verifies exact labels, immutable image and all profile fields.
#>
function Wait-RecoveryActiveWorker {
    param([string]$ExecutionId)
    return Wait-RecoveryCondition {
        $value = Read-RecoveryLedger
        if ($null -eq $value -or $value.canary -or $value.cleanupAcknowledged -or $value.job.executionId -cne $ExecutionId -or $value.containerId -cnotmatch '^[a-f0-9]{64}$') { return $null }
        $state = Assert-WorkerContainerProfile $value
        if ($state.State.Running) { [void]$ownedWorkerIds.Add($value.containerId); return $value }
        return $null
    } $limits.WorkerSeconds 'actual running owned worker'
}

<#
.SYNOPSIS
Proves unresolved ownership blocks competing work, edits and deletion using fresh saved inputs.
#>
function Assert-RecoveryBlocked {
    param($Active, $Other, [switch]$AllowUnavailable)
    $path = '/api/agents/runs/' + [Uri]::EscapeDataString($Active.ticketKey)
    [void](Invoke-RecoveryHttp PUT $path @{ maxConcurrentWorkers = 2 } -Expected @(409))
    [void](Invoke-RecoveryHttp DELETE $path -Expected @(409))
    $request = @{ action = 'analyze'; dryRun = $true; confirmCodeChanges = $false; expectedUpdatedAt = $Other.updatedAt; requestId = [Guid]::NewGuid().ToString('N') }
    $expected = if ($AllowUnavailable) { @(409,501) } else { @(409) }
    [void](Invoke-RecoveryHttp POST ('/api/agents/runs/' + [Uri]::EscapeDataString($Other.ticketKey) + '/start') $request -Expected $expected)
    $detail = (Invoke-RecoveryHttp GET $path).Value
    if (-not $detail.isActive -or $detail.capabilities.canEdit -or $detail.capabilities.canDelete -or $detail.capabilities.canSimulate) { throw 'Pending cleanup did not retain public mutation/capacity locks.' }
}

<#
.SYNOPSIS
Uses only recovery authority to prove an old fenced result callback is refused before publication.
#>
function Assert-RecoveryStaleResult {
    param($Ledger, $WorkerResult = $null)
    $registration = @{ protocolVersion = 2; brokerId = $Ledger.ownerId; sessionId = [Guid]::NewGuid().ToString('N'); requestId = [Guid]::NewGuid().ToString('N'); imageId = $pairing.imageId; profileHash = $pairing.profileHash; ready = $false; proof = $null }
    $reg = (Invoke-RecoveryHttp POST '/api/worker-broker/v2/register' $registration -Private).Value
    $recovered = @($reg.recoveries | Where-Object { $_.jobId -ceq $Ledger.jobId })
    if ($reg.ready -ne $false -or $recovered.Count -ne 1 -or $recovered[0].fence -le $Ledger.job.fence) { throw 'Recovery registration did not fence the old worker.' }
    if ($null -eq $WorkerResult) {
        $WorkerResult = [ordered]@{ type = 'result' }
        foreach ($field in @('protocolVersion','jobId','executionId','runId','nonce','fence','profileHash')) { $WorkerResult[$field] = $Ledger.job.workerInput[$field] }
        $WorkerResult.artifacts = @()
        $WorkerResult.payloadSha256 = $Ledger.job.workerInput.payloadSha256
        $WorkerResult.fixtureOutcome = 'ready'
        $WorkerResult.completedStages = @()
    }
    $request = @{ protocolVersion = 2; brokerId = $Ledger.ownerId; sessionId = $registration.sessionId; serverEpoch = $reg.serverEpoch; requestId = [Guid]::NewGuid().ToString('N'); jobId = $Ledger.jobId; executionId = $Ledger.job.executionId; runId = $Ledger.job.runId; leaseId = $Ledger.job.leaseId; fence = $Ledger.job.fence; containerId = $Ledger.containerId; exitCode = 0; workerResult = $WorkerResult; stdout = ''; stderr = '' }
    [void](Invoke-RecoveryHttp POST '/api/worker-broker/v2/result' $request -Private -Expected @(409))
    return @{ oldFence = $Ledger.job.fence; recoveryFence = $recovered[0].fence; canonicalResult = ($null -ne $WorkerResult.artifacts -and @($WorkerResult.artifacts).Count -eq 10) }
}

<#
.SYNOPSIS
Waits for authoritative interruption and fresh readiness, then confirms exact worker removal.
#>
function Wait-RecoveryClean {
    param($Run, [string]$ExecutionId, [string]$ContainerId)
    $value = Wait-RecoveryCondition {
        $detail = (Invoke-RecoveryHttp GET ('/api/agents/runs/' + [Uri]::EscapeDataString($Run.ticketKey))).Value
        if ($detail.execution.executionId -ceq $ExecutionId -and $detail.execution.state -ceq 'interrupted' -and -not $detail.isActive -and -not $detail.execution.cleanupPending) { return $detail }
        return $null
    } $limits.RecoverySeconds 'server-confirmed interrupted cleanup'
    [void](Wait-RecoveryReady)
    $remaining = Invoke-WorkerDocker @('container','ls','--all','--no-trunc','--filter',('id=' + $ContainerId),'--format','{{.ID}}') $workerPolicy.CleanupMilliseconds -HardDeadline (Get-RecoveryDeadline 5)
    if ($remaining.Stdout.Trim()) { throw 'The exact worker remains after acknowledged cleanup.' }
    $last = Read-RecoveryLedger
    if ($null -eq $last -or -not $last.cleanupAcknowledged) { throw 'Broker cleanup acknowledgement is not durable.' }
    return $value
}

try {
    if ($IsolatedAppContainerId -cnotmatch '^[a-f0-9]{64}$' -or $ExpectedImageId -cnotmatch '^sha256:[a-f0-9]{64}$' -or $ExpectedComposeProject -cnotmatch '^[a-z0-9][a-z0-9_-]{1,62}$' -or $ExpectedComposeProject -ceq 'd9-flow') { throw 'Exact isolated app/project/image parameters are required.' }
    $PairingDirectory = Resolve-WorkerPairingDirectory $PairingDirectory $ProjectRoot
    $pairing = Read-WorkerPairing $PairingDirectory
    $evidenceRoot = Join-Path $PairingDirectory ('recovery-acceptance-' + $testId)
    New-WorkerPrivateDirectory $evidenceRoot
    $reportPath = Join-Path $evidenceRoot 'report.json'
    Initialize-WorkerDocker $evidenceRoot
    $handler = [Net.Http.HttpClientHandler]::new()
    $handler.UseProxy = $false
    $handler.AllowAutoRedirect = $false
    $handler.UseCookies = $false
    $client = [Net.Http.HttpClient]::new($handler)
    $client.Timeout = [TimeSpan]::FromMilliseconds($workerPolicy.HttpMilliseconds)
    [void](Assert-RecoveryApp)
    $health = (Invoke-RecoveryHttp GET '/api/health').Value
    $runtime = (Invoke-RecoveryHttp GET '/api/agents/runtime').Value
    if ($health.status -cne 'ok' -or $health.service -cne 'd9 Flow' -or $runtime.executor -cne 'docker-broker' -or $runtime.dryRunAvailable -or $runtime.analysisAvailable -or $runtime.liveExecutionAvailable -or $runtime.implementationAvailable) { throw 'The isolated app must be healthy, paired, idle and without an existing ready broker.' }
    $all = (Invoke-RecoveryHttp GET '/api/agents/runs').Value
    if (@($all | Where-Object { $_.isActive }).Count) { throw 'Acceptance requires no pre-existing active run.' }
    if (@($all).Count) { throw 'Fixture acceptance requires a fresh empty catalog; existing runs are never changed.' }
    $agents = (Invoke-RecoveryHttp GET '/api/agents/configurations').Value
    $defaultsPath = Join-Path $ProjectRoot 'backend/resources/builtin-agents.json'
    Assert-WorkerUnlinkedPath $defaultsPath
    if ((Get-Item -LiteralPath $defaultsPath).Length -gt $limits.ResponseBytes) { throw 'Bundled fixture defaults exceed their bound.' }
    $defaults = Get-Content -LiteralPath $defaultsPath -Raw | ConvertFrom-Json -AsHashtable -Depth 24
    if (@($agents).Count -ne @($defaults).Count) { throw 'Fixture setup refuses an existing customized agent catalog.' }
    foreach ($configuration in $agents) {
        $original = @($defaults | Where-Object { $_.agent.id -ceq $configuration.agent.id })
        if ($original.Count -ne 1 -or $configuration.agent.Count -ne $original[0].agent.Count -or $configuration.model -cne $original[0].model -or $configuration.reasoningEffort -cne $original[0].reasoningEffort) { throw 'Fixture setup refuses customized agent settings; use a fresh isolated catalog.' }
        foreach ($field in $original[0].agent.Keys) {
            if (-not $configuration.agent.Contains($field)) { throw 'Fixture setup refuses an unknown agent contract.' }
            if ($field -ceq 'allowedPaths') {
                if ((ConvertTo-Json -InputObject @($configuration.agent[$field]) -Compress) -cne (ConvertTo-Json -InputObject @($original[0].agent[$field]) -Compress)) { throw 'Fixture setup refuses customized agent paths.' }
            } elseif ($configuration.agent[$field] -cne $original[0].agent[$field]) { throw 'Fixture setup refuses customized agent settings; use a fresh isolated catalog.' }
        }
    }
    foreach ($configuration in $agents) {
        if ($configuration.agent.id -cin @('orchestrator','ba-analyst')) {
            $configuration.agent.context = 'SAMPLE generated role for the bounded integration fixture.'
            $configuration.agent.scope = ''; $configuration.agent.mustDo = ''; $configuration.agent.mustNotDo = ''; $configuration.agent.allowedPaths = @()
            [void](Invoke-RecoveryHttp PUT ('/api/agents/configurations/' + $configuration.agent.id) $configuration)
        }
    }
    $existingLedger = Read-RecoveryLedger
    if ($null -ne $existingLedger -and -not $existingLedger.cleanupAcknowledged) { throw 'Acceptance refuses existing unresolved broker ownership.' }
    $lockPath = Join-Path (Join-Path $PairingDirectory $workerPolicy.StateDirectory) 'broker.lock'
    if (Test-Path -LiteralPath $lockPath) {
        Assert-WorkerPrivatePath $lockPath
        $probeLock = [IO.File]::Open($lockPath,[IO.FileMode]::Open,[IO.FileAccess]::ReadWrite,[IO.FileShare]::None)
        $probeLock.Dispose()
    }
    $preflightAccepted = $true
    Add-RecoveryCheck 'Exact isolated app/project/image/5196 authority accepted; real execution disabled' @{ appContainerId = $IsolatedAppContainerId; appImageId = $ExpectedImageId; project = $ExpectedComposeProject }

    $currentCase = 'queued-cancel'
    $broker = Start-RecoveryBroker
    [void](Wait-RecoveryReady)
    $queued = New-RecoveryRun 'QUEUED'
    $other = New-RecoveryRun 'OTHER'
    Stop-RecoveryBroker $broker
    $queuedStart = Start-RecoveryRun $queued ([Guid]::NewGuid().ToString('N'))
    if ($queuedStart.state -cne 'starting') { throw 'The dead idle broker unexpectedly issued worker authority.' }
    $queuedCancel = (Invoke-RecoveryHttp POST ('/api/agents/runs/' + [Uri]::EscapeDataString($queued.ticketKey) + '/cancel') @{ executionId = $queuedStart.executionId }).Value
    if ($queuedCancel.execution.state -cne 'cancelled' -or $queuedCancel.isActive -or $queuedCancel.execution.cleanupPending) { throw 'Never-claimed queued work did not cancel without cleanup authority.' }
    Add-RecoveryCheck 'Queued cancellation completes with no live claimer or Docker worker authority' @{ executionId = $queuedStart.executionId }

    $currentCase = 'broker-hard-exit'
    $broker = Start-RecoveryBroker
    [void](Wait-RecoveryReady)
    $run = New-RecoveryRun 'BROKER'
    $requestId = [Guid]::NewGuid().ToString('N')
    $started = Start-RecoveryRun $run $requestId
    $owned = Wait-RecoveryActiveWorker $started.executionId
    Assert-RecoveryBlocked $run $other
    Stop-RecoveryBroker $broker
    [void](Assert-WorkerContainer $owned)
    [void](Wait-RecoveryCondition { $r=(Invoke-RecoveryHttp GET '/api/agents/runtime').Value; if(-not $r.dryRunAvailable){return $r}; return $null } 40 'broker lease expiry')
    Assert-RecoveryBlocked $run $other -AllowUnavailable
    $terminal = Wait-RecoveryCondition { $s=Assert-WorkerContainer $owned; if(-not $s.State.Running){return $s}; return $null } $limits.WorkerSeconds 'finite daemon worker termination after broker exit'
    if ($terminal.State.ExitCode -ne 0) { throw 'The orphaned trusted worker did not finish its finite normal output.' }
    $log = Invoke-WorkerDocker @('logs','--tail','32',$owned.containerId) $workerPolicy.CleanupMilliseconds -HardDeadline (Get-RecoveryDeadline 5)
    if ($log.StdoutTruncated -or $log.StderrTruncated) { throw 'Worker protocol logs exceeded the acceptance bound.' }
    $frames = @($log.Stdout -split '\r?\n' | Where-Object { $_ } | ForEach-Object { ConvertFrom-Json -InputObject $_ -AsHashtable -Depth 24 } | Where-Object { $_.type -ceq 'result' })
    if ($frames.Count -ne 1) { throw 'A canonical actual-worker result was not retained.' }
    $fenceProof = Assert-RecoveryStaleResult $owned $frames[0]
    if (-not $fenceProof.canonicalResult) { throw 'The broker crash result fixture is incomplete.' }
    $retry = Start-RecoveryRun $run $requestId
    if ($retry.executionId -cne $started.executionId) { throw 'Retry created replacement work before cleanup.' }
    $broker = Start-RecoveryBroker
    [void](Wait-RecoveryClean $run $started.executionId $owned.containerId)
    Add-RecoveryCheck 'Actual broker hard exit retains locks, rejects the actual old result and reconciles exact worker cleanup' @{ executionId = $started.executionId; containerId = $owned.containerId; fences = $fenceProof }

    $currentCase = 'api-hard-exit'
    $apiRun = New-RecoveryRun 'API'
    $apiRequestId = [Guid]::NewGuid().ToString('N')
    $apiStart = Start-RecoveryRun $apiRun $apiRequestId
    $apiOwned = Wait-RecoveryActiveWorker $apiStart.executionId
    Assert-RecoveryBlocked $apiRun $other
    [void](Assert-RecoveryApp)
    [void](Invoke-WorkerDocker @('kill','--signal','KILL',$IsolatedAppContainerId) $workerPolicy.CleanupMilliseconds -HardDeadline (Get-RecoveryDeadline 5))
    $appKilled = $true
    [void](Assert-RecoveryApp)
    [void](Invoke-WorkerDocker @('start',$IsolatedAppContainerId) $workerPolicy.OperationMilliseconds -HardDeadline (Get-RecoveryDeadline 45))
    $appKilled = $false
    [void](Wait-RecoveryCondition { $h=(Invoke-RecoveryHttp GET '/api/health').Value; if($h.status -ceq 'ok'){return $h}; return $null } 35 'isolated app restart')
    $pending = (Invoke-RecoveryHttp GET ('/api/agents/runs/' + [Uri]::EscapeDataString($apiRun.ticketKey))).Value
    if ($pending.execution.executionId -cne $apiStart.executionId -or -not $pending.isActive -or -not $pending.execution.cleanupPending -or $pending.execution.state -cne 'cancelling') { throw 'API restart did not retain persisted external cleanup ownership.' }
    Stop-RecoveryBroker $broker
    Assert-RecoveryBlocked $apiRun $other -AllowUnavailable
    $apiRetry = Start-RecoveryRun $apiRun $apiRequestId
    if ($apiRetry.executionId -cne $apiStart.executionId) { throw 'API restart retry replaced unresolved work.' }
    $apiFences = Assert-RecoveryStaleResult $apiOwned
    $broker = Start-RecoveryBroker
    [void](Wait-RecoveryClean $apiRun $apiStart.executionId $apiOwned.containerId)
    Add-RecoveryCheck 'API SIGKILL/start preserves cleanup-pending ownership and rejects stale callbacks before exact broker reconciliation' @{ executionId = $apiStart.executionId; containerId = $apiOwned.containerId; fences = $apiFences }

    $currentCase = 'fresh-work-after-cleanup'
    $next = Start-RecoveryRun $other ([Guid]::NewGuid().ToString('N'))
    [void](Invoke-RecoveryHttp POST ('/api/agents/runs/' + [Uri]::EscapeDataString($other.ticketKey) + '/cancel') @{ executionId = $next.executionId })
    [void](Wait-RecoveryCondition { $r=(Invoke-RecoveryHttp GET ('/api/agents/runs/' + [Uri]::EscapeDataString($other.ticketKey))).Value; if(-not $r.isActive -and -not $r.execution.cleanupPending){return $r}; return $null } $limits.RecoverySeconds 'new explicit work terminal cleanup')
    Add-RecoveryCheck 'Fresh explicit work is accepted only after the prior cleanup reservation is released' @{ executionId = $next.executionId }
    $success = $true
} catch {
    $checks.Add([ordered]@{ name = $currentCase; status = 'failed'; detail = 'Acceptance stopped at this case. No private protocol body or credential is included.'; scriptLine = $_.InvocationInfo.ScriptLineNumber; httpFailure = $lastHttpFailure; condition = $lastConditionDescription; pollFailure = $lastPollFailure })
    Write-Warning ('Recovery acceptance failed at case: ' + $currentCase)
} finally {
    $deadline = [DateTimeOffset]::UtcNow.AddSeconds($limits.CleanupSeconds)
    foreach ($ownedBroker in $brokers) {
        try { Stop-RecoveryBroker $ownedBroker } catch { $cleanupSucceeded = $false }
    }
    if ($appKilled -and $null -ne $workerDocker) {
        try { [void](Assert-RecoveryApp); [void](Invoke-WorkerDocker @('start',$IsolatedAppContainerId) $workerPolicy.OperationMilliseconds -HardDeadline $deadline); $appKilled = $false } catch { $cleanupSucceeded = $false }
    }
    if ($preflightAccepted -and $null -ne $client -and $null -ne $pairing) {
        try {
            foreach ($key in $ownedRuns) {
                $path = '/api/agents/runs/' + [Uri]::EscapeDataString($key)
                $run = (Invoke-RecoveryHttp GET $path).Value
                if ($run.isActive -and $run.execution.executionId) { [void](Invoke-RecoveryHttp POST ($path + '/cancel') @{ executionId = $run.execution.executionId }) }
            }
            $last = Read-RecoveryLedger
            if ($null -ne $last -and -not $last.cleanupAcknowledged) {
                $finalBroker = Start-RecoveryBroker
                try { [void](Wait-RecoveryReady) } finally { Stop-RecoveryBroker $finalBroker }
            }
            $last = Read-RecoveryLedger
            if ($null -ne $last -and -not $last.cleanupAcknowledged) { $cleanupSucceeded = $false }
        } catch { $cleanupSucceeded = $false }
    }
    if ($reportPath) {
        $processes = @($brokers | ForEach-Object { @{ pid = $_.Id; closed = $_.Closed } })
        $report = [ordered]@{ schemaVersion = 1; scope = 'phase4gb-owned-docker-recovery'; testId = $testId; passed = ($success -and $cleanupSucceeded); cleanupConfirmed = $cleanupSucceeded; checks = $checks.ToArray(); appContainerId = $IsolatedAppContainerId; expectedAppImageId = $ExpectedImageId; project = $ExpectedComposeProject; ownedWorkerIds = @($ownedWorkerIds | ForEach-Object { $_ }); brokerProcesses = $processes; providerVerified = $false; realExecutionEnabled = $false; safeForUnattendedExecution = $false; wholeControllerDeathVerified = $false }
        Write-WorkerJson $reportPath $report $limits.ResponseBytes
        Write-Output ('Sanitized recovery report: ' + $reportPath)
    }
    if ($null -ne $client) { $client.Dispose() }
    if ($null -ne $handler) { $handler.Dispose() }
    $pairing = $null
}
if (-not $success -or -not $cleanupSucceeded) { exit 1 }
exit 0
