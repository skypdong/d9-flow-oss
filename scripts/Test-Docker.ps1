#requires -Version 7.0
param([switch]$Recreate)
$ErrorActionPreference = 'Stop'
$migrationRoot = Split-Path -Parent $PSScriptRoot
$defaultHttpPort = 5180
$httpPort = if ($env:D9_HTTP_PORT) { [int]$env:D9_HTTP_PORT } else { $defaultHttpPort }
$baseUri = 'http://127.0.0.1:' + $httpPort
$workflowRoute = $baseUri + '/api/agents/workflows'
$workflowId = 'docker-smoke-' + [Guid]::NewGuid().ToString('N')
$agentRoute = $baseUri + '/api/agents/configurations'
$agentId = 'docker-agent-' + [Guid]::NewGuid().ToString('N')
$runRoute = $baseUri + '/api/agents/runs'
$runCreated = $false
$runKey = ''
$runTicket = 'DOCKER-SMOKE-' + [Guid]::NewGuid().ToString('N')
$agentCreated = $false
$created = $false
$complete = $false
$checks = [Collections.Generic.List[string]]::new()
$httpStatus = @{ Ok = 200; Forbidden = 403 }
$workflow = @{
    id = $workflowId
    name = 'Docker persistence ' + $workflowId
    steps = @(
        @{ id = 'start'; type = 'start'; name = 'Start'; x = -1000; y = -500 }
        @{ id = 'left'; type = 'custom'; name = 'Markdown'; agentId = $agentId; x = 300; y = 0 }
        @{ id = 'right'; type = 'custom'; name = 'Presentation'; agentId = $agentId; x = 300; y = 300 }
        @{ id = 'join'; type = 'end'; name = 'Finish'; x = 900; y = 100 }
    )
    connections = @(
        @{ from = 'start'; to = 'left' }, @{ from = 'start'; to = 'right' }
        @{ from = 'left'; to = 'join' }, @{ from = 'right'; to = 'join' }
    )
}
Push-Location $migrationRoot
try {
    $health = Invoke-RestMethod -Uri ($baseUri + '/api/health')
    if ($health.status -ne 'ok' -or $health.service -ne 'd9 Flow') { throw 'Docker API health check failed.' }
    $page = Invoke-WebRequest -Uri $baseUri
    if ($page.StatusCode -ne $httpStatus.Ok -or -not $page.Content.Contains('<title>d9 Flow</title>') -or $page.Content.Contains('/@vite/client')) { throw 'Docker is not serving the production React bundle.' }
    $checks.Add('PASS: production frontend and Rust API health.')

    $runtime = Invoke-RestMethod -Uri ($baseUri + '/api/agents/runtime')
    if ($runtime.platform -ne 'linux' -or $runtime.dryRunAvailable -or $runtime.analysisAvailable -or $runtime.implementationAvailable -or [string]::IsNullOrWhiteSpace($runtime.analysisReason) -or $runtime.liveExecutionAvailable -or $runtime.supportsCancellation -or [string]::IsNullOrWhiteSpace($runtime.reason)) { throw 'Docker exposed unsupported runner execution capabilities.' }
    $checks.Add('PASS: Linux runtime explicitly disables simulation, analysis, implementation, and cancellation with a reason.')

    $foreignHost = Invoke-WebRequest -Uri $baseUri -Headers @{ Host = 'foreign.example' } -SkipHttpErrorCheck
    $foreignOrigin = Invoke-WebRequest -Uri $workflowRoute -Method Post -ContentType 'application/json' -Body '{}' -Headers @{ Origin = 'https://foreign.example' } -SkipHttpErrorCheck
    if ($foreignHost.StatusCode -ne $httpStatus.Forbidden -or $foreignOrigin.StatusCode -ne $httpStatus.Forbidden) { throw 'The Docker request boundary accepted a foreign host or origin.' }
    $checks.Add('PASS: foreign Host = 403; foreign Origin = 403.')

    $agent = @{ agent = @{ id = $agentId; name = 'Docker smoke ' + $agentId; context = 'Preserve this fixture context'; mustDo = 'Retain configuration atomically' }; model = 'gpt-6-luna'; reasoningEffort = 'high' }
    $savedAgent = Invoke-RestMethod -Uri $agentRoute -Method Post -ContentType 'application/json' -Body ($agent | ConvertTo-Json -Depth 8)
    $agentCreated = $true
    if ($savedAgent.agent.id -ne $agentId -or $savedAgent.model -ne $agent.model -or $savedAgent.reasoningEffort -ne $agent.reasoningEffort) { throw 'Combined agent configuration was not retained.' }
    $checks.Add('PASS: saved agent instructions, model, and reasoning as one configuration.')

    $saved = Invoke-RestMethod -Uri $workflowRoute -Method Post -ContentType 'application/json' -Body ($workflow | ConvertTo-Json -Depth 8) -Headers @{ Origin = 'http://localhost:' + $httpPort }
    $created = $true
    if ($saved.id -ne $workflowId -or $saved.connections.Count -ne 4) { throw 'Docker workflow save did not retain the diamond graph.' }
    $checks.Add('PASS: saved a diamond workflow through the production proxy.')

    $runInput = @{ source = 'Manual'; ticket = $runTicket; mode = 'VerifyOnly'; maxConcurrentWorkers = 2; customPrompt = 'Preserve this run fixture'; checkOptions = @{ qaKind = 'Browser'; appUrl = $baseUri; environment = 'Local Docker test'; scenarios = 'Open saved inputs - the intake is visible' } }
    $savedRun = Invoke-RestMethod -Uri $runRoute -Method Post -ContentType 'application/json' -Body ($runInput | ConvertTo-Json -Depth 8)
    $runKey = $savedRun.ticketKey
    $runCreated = $true
    if ($savedRun.status -ne 'not-started' -or $savedRun.isActive -or $savedRun.executionAvailable -or $savedRun.maxConcurrentWorkers -ne 2) { throw 'Run creation did not preserve non-executing intake semantics.' }
    if ($savedRun.execution -or $savedRun.capabilities.canSimulate -or $savedRun.capabilities.canAnalyze -or $savedRun.capabilities.canStart -or $savedRun.capabilities.canCancel) { throw 'Docker run intake exposed execution or unsupported actions.' }
    $capturedAgents = $savedRun.agentSnapshot | ConvertTo-Json -Depth 20 -Compress
    $checks.Add('PASS: saved browser-QA run intake with two workers; execution is unavailable and no run is active.')

    if ($Recreate) {
        $recreation = & docker compose up --detach --no-build --force-recreate --wait 2>&1
        $recreationCode = $LASTEXITCODE
        $recreation | ForEach-Object { Write-Output $_ }
        if ($recreationCode -ne 0) { throw 'Docker container recreation failed.' }
        $reloaded = Invoke-RestMethod -Uri ($workflowRoute + '/' + $workflowId)
        if ($reloaded.id -ne $workflowId -or $reloaded.connections.Count -ne 4 -or $reloaded.steps[0].x -ne -1000) { throw 'The persisted workflow changed after container recreation.' }
        $checks.Add('PASS: workflow ID, diamond links, and signed coordinates survived container recreation.')
        $agentConfigurations = Invoke-RestMethod -Uri $agentRoute
        $reloadedAgent = $agentConfigurations | Where-Object { $_.agent.id -eq $agentId }
        if ($reloadedAgent.agent.context -ne $agent.agent.context -or $reloadedAgent.model -ne $agent.model -or $reloadedAgent.reasoningEffort -ne $agent.reasoningEffort -or $reloaded.steps[1].agentId -ne $agentId) { throw 'The agent instructions, execution preferences, or workflow reference changed after recreation.' }
        $checks.Add('PASS: agent context, model, reasoning, and workflow reference survived container recreation.')
        $reloadedRun = Invoke-RestMethod -Uri ($runRoute + '/' + $runKey)
        if ($reloadedRun.ticketKey -ne $runKey -or $reloadedRun.customPrompt -ne $runInput.customPrompt -or $reloadedRun.maxConcurrentWorkers -ne 2 -or ($reloadedRun.agentSnapshot | ConvertTo-Json -Depth 20 -Compress) -ne $capturedAgents -or $reloadedRun.isActive) { throw 'Run intake or its captured agent settings changed after recreation.' }
        $preview = Invoke-RestMethod -Uri ($runRoute + '/' + $runKey + '/file?path=source%2Fcustom-prompt.md')
        if (-not $preview.readable -or $preview.content -ne $runInput.customPrompt) { throw 'Saved run input preview changed after recreation.' }
        $checks.Add('PASS: run ID, input preview, worker limit, and captured agent settings survived container recreation without execution.')
    }
    $complete = $true
} finally {
    if ($runCreated) {
        try {
            $removedRun = Invoke-RestMethod -Uri ($runRoute + '/' + $runKey) -Method Delete
            if (-not $removedRun.deleted) { throw 'Test run deletion was not confirmed.' }
            $checks.Add('PASS: removed only the run intake created by this check.')
        } catch { $complete = $false; Write-Warning ('Test run cleanup failed: ' + $_.Exception.Message) }
    }
    if ($created) {
        try {
            $removed = Invoke-RestMethod -Uri ($workflowRoute + '/' + $workflowId) -Method Delete
            if (-not $removed.deleted) { throw 'Test workflow deletion was not confirmed.' }
            $checks.Add('PASS: removed only the workflow created by this check.')
        } catch { $complete = $false; Write-Warning ('Test workflow cleanup failed: ' + $_.Exception.Message) }
    }
    if ($agentCreated) {
        try {
            $removedAgent = Invoke-RestMethod -Uri ($baseUri + '/api/agents/catalog/' + $agentId) -Method Delete
            if (-not $removedAgent.deleted) { throw 'Test agent deletion was not confirmed.' }
            $checks.Add('PASS: removed only the agent created by this check.')
        } catch { $complete = $false; Write-Warning ('Test agent cleanup failed: ' + $_.Exception.Message) }
    }
    $report = [ordered]@{
        Claim = 'The Docker production app supports workflow, agent, and non-executing run intake persistence with local request boundaries.'
        Command = $(if ($Recreate) { './scripts/Test-Docker.ps1 -Recreate' } else { './scripts/Test-Docker.ps1' })
        Output = @($checks.ToArray())
        Recreated = [bool]$Recreate
        Scope = 'S3 migration phase 4B'
        Verdict = $(if ($complete) { 'verified' } else { 'failed' })
    }
    $report | ConvertTo-Json -Depth 5 | Set-Content -LiteralPath (Join-Path $migrationRoot 'verification/docker-runtime.json') -Encoding utf8
    Pop-Location
}
if (-not $complete) { throw 'Docker verification did not complete.' }
$checks | ForEach-Object { Write-Output $_ }
