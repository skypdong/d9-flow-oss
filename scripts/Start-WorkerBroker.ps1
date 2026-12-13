#requires -Version 7.0
<#
.SYNOPSIS
Runs one explicitly paired foreground Docker SAMPLE broker without a host listener or app deployment.
.PARAMETER PairingDirectory
Existing generated d9 Flow-only private directory created by Initialize-WorkerBroker.ps1.
.PARAMETER SelfTest
Exercises generated private fixtures and fake coordinator/daemon responses without Docker or network calls.
.PARAMETER AnalysisFixture
Selects only the separate v2 deterministic pipeline and pairing; resource budgets remain fixed.
.OUTPUTS
Sanitized lifecycle messages only. No pairing capability, intake, host configuration or worker content is printed.
#>
[CmdletBinding()]
param([string]$PairingDirectory = '', [switch]$SelfTest, [switch]$AnalysisFixture)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'lib/WorkerDocker.ps1')
if ($AnalysisFixture) { if (-not $SelfTest -and -not $PairingDirectory) { throw 'Supply the explicit separate v2 pairing directory.' }; Use-WorkerAnalysisFixture }
$repositoryRoot = Split-Path -Parent $PSScriptRoot
$pairing = $null
$stateDirectory = ''
$ledgerPath = ''
$identityPath = ''
$brokerLock = $null
$client = $null
$handler = $null
$script:ledger = $null
$script:session = $null
$script:brokerId = ''
$script:sessionId = [Guid]::NewGuid().ToString('N')
$script:activeCommand = $null
$script:closing = $false
$script:claimRequest = $null
$script:identityRecord = $null
$jobFields = @('jobId','executionId','runId','leaseId','fence','nonce','imageId','profileHash','deadlineAt','containerId','action','workerInput')
$inputFields = @('protocolVersion','jobId','executionId','runId','nonce','fence','profileHash')
$artifactPaths = @('analysis/orchestrator-intake.json','analysis/ba-analysis.json','assignments/orchestrator-decision.json','analysis/requirements.md','analysis/specification.md','analysis/requirement-summary.md','analysis/scope-map.md','analysis/implementation-plan.md','analysis/checklist.md','analysis/open-questions.md')

<#
.SYNOPSIS
Refuses every origin except the explicitly reviewed numeric-loopback validation app.
#>
function Assert-WorkerOrigin {
    param([string]$Origin)
    $uri = [Uri]$Origin
    if (-not $uri.IsAbsoluteUri -or $uri.Scheme -cne 'http' -or $uri.Host -cne '127.0.0.1' -or $uri.Port -ne 5196 -or $uri.UserInfo -or $uri.Query -or $uri.Fragment -or $uri.AbsolutePath -cne '/') { throw 'The broker accepts only the fixed numeric-loopback app origin.' }
}

<#
.SYNOPSIS
Creates a direct-only client handler without ambient proxy, redirect or cookie forwarding.
#>
function New-WorkerHttpHandler {
    $value = [Net.Http.HttpClientHandler]::new()
    $value.UseProxy = $false
    $value.AllowAutoRedirect = $false
    $value.UseCookies = $false
    return $value
}

<#
.SYNOPSIS
Posts a bounded authenticated body to one fixed numeric-loopback app without proxies or redirects.
#>
function Invoke-WorkerBroker {
    param([ValidateSet('register','claim','heartbeat','result','cleanup')][string]$Operation, $Body)
    Assert-WorkerOrigin $workerPolicy.AppOrigin
    $json = $Body | ConvertTo-Json -Depth 24 -Compress
    if ([Text.Encoding]::UTF8.GetByteCount($json) -gt 1048576) { throw 'Broker request exceeds its configured bound.' }
    $request = [Net.Http.HttpRequestMessage]::new([Net.Http.HttpMethod]::Post, $workerPolicy.AppOrigin + ('/api/worker-broker/v' + $workerPolicy.ProtocolVersion + '/') + $Operation)
    $cancellation = [Threading.CancellationTokenSource]::new($workerPolicy.HttpMilliseconds)
    $response = $null
    try {
        $request.Headers.Authorization = [Net.Http.Headers.AuthenticationHeaderValue]::new('Bearer', $pairing.capability)
        $request.Content = [Net.Http.StringContent]::new($json, [Text.Encoding]::UTF8, 'application/json')
        $response = $client.SendAsync($request, [Net.Http.HttpCompletionOption]::ResponseHeadersRead, $cancellation.Token).GetAwaiter().GetResult()
        $stream = $response.Content.ReadAsStreamAsync($cancellation.Token).GetAwaiter().GetResult()
        $text = [D9BrokerStreams]::ReadBoundedAsync($stream, 1048576, $cancellation.Token).GetAwaiter().GetResult()
        if (-not $response.IsSuccessStatusCode) { throw 'The coordinator refused this broker operation; ownership remains reserved.' }
        $fields = switch ($Operation) {
            register { @('protocolVersion','serverEpoch','brokerId','sessionId','ready','effectiveWorkerLimit','leaseSeconds','heartbeatSeconds','recoveries') }
            claim { @('protocolVersion','serverEpoch','job') }
            heartbeat { @('protocolVersion','serverEpoch','ready','action','job') }
            result { @('protocolVersion','serverEpoch','accepted','state') }
            cleanup { @('protocolVersion','serverEpoch','accepted','state','run') }
        }
        $value = ConvertFrom-WorkerJson $text $fields 1048576
        if ($value.protocolVersion -ne $workerPolicy.ProtocolVersion -or $value.serverEpoch -isnot [string] -or -not $value.serverEpoch) { throw 'The coordinator returned an incompatible protocol envelope.' }
        if ($Operation -cne 'register' -and $value.serverEpoch -cne $session.serverEpoch) { throw 'The coordinator restarted; exact cleanup reconciliation is required.' }
        return $value
    } catch { throw 'The fixed loopback coordinator operation failed or was refused. No new worker will be started.' }
    finally { if ($null -ne $response) { $response.Dispose() }; $request.Dispose(); $cancellation.Dispose() }
}

<#
.SYNOPSIS
Creates one strict transport envelope with a fresh idempotency identity.
#>
function New-WorkerRequest {
    return [ordered]@{ protocolVersion = $workerPolicy.ProtocolVersion; brokerId = $brokerId; sessionId = $sessionId; serverEpoch = $session.serverEpoch; requestId = [Guid]::NewGuid().ToString('N') }
}

<#
.SYNOPSIS
Durably records the sole active creation/cleanup intent without storing pairing material.
#>
function Save-WorkerLedger {
    Write-WorkerJson $ledgerPath $ledger 196608
}

<#
.SYNOPSIS
Persists claim authority before HTTP and clears it durably before Docker creation is allowed.
#>
function Save-WorkerIdentity {
    Write-WorkerJson $identityPath $identityRecord $workerPolicy.IdentityLimit
}

<#
.SYNOPSIS
Recognizes only an exact interrupted pre-create claim, never an empty daemon lookup as cleanup proof.
#>
function Test-WorkerPendingClaim {
    param($Job)
    $pending = $identityRecord.pendingClaim
    return $null -ne $pending -and $pending.protocolVersion -eq $workerPolicy.ProtocolVersion -and $pending.brokerId -ceq $brokerId -and $pending.sessionId -cmatch '^[a-f0-9]{32}$' -and $pending.sessionId -cne $sessionId -and $pending.requestId -ceq $Job.leaseId -and $pending.nonce -ceq $Job.nonce -and -not $Job.containerId -and ($null -eq $ledger -or $ledger.cleanupAcknowledged)
}

<#
.SYNOPSIS
Reads a bounded ledger and refuses unknown schema or malformed ownership instead of discarding it.
#>
function Read-WorkerLedger {
    if (-not (Test-Path -LiteralPath $ledgerPath)) { return $null }
    Assert-WorkerPrivatePath $ledgerPath
    if ((Get-Item -LiteralPath $ledgerPath).Length -gt 196608) { throw 'The retained broker ledger exceeds its bound.' }
    $fields = @('schemaVersion','ownerId','jobId','imageId','profileHash','job','createIntent','containerId','terminal','removed','exitCode','resultRequest','cleanupRequest','cleanupAcknowledged','canary')
    $value = ConvertFrom-WorkerJson ([IO.File]::ReadAllText($ledgerPath)) $fields 196608
    if ($value.Count -ne $fields.Count -or $value.schemaVersion -ne $workerPolicy.ProtocolVersion -or $value.ownerId -cne $brokerId -or $value.jobId -cnotmatch '^[a-zA-Z0-9-]{1,128}$' -or $value.imageId -cne $pairing.imageId -or $value.profileHash -cne $pairing.profileHash -or ($value.containerId -and $value.containerId -cnotmatch '^[a-f0-9]{64}$')) { throw 'The retained broker ledger is unknown or incompatible; automatic recovery is refused.' }
    foreach ($field in @('createIntent','terminal','removed','cleanupAcknowledged','canary')) {
        if ($value[$field] -isnot [bool]) { throw 'The retained ledger has an invalid lifecycle field.' }
    }
    return $value
}

<#
.SYNOPSIS
Validates a server-owned lease before allowing it to influence an opaque worker input or label.
#>
function Assert-WorkerJob {
    param($Job)
    $value = ConvertFrom-WorkerJson ($Job | ConvertTo-Json -Depth 16 -Compress) $jobFields
    if ($value.Count -ne $jobFields.Count -or $value.jobId -cnotmatch '^[a-zA-Z0-9-]{1,128}$' -or $value.executionId -isnot [string] -or -not $value.executionId -or $value.executionId.Length -gt 128 -or $value.runId -isnot [string] -or -not $value.runId -or $value.runId.Length -gt 128 -or $value.leaseId -cnotmatch '^[a-f0-9]{32}$' -or $value.nonce -cnotmatch '^[a-f0-9]{32}$' -or $value.fence -lt 1 -or $value.imageId -cne $pairing.imageId -or $value.profileHash -cne $pairing.profileHash -or $value.action -cnotin @('run','cancel','reconcile') -or ($value.containerId -and $value.containerId -cnotmatch '^[a-f0-9]{64}$')) { throw 'The coordinator returned an incompatible fixed worker lease.' }
    $expectedFields = @($inputFields) + $(if ($AnalysisFixture) { @('payloadJson','payloadSha256','scenario') } else { @() })
    $identityInput = ConvertFrom-WorkerJson ($value.workerInput | ConvertTo-Json -Compress -Depth 16) $expectedFields $workerPolicy.IdentityLimit
    if ($identityInput.Count -ne $expectedFields.Count -or $identityInput.protocolVersion -ne $workerPolicy.ProtocolVersion) { throw 'Worker identity contract is incompatible.' }
    foreach ($field in @('jobId','executionId','runId','nonce','fence','profileHash')) {
        if ($identityInput[$field] -cne $value[$field]) { throw 'Worker input differs from its fenced lease.' }
    }
    if ($AnalysisFixture) {
        if ($identityInput.payloadJson -isnot [string] -or $identityInput.payloadSha256 -isnot [string] -or $identityInput.payloadSha256 -cnotmatch '^[a-f0-9]{64}$' -or $identityInput.scenario -cne $pairing.fixtureScenario) { throw 'Fixture context or operator scenario is invalid.' }
        $hash = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData([Text.Encoding]::UTF8.GetBytes($identityInput.payloadJson))).ToLowerInvariant()
        if ($hash -cne $identityInput.payloadSha256) { throw 'Captured fixture context changed after reservation.' }
    }
    [void][DateTimeOffset]::Parse($value.deadlineAt, [Globalization.CultureInfo]::InvariantCulture)
    return $value
}

<#
.SYNOPSIS
Creates one fresh durable intent before issuing any Docker create command.
#>
function New-WorkerLedger {
    param([string]$JobId, $Job, [switch]$Canary)
    $script:ledger = [ordered]@{ schemaVersion = $workerPolicy.ProtocolVersion; ownerId = $brokerId; jobId = $JobId; imageId = $pairing.imageId; profileHash = $pairing.profileHash; job = $Job; createIntent = $false; containerId = $null; terminal = $false; removed = $false; exitCode = $null; resultRequest = $null; cleanupRequest = $null; cleanupAcknowledged = $false; canary = [bool]$Canary }
    Save-WorkerLedger
}

<#
.SYNOPSIS
Recovers a lost create acknowledgement only through job labels followed by exact identity and policy validation.
#>
function Find-WorkerCreatedIdentity {
    param([DateTimeOffset]$HardDeadline = [DateTimeOffset]::MaxValue)
    $result = Invoke-WorkerDocker @('container','ls','--all','--no-trunc','--filter',('label=' + $workerPolicy.JobLabel + '=' + $ledger.jobId),'--format','{{.ID}}') $workerPolicy.CleanupMilliseconds -HardDeadline $HardDeadline
    $ids = @($result.Stdout -split '\r?\n' | Where-Object { $_ })
    if ($ids.Count -ne 1 -or $ids[0] -cnotmatch '^[a-f0-9]{64}$') { throw 'Creation is unresolved; an exact unique owned container could not be established.' }
    $ledger.containerId = $ids[0]
    [void](Assert-WorkerContainer $ledger $HardDeadline)
    Save-WorkerLedger
}

<#
.SYNOPSIS
Creates a stopped worker and persists its exact Docker ID before any start command.
#>
function New-WorkerContainer {
    param([switch]$Profile)
    $cidPath = Join-Path $stateDirectory ('create-' + $ledger.jobId + '.cid')
    Assert-WorkerUnlinkedPath $cidPath
    if (Test-Path -LiteralPath $cidPath) { throw 'A prior creation identity file remains unresolved.' }
    $arguments = Get-WorkerCreateArguments $ledger.imageId $ledger.jobId $brokerId $cidPath -Profile:$Profile
    $ledger.createIntent = $true
    Save-WorkerLedger
    $result = $null
    try { $result = Invoke-WorkerDocker $arguments -AllowFailure } catch { }
    $cid = ''
    if (Test-Path -LiteralPath $cidPath -PathType Leaf) {
        Assert-WorkerPrivatePath $cidPath
        if ((Get-Item -LiteralPath $cidPath).Length -le 128) { $cid = [IO.File]::ReadAllText($cidPath).Trim() }
    }
    $returned = if ($null -ne $result) { $result.Stdout.Trim() } else { '' }
    if ($cid -cmatch '^[a-f0-9]{64}$') { $ledger.containerId = $cid }
    elseif ($returned -cmatch '^[a-f0-9]{64}$') { $ledger.containerId = $returned }
    else { Find-WorkerCreatedIdentity }
    Save-WorkerLedger
    [void](Assert-WorkerContainerProfile $ledger -Profile:$Profile)
    if ($null -eq $result -or $result.ExitCode -ne 0 -or $result.TimedOut -or $result.StdoutTruncated -or $returned -cne $ledger.containerId -or $cid -cne $ledger.containerId) { throw 'Creation acknowledgement was incomplete; only cleanup reconciliation is permitted.' }
}

<#
.SYNOPSIS
Stops and removes only the ledger's exact owned container before acknowledging cleanup.
#>
function Remove-WorkerContainer {
    if ($ledger.removed) { return }
    $deadline = [DateTimeOffset]::UtcNow.AddMilliseconds($workerPolicy.CleanupMilliseconds)
    if (-not $ledger.containerId) {
        if ($ledger.createIntent) { Find-WorkerCreatedIdentity $deadline }
        else { $ledger.terminal = $true; $ledger.removed = $true; Save-WorkerLedger; return }
    }
    if ($ledger.terminal) {
        $exact = Invoke-WorkerDocker @('container','ls','--all','--no-trunc','--filter',('id=' + $ledger.containerId),'--format','{{.ID}}') $workerPolicy.CleanupMilliseconds -HardDeadline $deadline
        if (-not $exact.Stdout.Trim()) {
            $owned = Invoke-WorkerDocker @('container','ls','--all','--no-trunc','--filter',('label=' + $workerPolicy.JobLabel + '=' + $ledger.jobId),'--format','{{.ID}}') $workerPolicy.CleanupMilliseconds -HardDeadline $deadline
            if ($owned.Stdout.Trim()) { throw 'A worker with this job label still exists; removal recovery remains blocked.' }
            $ledger.removed = $true
            Save-WorkerLedger
            return
        }
    }
    $state = Assert-WorkerContainer $ledger $deadline
    $changedState = $state.State.Running
    if ($state.State.Running) {
        $stop = Invoke-WorkerDocker @('stop','--time','1',$ledger.containerId) $workerPolicy.CleanupMilliseconds -AllowFailure -HardDeadline $deadline
        if ($stop.ExitCode -ne 0 -or $stop.TimedOut) {
            [void](Assert-WorkerContainer $ledger $deadline)
            [void](Invoke-WorkerDocker @('kill','--signal','KILL',$ledger.containerId) $workerPolicy.CleanupMilliseconds -HardDeadline $deadline)
        }
    }
    if ($workerPolicy.ProtocolVersion -eq 1 -or $changedState) { $state = Assert-WorkerContainer $ledger $deadline }
    if ($state.State.Running) { throw 'The owned container did not reach a confirmed terminal state.' }
    $ledger.terminal = $true
    $ledger.exitCode = $state.State.ExitCode
    Save-WorkerLedger
    # Docker IDs, image and ownership labels are immutable. V2 reuses the exact terminal readback;
    # non-force rm refuses a concurrent restart. Durable terminal intent and exact absence remain required.
    if ($workerPolicy.ProtocolVersion -eq 1) { [void](Assert-WorkerContainer $ledger $deadline) }
    [void](Invoke-WorkerDocker @('container','rm',$ledger.containerId) $workerPolicy.CleanupMilliseconds -HardDeadline $deadline)
    $remaining = Invoke-WorkerDocker @('container','ls','--all','--no-trunc','--filter',('id=' + $ledger.containerId),'--format','{{.ID}}') $workerPolicy.CleanupMilliseconds -HardDeadline $deadline
    if ($remaining.Stdout.Trim()) { throw 'Exact worker removal is not confirmed.' }
    $ledger.removed = $true
    Save-WorkerLedger
}

<#
.SYNOPSIS
Removes only the generated matching CID file after terminal cleanup is durably acknowledged.
#>
function Remove-WorkerCidFile {
    if (-not $ledger.cleanupAcknowledged) { throw 'CID retention cannot end before cleanup acknowledgement.' }
    $path = Join-Path $stateDirectory ('create-' + $ledger.jobId + '.cid')
    if (-not (Test-Path -LiteralPath $path)) { return }
    Assert-WorkerPrivatePath $path
    if ((Get-Item -LiteralPath $path).Length -gt 128 -or [IO.File]::ReadAllText($path).Trim() -cne $ledger.containerId) { throw 'Retained CID file differs from acknowledged ownership.' }
    Remove-Item -LiteralPath $path -Force
}

<#
.SYNOPSIS
Registers recovery-only or fresh canary readiness without changing the session identity.
#>
function Register-WorkerSession {
    param([bool]$Ready, $Proof)
    $request = [ordered]@{ protocolVersion = $workerPolicy.ProtocolVersion; brokerId = $brokerId; sessionId = $sessionId; requestId = [Guid]::NewGuid().ToString('N'); imageId = $pairing.imageId; profileHash = $pairing.profileHash; ready = $Ready; proof = $Proof }
    $value = Invoke-WorkerBroker 'register' $request
    if ($value.brokerId -cne $brokerId -or $value.sessionId -cne $sessionId -or $value.ready -isnot [bool] -or $value.ready -ne $Ready -or $value.effectiveWorkerLimit -ne 1 -or $value.leaseSeconds -ne 30 -or $value.heartbeatSeconds -ne 2) { throw 'Broker registration did not acknowledge the fixed one-worker protocol.' }
    $script:session = $value
    return $value
}

<#
.SYNOPSIS
Refreshes only current fenced ownership and propagates server cancellation/reconciliation authority.
#>
function Send-WorkerHeartbeat {
    param([ValidateSet('idle','starting','running','terminal')][string]$State, $Job = $null)
    $request = New-WorkerRequest
    $request.jobId = if ($null -ne $Job) { $Job.jobId } else { $null }
    $request.leaseId = if ($null -ne $Job) { $Job.leaseId } else { $null }
    $request.fence = if ($null -ne $Job) { $Job.fence } else { $null }
    $request.containerId = if ($null -ne $Job) { $ledger.containerId } else { $null }
    $request.state = $State
    $value = Invoke-WorkerBroker 'heartbeat' $request
    if ($value.action -cnotin @('idle','continue','cancel','reconcile') -or $value.ready -isnot [bool]) { throw 'Heartbeat response is incompatible.' }
    if ($null -ne $Job) {
        if ($null -eq $value.job) { throw 'The coordinator lost current worker ownership.' }
        $updated = Assert-WorkerJob $value.job
        foreach ($field in @('jobId','executionId','runId','leaseId','fence','nonce','imageId','profileHash')) {
            if ($updated[$field] -cne $Job[$field]) { throw 'Worker ownership changed; cleanup reconciliation is required.' }
        }
    }
    return $value
}

<#
.SYNOPSIS
Checks exact result identities and the closed artifact set before forwarding sample text.
#>
function ConvertFrom-WorkerFrames {
    param([string]$Text, $Job)
    $result = $null
    $completed = [Collections.Generic.List[string]]::new()
    $expectedStages = if ($AnalysisFixture -and $Job.workerInput.scenario -cne 'ready') { @('intake','analysis') } else { @('intake','analysis','assignment') }
    $lines = @($Text -split '\r?\n' | Where-Object { $_ })
    if ($lines.Count -gt 32) { throw 'Worker emitted too many protocol frames.' }
    foreach ($line in $lines) {
        $frame = ConvertFrom-WorkerJson $line (@('type') + $inputFields + @('stage','message','artifacts','payloadSha256','fixtureOutcome','completedStages')) 61440
        foreach ($field in $inputFields) {
            $expected = if ($field -ceq 'protocolVersion') { $workerPolicy.ProtocolVersion } else { $Job.workerInput[$field] }
            if ($frame[$field] -cne $expected) { throw 'Worker output does not match its exact fenced input.' }
        }
        if ($AnalysisFixture -and $frame.payloadSha256 -cne $Job.workerInput.payloadSha256) { throw 'Fixture output context differs from its lease.' }
        if ($frame.type -ceq 'progress') {
            if ($AnalysisFixture) { if ($frame.Count -ne ($inputFields.Count + 3) -or $completed.Count -ge $expectedStages.Count -or $frame.stage -cne $expectedStages[$completed.Count]) { throw 'Fixture progress is missing, duplicated or out of order.' }; $completed.Add($frame.stage) } if ($null -ne $result) { throw 'Progress after the final result is refused.' }; continue }
        if ($frame.type -cne 'result' -or $null -ne $result) { throw 'Worker did not emit one canonical result frame.' }
        $result = $frame
    }
    $expectedPaths = @($artifactPaths)
    if ($AnalysisFixture) {
        if ($Job.workerInput.scenario -cne 'ready') { $expectedPaths = @($artifactPaths | Where-Object { $_ -cnotin @('assignments/orchestrator-decision.json','analysis/specification.md') }) }
        if ($null -eq $result -or $result.fixtureOutcome -cne $Job.workerInput.scenario -or $result.completedStages -isnot [array] -or ($result.completedStages -join ',') -cne ($expectedStages -join ',') -or ($completed -join ',') -cne ($expectedStages -join ',')) { throw 'Fixture outcome or validated stages differ from the operator-owned case.' }
    }
    if ($null -eq $result -or $result.Count -ne ($inputFields.Count + $(if ($AnalysisFixture) { 5 } else { 2 })) -or @($result.artifacts).Count -ne $expectedPaths.Count) { throw 'Worker result is incomplete.' }
    $paths = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    foreach ($artifact in $result.artifacts) {
        if ($artifact.Count -ne 2 -or -not $artifact.Contains('path') -or -not $artifact.Contains('content') -or $artifact.path -cnotin $expectedPaths -or -not $paths.Add($artifact.path) -or $artifact.content -isnot [string] -or [Text.Encoding]::UTF8.GetByteCount($artifact.content) -gt 65536) { throw 'Worker result contains an invalid, duplicate or oversized artifact.' }
    }
    return $result
}

<#
.SYNOPSIS
Builds a cleanup acknowledgement only after exact terminal/removal confirmation.
#>
function Send-WorkerCleanup {
    param($Job, [ValidateSet('completed','cancelled','interrupted','failed')][string]$Reason)
    if (-not $ledger.terminal -or -not $ledger.removed) { throw 'Cleanup acknowledgement requires confirmed terminal removal.' }
    if ($null -eq $ledger.cleanupRequest) {
        $request = New-WorkerRequest
        foreach ($field in @('jobId','executionId','runId','leaseId','fence')) { $request[$field] = $Job[$field] }
        $request.containerId = $ledger.containerId
        $request.created = [bool]$ledger.containerId
        $request.terminal = $true
        $request.removed = $true
        $request.exitCode = $ledger.exitCode
        $request.reason = $Reason
        $ledger.cleanupRequest = $request
        Save-WorkerLedger
    }
    $ledger.cleanupRequest.sessionId = $sessionId
    $ledger.cleanupRequest.serverEpoch = $session.serverEpoch
    $response = Invoke-WorkerBroker 'cleanup' $ledger.cleanupRequest
    if ($response.accepted -ne $true -or $response.state -cnotin @('completed','failed','cancelled','interrupted')) { throw 'The coordinator did not acknowledge terminal cleanup.' }
    $ledger.cleanupAcknowledged = $true
    Save-WorkerLedger
    Remove-WorkerCidFile
}

<#
.SYNOPSIS
Runs the actual-profile canary, confirms cleanup and converts measured fields into the strict registration proof.
#>
function Test-WorkerActualProfile {
    New-WorkerLedger ([Guid]::NewGuid().ToString('N')) $null -Canary
    New-WorkerContainer -Profile
    $command = Start-WorkerProcess $workerDocker.Path (@('--config',$workerDocker.Config,'--host',$workerPolicy.DockerHost,'start','--attach',$ledger.containerId)) $stateDirectory
    $script:activeCommand = $command
    $script:activeCommand = $null
    $result = Complete-WorkerProcess $command $workerPolicy.WorkerMilliseconds
    $state = Assert-WorkerContainerProfile $ledger -Profile
    if ($result.ExitCode -ne 0 -or $result.TimedOut -or $result.StdoutTruncated -or $result.StderrTruncated -or $state.State.Running -or $state.State.ExitCode -ne 0 -or $state.State.OOMKilled) { throw 'The actual worker profile canary did not terminate successfully.' }
    $canary = Assert-WorkerCanary $result.Stdout
    Remove-WorkerContainer
    $ledger.cleanupAcknowledged = $true
    Save-WorkerLedger
    Remove-WorkerCidFile
    return [ordered]@{ memoryMax = [string]$canary.memoryMax; memorySwapMax = [string]$canary.memorySwapMax; cpuMax = [string]$canary.cpuMax; pidsMax = [string]$canary.pidsMax; nofile = [string]$canary.nofile; uid = [string]$canary.uid; capEff = [string]$canary.capEff; noNewPrivs = [string]$canary.noNewPrivs; interfaces = [string]$canary.interfaces[0]; tmpBytes = [string]$canary.tmpBytes; outputBytes = [string]$canary.outputBytes; init = $true; readonlyRoot = $true }
}

<#
.SYNOPSIS
Reconciles retained exact ownership before the session can advertise readiness or claim new work.
#>
function Repair-WorkerOwnership {
    param($Recoveries)
    $recoveries = @($Recoveries)
    if ($recoveries.Count -gt 1) { throw 'The coordinator returned more than one recovery for a one-worker broker.' }
    if ($recoveries.Count -eq 1) {
        $job = Assert-WorkerJob $recoveries[0]
        if ($null -eq $ledger -or $ledger.canary -or $ledger.jobId -cne $job.jobId) {
            if (-not (Test-WorkerPendingClaim $job)) { throw 'Active coordinator ownership lacks its durable local ledger; automatic cleanup is refused.' }
            New-WorkerLedger $job.jobId $job
        }
        if ($job.containerId -and $ledger.containerId -and $job.containerId -cne $ledger.containerId) { throw 'The coordinator and ledger disagree about the exact container.' }
        $ledger.job = $job
        $ledger.cleanupRequest = $null
        Save-WorkerLedger
        Remove-WorkerContainer
        Send-WorkerCleanup $job 'interrupted'
    } elseif ($null -ne $ledger -and -not $ledger.cleanupAcknowledged) {
        Remove-WorkerContainer
        if ($ledger.canary) { $ledger.cleanupAcknowledged = $true; Save-WorkerLedger; Remove-WorkerCidFile }
        elseif ($null -ne $ledger.cleanupRequest) { Send-WorkerCleanup $ledger.job $ledger.cleanupRequest.reason }
        else { throw 'Retained worker ownership has no matching coordinator recovery; the broker remains blocked.' }
    }
    $identityRecord.pendingClaim = $null
    Save-WorkerIdentity
}

<#
.SYNOPSIS
Executes one fixed job while keeping cancellation and lease heartbeats responsive.
#>
function Invoke-WorkerJob {
    param($Job)
    $job = Assert-WorkerJob $Job
    if ($job.action -cne 'run') { throw 'Only a fresh run lease can start a container.' }
    New-WorkerLedger $job.jobId $job
    $identityRecord.pendingClaim = $null
    Save-WorkerIdentity
    $reason = 'failed'
    try {
        if ([DateTimeOffset]::Parse($job.deadlineAt) -le [DateTimeOffset]::UtcNow) { throw 'The worker lease deadline expired before creation.' }
        $heartbeat = Send-WorkerHeartbeat 'starting' $job
        if ($heartbeat.action -cin @('cancel','reconcile')) { $reason = if ($heartbeat.action -ceq 'cancel') { 'cancelled' } else { 'interrupted' }; return }
        New-WorkerContainer
        $heartbeat = Send-WorkerHeartbeat 'starting' $job
        if ($heartbeat.action -cin @('cancel','reconcile')) { $reason = if ($heartbeat.action -ceq 'cancel') { 'cancelled' } else { 'interrupted' }; return }
        $inputText = $job.workerInput | ConvertTo-Json -Compress -Depth 16
        if ([Text.Encoding]::UTF8.GetByteCount($inputText) -gt $workerPolicy.IdentityLimit) { throw 'Worker input exceeds its identity-only bound.' }
        [void](Assert-WorkerContainerProfile $ledger)
        $command = Start-WorkerProcess $workerDocker.Path (@('--config',$workerDocker.Config,'--host',$workerPolicy.DockerHost,'start','--attach','--interactive',$ledger.containerId)) $stateDirectory $inputText
        $script:activeCommand = $command
        $deadline = [DateTimeOffset]::UtcNow.AddMilliseconds($workerPolicy.WorkerMilliseconds)
        $leaseDeadline = [DateTimeOffset]::Parse($job.deadlineAt)
        if ($leaseDeadline -lt $deadline) { $deadline = $leaseDeadline }
        $nextHeartbeat = [DateTimeOffset]::UtcNow
        while (-not $command.Process.HasExited) {
            if ([DateTimeOffset]::UtcNow -ge $deadline) { throw 'The trusted sample worker exceeded its finite deadline.' }
            if ([DateTimeOffset]::UtcNow -ge $nextHeartbeat) {
                $heartbeat = Send-WorkerHeartbeat 'running' $job
                $nextHeartbeat = [DateTimeOffset]::UtcNow.AddMilliseconds($workerPolicy.HeartbeatMilliseconds)
                if ($heartbeat.action -cin @('cancel','reconcile')) { $reason = if ($heartbeat.action -ceq 'cancel') { 'cancelled' } else { 'interrupted' }; return }
            }
            [void]$command.Process.WaitForExit(100)
        }
        $script:activeCommand = $null
        $output = Complete-WorkerProcess $command $workerPolicy.CleanupMilliseconds
        $state = Assert-WorkerContainerProfile $ledger
        if ($output.ExitCode -ne 0 -or $output.TimedOut -or $output.StdoutTruncated -or $output.StderrTruncated -or $state.State.Running -or $state.State.ExitCode -ne 0 -or $state.State.OOMKilled) { throw 'The trusted sample worker did not finish with a bounded successful result.' }
        $result = ConvertFrom-WorkerFrames $output.Stdout $job
        $request = New-WorkerRequest
        foreach ($field in @('jobId','executionId','runId','leaseId','fence')) { $request[$field] = $job[$field] }
        $request.containerId = $ledger.containerId
        $request.exitCode = 0
        $request.workerResult = $result
        $request.stdout = $output.Stdout
        $request.stderr = $output.Stderr
        $ledger.resultRequest = $request
        Save-WorkerLedger
        $response = Invoke-WorkerBroker 'result' $request
        if ($response.accepted -ne $true -or $response.state -cne 'awaiting-cleanup') { throw 'The coordinator did not quarantine the sample result.' }
        $reason = 'completed'
    } finally {
        Remove-WorkerContainer
        if ($null -ne $activeCommand) {
            $ownedCommand = $activeCommand
            $script:activeCommand = $null
            [void](Complete-WorkerProcess $ownedCommand $workerPolicy.CleanupMilliseconds)
        }
        Send-WorkerCleanup $job $reason
    }
    Write-Output 'The fixed Docker SAMPLE job reached acknowledged terminal cleanup.'
}

<#
.SYNOPSIS
Exercises host refusal, bounded streams and restart/acknowledgement recovery with disposable fixtures only.
#>
function Invoke-WorkerBrokerSelfTest {
    $fixtureName = 'd9-broker-selftest-' + [Guid]::NewGuid().ToString('N')
    $fixtureRoot = Join-Path ([IO.Path]::GetTempPath()) $fixtureName
    New-WorkerPrivateDirectory $fixtureRoot
    $checks = [Collections.Generic.List[string]]::new()
    try {
        Assert-WorkerOrigin $workerPolicy.AppOrigin
        foreach ($origin in @('http://localhost:5196','http://127.0.0.1:5180','https://127.0.0.1:5196','http://127.0.0.1:5196/path','http://127.0.0.1:5196/?x=1','http://user@127.0.0.1:5196','http://127.0.0.1.evil:5196')) {
            $refused = $false
            try { Assert-WorkerOrigin $origin } catch { $refused = $true }
            if (-not $refused) { throw 'Invalid origin was accepted.' }
        }
        $testHandler = New-WorkerHttpHandler
        try {
            if ($testHandler.UseProxy -or $testHandler.AllowAutoRedirect -or $testHandler.UseCookies) { throw 'HTTP ambient authority was enabled.' }
        } finally { $testHandler.Dispose() }
        $checks.Add('PASS: only fixed numeric loopback is accepted; proxy, redirects and cookies are disabled.')

        foreach ($text in @('{"version":1,"version":1}','{"unknown":1}','[]','{malformed')) {
            $refused = $false
            try { [void](ConvertFrom-WorkerJson $text @('version')) } catch { $refused = $true }
            if (-not $refused) { throw 'Malformed or duplicate JSON was accepted.' }
        }
        $refused = $false
        try { [void](ConvertFrom-WorkerJson ('{"version":"' + ('x' * 80) + '"}') @('version') 32) } catch { $refused = $true }
        if (-not $refused) { throw 'Oversized JSON was accepted.' }
        $checks.Add('PASS: duplicate, unknown, malformed and oversized protocol JSON is refused.')

        $private = Join-Path $fixtureRoot 'private'
        New-WorkerPrivateDirectory $private
        Write-WorkerJson (Join-Path $private 'fixture.json') @{ version = 1 } -CreateOnly
        Assert-WorkerPrivatePath (Join-Path $private 'fixture.json')
        $link = Join-Path $fixtureRoot 'linked'
        [void](New-Item -ItemType Junction -Path $link -Target $private)
        try {
            $refused = $false
            try { Assert-WorkerUnlinkedPath (Join-Path $link 'fixture.json') } catch { $refused = $true }
            if (-not $refused) { throw 'Linked private material was accepted.' }
        } finally { Remove-Item -LiteralPath $link -Force }
        $lock = [IO.File]::Open((Join-Path $private 'lock'), [IO.FileMode]::OpenOrCreate, [IO.FileAccess]::ReadWrite, [IO.FileShare]::None)
        try {
            $refused = $false
            try { $other = [IO.File]::Open((Join-Path $private 'lock'), [IO.FileMode]::OpenOrCreate, [IO.FileAccess]::ReadWrite, [IO.FileShare]::None); $other.Dispose() } catch { $refused = $true }
            if (-not $refused) { throw 'Exclusive foreground ownership was not enforced.' }
        } finally { $lock.Dispose() }
        $checks.Add('PASS: generated files have owner-only access; linked ancestors and a second foreground owner are refused.')

        $executable = Join-Path $PSHOME 'pwsh.exe'
        $flood = '$b=[byte[]]::new(8192);for($i=0;$i -lt 32;$i++){[Console]::OpenStandardOutput().Write($b);[Console]::OpenStandardError().Write($b)}'
        $owned = Start-WorkerProcess $executable @('-NoLogo','-NoProfile','-Command',$flood) $fixtureRoot
        $capture = Complete-WorkerProcess $owned 10000
        if ($capture.ExitCode -ne 0 -or $capture.TimedOut -or $capture.StdoutBytes -ne 262144 -or $capture.StderrBytes -ne 262144 -or -not $capture.StdoutTruncated -or -not $capture.StderrTruncated -or [Text.Encoding]::UTF8.GetByteCount($capture.Stdout) -ne $workerPolicy.StreamLimit -or [Text.Encoding]::UTF8.GetByteCount($capture.Stderr) -ne $workerPolicy.StreamLimit) { throw 'Independent bounded drains did not retain/count both streams correctly.' }
        $owned = Start-WorkerProcess $executable @('-NoLogo','-NoProfile','-Command','Start-Sleep -Seconds 3') $fixtureRoot
        $watch = [Diagnostics.Stopwatch]::StartNew()
        $capture = Complete-WorkerProcess $owned 100 ([DateTimeOffset]::UtcNow.AddSeconds(2))
        if (-not $capture.TimedOut -or $watch.ElapsedMilliseconds -gt 3000) { throw 'Owned process deadline/cleanup did not remain bounded.' }
        $marker = Join-Path $fixtureRoot 'expired-command-must-not-start'
        $markerCommand = "[IO.File]::WriteAllText('" + $marker.Replace("'","''") + "','started')"
        $refused = $false
        try { [void](Start-WorkerProcess $executable @('-NoLogo','-NoProfile','-Command',$markerCommand) $fixtureRoot -HardDeadline ([DateTimeOffset]::UtcNow.AddSeconds(-1))) } catch { $refused = $true }
        if (-not $refused -or (Test-Path -LiteralPath $marker)) { throw 'An expired deadline dispatched a child process.' }
        $script:workerDocker = @{ Path = $executable; Config = $fixtureRoot; Directory = $fixtureRoot }
        $refused = $false
        try { [void](Invoke-WorkerDocker @('-NoLogo','-NoProfile','-Command',$markerCommand) -HardDeadline ([DateTimeOffset]::UtcNow.AddSeconds(-1))) } catch { $refused = $true }
        $script:workerDocker = $null
        if (-not $refused -or (Test-Path -LiteralPath $marker)) { throw 'An expired Docker budget dispatched an owned command.' }
        $checks.Add('PASS: both streams drain with 64KiB caps; shared deadlines terminate stalls and expired budgets dispatch no marker process.')

        $script:brokerId = 'a' * 32
        $script:pairing = @{ imageId = 'sha256:' + ('b' * 64); profileHash = $workerPolicy.ProfileHash; fixtureScenario = 'ready' }
        $script:stateDirectory = $private
        $script:ledgerPath = Join-Path $private 'ledger.json'
        $script:identityPath = Join-Path $private 'identity.json'
        $script:identityRecord = @{ protocolVersion = $workerPolicy.ProtocolVersion; brokerId = $brokerId; pendingClaim = $null }
        Save-WorkerIdentity
        New-WorkerLedger ('c' * 32) $null -Canary
        $ledger.containerId = 'd' * 64
        $labels = @{ $workerPolicy.JobLabel = $ledger.jobId; $workerPolicy.PolicyLabel = $ledger.profileHash; $workerPolicy.OwnerLabel = $ledger.ownerId }
        $observed = @{ Id = $ledger.containerId; Image = $ledger.imageId; Config = @{ Labels = $labels } }
        if (-not (Test-WorkerContainerIdentity $ledger $observed)) { throw 'Matching exact ownership was refused.' }
        foreach ($field in @('Id','Image','job','policy','owner')) {
            $bad = $observed | ConvertTo-Json -Depth 8 -Compress | ConvertFrom-Json -AsHashtable
            switch ($field) {
                Id { $bad.Id = 'e' * 64 }
                Image { $bad.Image = 'sha256:' + ('e' * 64) }
                job { $bad.Config.Labels[$workerPolicy.JobLabel] = 'e' * 32 }
                policy { $bad.Config.Labels[$workerPolicy.PolicyLabel] = 'e' * 64 }
                owner { $bad.Config.Labels[$workerPolicy.OwnerLabel] = 'e' * 32 }
            }
            if (Test-WorkerContainerIdentity $ledger $bad) { throw 'Stale worker identity granted authority.' }
        }
        $checks.Add('PASS: exact container ID, immutable image, job, policy and owner labels all gate mutation.')

        $script:fakeDockerMode = 'absent'
        $script:fakeDockerCalls = [Collections.Generic.List[object]]::new()
        function Invoke-WorkerDocker {
            param([string[]]$Arguments, [int]$Milliseconds = 45000, [switch]$AllowFailure, [DateTimeOffset]$HardDeadline = [DateTimeOffset]::MaxValue)
            $script:fakeDockerCalls.Add($Arguments)
            if ($script:fakeDockerMode -ceq 'terminal-container') {
                if ($Arguments[0] -ceq 'container' -and $Arguments[1] -ceq 'inspect') { return @{Stdout=($script:fakeWorkerState | ConvertTo-Json -Depth 10 -Compress);ExitCode=0;TimedOut=$false;StdoutTruncated=$false} }
                if ($Arguments[0] -ceq 'container' -and $Arguments[1] -ceq 'rm') { if ($Arguments.Count -ne 3 -or $Arguments[2] -cne $ledger.containerId) { throw 'Fixture rm changed its exact identity or used force.' }; $script:fakeWorkerRemoved=$true; return @{Stdout=$ledger.containerId;ExitCode=0;TimedOut=$false;StdoutTruncated=$false} }
                if ($Arguments[0] -ceq 'container' -and $Arguments[1] -ceq 'ls') { return @{Stdout=$(if ($script:fakeWorkerRemoved) { '' } else { $ledger.containerId });ExitCode=0;TimedOut=$false;StdoutTruncated=$false} }
                throw 'Unexpected generated cleanup operation.'
            }

            if ($script:fakeDockerMode -ceq 'unreachable') { throw 'Generated unreachable daemon fixture.' }
            $text = if ($script:fakeDockerMode -ceq 'survivor' -and @($Arguments | Where-Object { $_ -like 'label=*' }).Count) { 'f' * 64 } else { '' }
            return @{ Stdout = $text; ExitCode = 0; TimedOut = $false; StdoutTruncated = $false }
        }
        $ledger.terminal = $true
        Save-WorkerLedger
        Remove-WorkerContainer
        if (-not $ledger.removed -or $fakeDockerCalls.Count -ne 2 -or @($fakeDockerCalls | Where-Object { $_ -contains 'rm' -or $_ -contains 'stop' }).Count) { throw 'Lost removal acknowledgement was not reconciled by exact reachable absence only.' }
        foreach ($mode in @('survivor','unreachable')) {
            $ledger.removed = $false
            $script:fakeDockerMode = $mode
            $refused = $false
            try { Remove-WorkerContainer } catch { $refused = $true }
            if (-not $refused -or $ledger.removed) { throw 'Uncertain removal was acknowledged.' }
        }
        $script:fakeDockerMode = 'absent'
        $ledger.terminal = $false
        $ledger.containerId = $null
        $ledger.createIntent = $true
        $refused = $false
        try { Remove-WorkerContainer } catch { $refused = $true }
        if (-not $refused -or $ledger.removed) { throw 'Ambiguous create with no exact ID was released.' }
        $checks.Add('PASS: lost rm ACK needs durable terminal proof plus reachable exact-ID/job-label absence; unknown create and uncertain cleanup stay blocked.')

        $script:session = @{ serverEpoch = 'new-epoch' }
        $script:sessionId = 'f' * 32
        $input = @{ protocolVersion = $workerPolicy.ProtocolVersion; jobId = '1' * 32; executionId = '2' * 32; runId = 'opaque-fixture'; nonce = '3' * 32; fence = 2; profileHash = $workerPolicy.ProfileHash }
        if ($AnalysisFixture) {
            $input.payloadJson = '{"ticketText":"generated fixture","customPrompt":"","agents":[]}'
            $input.payloadSha256 = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData([Text.Encoding]::UTF8.GetBytes($input.payloadJson))).ToLowerInvariant()
            $input.scenario = 'ready'
        }
        $job = @{ jobId = $input.jobId; executionId = $input.executionId; runId = $input.runId; leaseId = '4' * 32; fence = 2; nonce = $input.nonce; imageId = $pairing.imageId; profileHash = $pairing.profileHash; deadlineAt = [DateTimeOffset]::UtcNow.AddSeconds(60).ToString('O'); containerId = 'd' * 64; action = 'reconcile'; workerInput = $input }
        $script:ledger = $null
        $refused = $false
        try { Repair-WorkerOwnership @($job) } catch { $refused = $true }
        if (-not $refused) { throw 'Recovery without a local ledger was accepted.' }
        New-WorkerLedger $job.jobId $job
        $ledger.containerId = $job.containerId
        $ledger.terminal = $true
        $ledger.removed = $true
        $ledger.cleanupRequest = @{ protocolVersion = $workerPolicy.ProtocolVersion; brokerId = $brokerId; sessionId = 'old-session'; serverEpoch = 'old-epoch'; requestId = '5' * 32; jobId = $job.jobId; executionId = $job.executionId; runId = $job.runId; leaseId = $job.leaseId; fence = 1; containerId = $job.containerId; created = $true; terminal = $true; removed = $true; exitCode = 137; reason = 'interrupted' }
        $script:replayedCleanup = $null
        function Invoke-WorkerBroker {
            param([string]$Operation, $Body)
            if ($Operation -cne 'cleanup') { throw 'Recovery attempted an unexpected coordinator operation.' }
            $script:replayedCleanup = $Body | ConvertTo-Json -Depth 12 | ConvertFrom-Json -AsHashtable
            return @{ protocolVersion = $workerPolicy.ProtocolVersion; serverEpoch = $session.serverEpoch; accepted = $true; state = 'interrupted'; run = @{} }
        }
        Send-WorkerCleanup $job 'interrupted'
        if (-not $ledger.cleanupAcknowledged -or $replayedCleanup.requestId -cne ('5' * 32) -or $replayedCleanup.fence -ne 1 -or $replayedCleanup.sessionId -cne $sessionId -or $replayedCleanup.serverEpoch -cne $session.serverEpoch) { throw 'Terminal cleanup replay changed stable authority or retained a stale transport session.' }
        $script:ledger = $null
        $identityRecord.pendingClaim = @{ protocolVersion = $workerPolicy.ProtocolVersion; brokerId = $brokerId; sessionId = '6' * 32; serverEpoch = 'previous-epoch'; requestId = $job.leaseId; nonce = $job.nonce }
        $job.containerId = $null
        if (-not (Test-WorkerPendingClaim $job)) { throw 'A durable matching pre-create claim was not recognized.' }
        $identityRecord.pendingClaim.nonce = '7' * 32
        if (Test-WorkerPendingClaim $job) { throw 'A mismatching pre-create nonce authorized cleanup.' }
        $identityRecord.pendingClaim.nonce = $job.nonce
        Repair-WorkerOwnership @($job)
        if (-not $ledger.cleanupAcknowledged -or $ledger.createIntent -or $ledger.containerId -or $identityRecord.pendingClaim) { throw 'Lost claim ACK did not reconcile solely as proven never-created work.' }
        $checks.Add('PASS: unknown recovery stays blocked; durable pre-create claim and terminal cleanup ACK-loss recover with exact stable identities only.')
        if ($AnalysisFixture) {
            New-WorkerLedger ('8' * 32) $null -Canary
            $ledger.containerId='9' * 64; $ledger.createIntent=$true
            $script:fakeDockerMode='terminal-container'; $script:fakeWorkerRemoved=$false; $script:fakeDockerCalls.Clear()
            $script:fakeWorkerState=@{Id=$ledger.containerId;Image=$ledger.imageId;Config=@{Labels=@{$workerPolicy.JobLabel=$ledger.jobId;$workerPolicy.PolicyLabel=$ledger.profileHash;$workerPolicy.OwnerLabel=$ledger.ownerId}};State=@{Running=$false;ExitCode=0}}
            Remove-WorkerContainer
            if (-not $ledger.terminal -or -not $ledger.removed -or $fakeDockerCalls.Count -ne 3 -or @($fakeDockerCalls | Where-Object { $_ -contains 'inspect' }).Count -ne 1 -or -not $fakeWorkerRemoved) { throw 'V2 terminal cleanup did not retain exact ownership, non-force rm and absence within the same budget.' }
            $checks.Add('PASS: v2 terminal cleanup uses one exact immutable-identity readback, non-force rm and required absence confirmation without increasing deadlines.')
            $ledger.terminal=$false; $ledger.removed=$false; $script:fakeWorkerRemoved=$false; $script:fakeDockerCalls.Clear(); $fakeWorkerState.Image='sha256:' + ('f' * 64)
            $refused=$false; try { Remove-WorkerContainer } catch { $refused=$true }
            if (-not $refused -or $fakeWorkerRemoved -or $ledger.removed) { throw 'Mismatched v2 image permitted a cleanup mutation.' }
            $checks.Add('PASS: a mismatched v2 worker identity cannot reach removal or release ownership.')
            $good = Assert-WorkerJob $job
            $bad = $job | ConvertTo-Json -Depth 16 | ConvertFrom-Json -AsHashtable
            $bad.workerInput.payloadJson += ' '
            $refused = $false; try { [void](Assert-WorkerJob $bad) } catch { $refused = $true }
            if (-not $refused) { throw 'Altered fixture payload was accepted.' }
            $checks.Add('PASS: v2 fixture selection preserves all budgets and rejects changed context digests.')
            $identityRecord.pendingClaim = @{protocolVersion=2;brokerId=$brokerId;sessionId=('1' * 32);serverEpoch='fixture-epoch';requestId=('2' * 32);nonce=('3' * 32)}
            Save-WorkerIdentity
            $pending = Get-WorkerPendingClaim $stateDirectory
            $runtime = @{executor='docker-broker';broker=@{profileVersion=2};dryRunAvailable=$true;analysisAvailable=$false;liveExecutionAvailable=$false;implementationAvailable=$false}
            if (Test-WorkerFreshReadiness $runtime $pending $pending.requestId) { throw 'A previous session ready lease was accepted as new foreground readiness.' }
            if (-not (Test-WorkerFreshReadiness $runtime $pending ('4' * 32))) { throw 'A fresh bounded post-registration claim was refused.' }
            $runtime.analysisAvailable=$true
            if (Test-WorkerFreshReadiness $runtime $pending ('4' * 32)) { throw 'Readiness observation accepted a real execution capability.' }
            $identityRecord.pendingClaim=$null; Save-WorkerIdentity
            $checks.Add('PASS: fresh readiness rejects an old ready lease and any real execution flag; bounded shared reads preserve atomic journal replacement.')

        }
        $checks.ToArray() | ForEach-Object { Write-Output $_ }
        Write-Output ('PASS: ' + $checks.Count + ' broker host self-test groups; no Docker, network, provider or real pairing reads.')
    } finally {
        $script:ledger = $null
        $root = [IO.Path]::GetFullPath($fixtureRoot)
        if ($root -cne [IO.Path]::GetFullPath((Join-Path ([IO.Path]::GetTempPath()) $fixtureName)) -or (Split-Path -Leaf $root) -cnotmatch '^d9-broker-selftest-[a-f0-9]{32}$') { throw 'Generated fixture cleanup path changed.' }
        Assert-WorkerUnlinkedPath $root
        if (Test-Path -LiteralPath $root) { Remove-Item -LiteralPath $root -Recurse -Force }
    }
}

try {
    if ($SelfTest) { Invoke-WorkerBrokerSelfTest; exit 0 }
    $PairingDirectory = Resolve-WorkerPairingDirectory $PairingDirectory $repositoryRoot
    $pairing = Read-WorkerPairing $PairingDirectory
    $stateDirectory = Join-Path $PairingDirectory $workerPolicy.StateDirectory
    New-WorkerPrivateDirectory $stateDirectory
    $ledgerPath = Join-Path $stateDirectory $workerPolicy.LedgerFile
    $identityPath = Join-Path $stateDirectory 'identity.json'
    $lockPath = Join-Path $stateDirectory 'broker.lock'
    Assert-WorkerUnlinkedPath $lockPath
    $brokerLock = [IO.File]::Open($lockPath, [IO.FileMode]::OpenOrCreate, [IO.FileAccess]::ReadWrite, [IO.FileShare]::None)
    Assert-WorkerPrivatePath $lockPath
    if (Test-Path -LiteralPath $identityPath) {
        Assert-WorkerPrivatePath $identityPath
        if ((Get-Item -LiteralPath $identityPath).Length -gt $workerPolicy.IdentityLimit) { throw 'Broker identity exceeds its configured bound.' }
        $identity = ConvertFrom-WorkerJson ([IO.File]::ReadAllText($identityPath)) @('protocolVersion','brokerId','pendingClaim') $workerPolicy.IdentityLimit
        if ($identity.Count -notin @(2,3) -or $identity.protocolVersion -ne $workerPolicy.ProtocolVersion -or $identity.brokerId -cnotmatch '^[a-f0-9]{32}$') { throw 'Retained broker identity is incompatible.' }
        if ($null -ne $identity.pendingClaim) {
            $pending = ConvertFrom-WorkerJson ($identity.pendingClaim | ConvertTo-Json -Compress) @('protocolVersion','brokerId','sessionId','serverEpoch','requestId','nonce') $workerPolicy.IdentityLimit
            if ($pending.Count -ne 6 -or $pending.protocolVersion -ne $workerPolicy.ProtocolVersion -or $pending.brokerId -cne $identity.brokerId -or $pending.sessionId -cnotmatch '^[a-f0-9]{32}$' -or $pending.requestId -cnotmatch '^[a-f0-9]{32}$' -or $pending.nonce -cnotmatch '^[a-f0-9]{32}$' -or $pending.serverEpoch -isnot [string] -or -not $pending.serverEpoch) { throw 'Retained pending claim is incompatible.' }
        }
        $identity.pendingClaim = $identity.pendingClaim
        $script:identityRecord = $identity
        $script:brokerId = $identity.brokerId
    } else {
        $script:brokerId = [Guid]::NewGuid().ToString('N')
        $script:identityRecord = [ordered]@{ protocolVersion = $workerPolicy.ProtocolVersion; brokerId = $brokerId; pendingClaim = $null }
        Write-WorkerJson $identityPath $identityRecord $workerPolicy.IdentityLimit -CreateOnly
    }
    $script:ledger = Read-WorkerLedger
    Initialize-WorkerDocker $stateDirectory
    $handler = New-WorkerHttpHandler
    $client = [Net.Http.HttpClient]::new($handler)
    $client.Timeout = [TimeSpan]::FromMilliseconds($workerPolicy.HttpMilliseconds)
    $registration = Register-WorkerSession $false $null
    Repair-WorkerOwnership $registration.recoveries
    $proof = Test-WorkerActualProfile
    [void](Register-WorkerSession $true $proof)
    Write-Output 'Docker SAMPLE broker ready at the fixed loopback app. One worker; no live agent or provider access. Keep this foreground terminal open.'
    while (-not $closing) {
        [void](Send-WorkerHeartbeat 'idle')
        if ($null -eq $claimRequest) {
            $script:claimRequest = New-WorkerRequest
            $claimRequest.nonce = [Guid]::NewGuid().ToString('N')
            $identityRecord.pendingClaim = $claimRequest
            Save-WorkerIdentity
        }
        $claim = Invoke-WorkerBroker 'claim' $claimRequest
        $script:claimRequest = $null
        if ($null -ne $claim.job) {
            Invoke-WorkerJob $claim.job
        } else {
            $identityRecord.pendingClaim = $null
            Save-WorkerIdentity
        }
        Start-Sleep -Milliseconds $workerPolicy.PollMilliseconds
    }
} catch {
    if ($SelfTest) { Write-Error ('Generated broker self-test failed: ' + $_.Exception.Message) -ErrorAction Continue }
    if ($AnalysisFixture) { Write-Warning ('Fixture broker failure: ' + $_.Exception.GetType().Name + '; source line ' + $_.InvocationInfo.ScriptLineNumber + '. No private error body is included.') }
    Write-Error 'The foreground broker stopped or could not establish readiness. No replacement worker is started; unresolved ownership remains blocked until exact reconciliation.' -ErrorAction Continue
    exit 1
} finally {
    $script:closing = $true
    if ($null -ne $ledger -and -not $ledger.cleanupAcknowledged -and $null -ne $workerDocker) {
        try { Remove-WorkerContainer } catch { if ($AnalysisFixture) { Write-Warning ('Fixture cleanup failure: ' + $_.Exception.GetType().Name + '; source line ' + $_.InvocationInfo.ScriptLineNumber + '.') }; Write-Warning 'Exact worker cleanup is unresolved. Retain the private ledger and restart the same paired broker for reconciliation.' }
    }
    if ($null -ne $activeCommand) { try { [void](Complete-WorkerProcess $activeCommand $workerPolicy.CleanupMilliseconds) } catch { }; $script:activeCommand = $null }
    if ($null -ne $client) { $client.Dispose() }
    if ($null -ne $handler) { $handler.Dispose() }
    if ($null -ne $brokerLock) { $brokerLock.Dispose() }
    $pairing = $null
}
