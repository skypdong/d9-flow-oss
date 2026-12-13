# Shared revision manifest. Keep order and missing-file markers aligned with AgentDashboardService.
$script:WorkflowFileName = "workflow.json"
$script:WorkflowRevisionRoot = "workflow\revisions"
$script:WorkflowRequirements = "analysis/requirements.md"
$script:WorkflowSpecification = "analysis/specification.md"
$script:MaximumReviewArtifactBytes = 1048576
$script:WaitingForInput = "waiting-for-input"
$script:TechnicalFailureStatuses = @("blocked", "failed", "environment-blocked")
$script:TechnicalFailureMessage = "Analysis could not finish. Review the agent output and run logs, resolve the issue, then generate artifacts again."
$script:NoActionNeeded = "no-action-needed"
$script:AutomaticRevisionReady = "ready-for-implementation"
$script:WorkflowAttachmentRoot = "source/attachments"
$script:MaximumAnalysisImages = 4
$script:ImplementationPlanRoles = @(
    [pscustomobject]@{ agentId = "db"; flag = "dbRequired"; assignmentPath = "assignments/db.md"; omittedReason = "No database workstream or assignment was selected." },
    [pscustomobject]@{ agentId = "be-db"; flag = "beDbRequired"; assignmentPath = "assignments/be-db.md"; omittedReason = "No backend workstream or assignment was selected." },
    [pscustomobject]@{ agentId = "fe"; flag = "feRequired"; assignmentPath = "assignments/fe.md"; omittedReason = "No frontend workstream or assignment was selected." }
)
$script:WorkflowBundleFiles = @(
    "source/ticket.md", "source/ticket-input.md", "source/custom-prompt.md", "source/revision-request.md",
    "source/jira-ticket.md", "source/ticket-fetch.json",
    $script:WorkflowRequirements, $script:WorkflowSpecification, "analysis/requirement-summary.md", "analysis/scope-map.md",
    "analysis/implementation-plan.md", "analysis/checklist.md", "analysis/open-questions.md",
    "analysis/ba-analysis.json", "analysis/orchestrator-intake.json",
    "assignments/orchestrator-decision.json", "assignments/db.md", "assignments/be-db.md", "assignments/fe.md",
    "run-options.json"
)

<#
.SYNOPSIS
Includes uploaded design images in the same ordered manifest as the dashboard.
.PARAMETER Folder
The live run or immutable revision folder.
.OUTPUTS
Ordered relative paths, retaining the legacy hash when no images exist.
#>
function Get-WorkflowBundleFiles {
    param([Parameter(Mandatory = $true)][string]$Folder)

    $images = @()
    $attachmentFolder = Join-Path $Folder $script:WorkflowAttachmentRoot
    if (Test-Path -LiteralPath $attachmentFolder -PathType Container) {
        $images = [string[]]@(Get-ChildItem -LiteralPath $attachmentFolder -File -Force | ForEach-Object { $script:WorkflowAttachmentRoot + "/" + $_.Name })
        [Array]::Sort($images, [StringComparer]::Ordinal)
    }
    $agents = @()
    if (Test-Path -LiteralPath (Join-Path $Folder "agent-definitions.json") -PathType Leaf) { $agents = @("agent-definitions.json") }
    return @($script:WorkflowBundleFiles) + @($agents) + @($images)
}

<#
.SYNOPSIS
Requires evidence for every declared criterion before proposing a run without implementation.
.PARAMETER Analysis
Validated analyst output for the current revision.
.OUTPUTS
Whether every criterion is met with evidence, no work or decision remains, and the clean checkout matches.
#>
function Test-NoActionEvidence {
    param([Parameter(Mandatory = $true)]$Analysis)

    $assessment = Get-JsonPropertyValue $Analysis "implementationAssessment"
    if (-not $assessment -or [string]::IsNullOrWhiteSpace($assessment.branch) -or [string]::IsNullOrWhiteSpace($assessment.revision)) { return $false }
    $expected = @($Analysis.acceptanceCriteria)
    $criteria = @($assessment.criteria)
    $distinct = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    foreach ($criterion in $expected) { [void]$distinct.Add([string]$criterion) }
    if ($expected.Count -eq 0 -or $criteria.Count -ne $expected.Count -or $distinct.Count -ne $expected.Count) { return $false }
    foreach ($criterion in $expected) {
        $matches = @($criteria | Where-Object { $_.criterion -ceq $criterion })
        if ($matches.Count -ne 1 -or $matches[0].status -ne "met" -or @($matches[0].evidence | Where-Object { -not [string]::IsNullOrWhiteSpace($_) }).Count -eq 0) { return $false }
    }
    foreach ($key in @("beDbRequired", "dbRequired", "feRequired")) {
        if ((Get-JsonPropertyValue $Analysis.workstreams $key) -eq $true) { return $false }
    }
    if (@($Analysis.openQuestions | Where-Object { $_.blocking }).Count -gt 0) { return $false }
    $head = Invoke-Git @("--no-optional-locks", "-C", $ProjectRoot, "rev-parse", "HEAD")
    $branch = Invoke-Git @("--no-optional-locks", "-C", $ProjectRoot, "rev-parse", "--abbrev-ref", "HEAD")
    $changes = Invoke-Git @("--no-optional-locks", "-C", $ProjectRoot, "status", "--porcelain", "--untracked-files=normal")
    return $head.ExitCode -eq 0 -and $branch.ExitCode -eq 0 -and $changes.ExitCode -eq 0 -and
        ($head.Output -join "").Trim() -ceq $assessment.revision -and ($branch.Output -join "").Trim() -ceq $assessment.branch -and
        [string]::IsNullOrWhiteSpace(($changes.Output -join ""))
}

<#
.SYNOPSIS
Hashes the ordered ticket, project, analysis, and assignment bundle used by the dashboard approval gate.
.PARAMETER Folder
The validated run directory or its immutable revision snapshot.
.PARAMETER AllowIncomplete
Records a partial input request without treating missing analysis as approval readiness.
.OUTPUTS
A lowercase SHA256 fingerprint, or an empty value when a required file is absent or a path is linked.
#>
function Get-ApprovalBundleHash {
    param([Parameter(Mandatory = $true)][string]$Folder, [switch]$AllowIncomplete)

    $manifest = New-Object System.Text.StringBuilder
    foreach ($relative in (Get-WorkflowBundleFiles $Folder)) {
        $path = Join-Path $Folder $relative
        $current = $path
        while (-not [string]::IsNullOrWhiteSpace($current)) {
            if (Test-Path -LiteralPath $current) {
                $item = Get-Item -LiteralPath $current -Force
                if (($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) { return "" }
            }
            $current = Split-Path -Parent $current
        }
        if (-not (Test-Path -LiteralPath $path -PathType Leaf)) {
            if (-not $AllowIncomplete -and $relative -in @($script:WorkflowRequirements, "analysis/ba-analysis.json")) { return "" }
            [void]$manifest.Append($relative + ":missing`n")
            continue
        }
        $fileSha = [Security.Cryptography.SHA256]::Create()
        $stream = [IO.File]::OpenRead($path)
        try { $hash = ([BitConverter]::ToString($fileSha.ComputeHash($stream))).Replace("-", "").ToLowerInvariant() }
        finally { $stream.Dispose(); $fileSha.Dispose() }
        [void]$manifest.Append($relative + ":" + $hash + "`n")
    }
    $sha = [Security.Cryptography.SHA256]::Create()
    try { return ([BitConverter]::ToString($sha.ComputeHash([Text.Encoding]::UTF8.GetBytes($manifest.ToString())))).Replace("-", "").ToLowerInvariant() }
    finally { $sha.Dispose() }
}

<#
.SYNOPSIS
Reads runner-owned revision metadata without conflating a missing revision with approval.
.OUTPUTS
The revision metadata or an empty object for a legacy run.
#>
function Read-WorkflowRevision {
    $path = Join-Path $script:RunFolder $script:WorkflowFileName
    if (Test-Path -LiteralPath $path) { return Get-Content -LiteralPath $path -Raw | ConvertFrom-Json }
    return [pscustomobject]@{}
}

<#
.SYNOPSIS
Resolves and validates DB/BE/FE selection from the reviewed decision, retaining legacy workstream and assignment selection.
.PARAMETER Analysis
Current BA output whose required workstreams may not be silently omitted.
.PARAMETER Decision
Current assignment decision with an optional explicit agentPlan for legacy compatibility.
.PARAMETER Folder
Run folder containing the reviewed assignment documents.
.PARAMETER DocumentPaths
Fresh returned Markdown paths when validating a planning response before persistence.
.OUTPUTS
Three ordered role decisions; throws for conflicting scope, invalid plans or missing required assignments.
#>
function Get-ImplementationAgentPlan {
    param($Analysis, $Decision, [string]$Folder, [string[]]$DocumentPaths)

    $explicit = $null -ne $Decision -and $null -ne $Decision.PSObject.Properties["agentPlan"]
    $entries = @()
    if ($explicit) {
        $entries = $Decision.agentPlan
        if ($entries -isnot [array] -or $entries.Count -ne $script:ImplementationPlanRoles.Count) { throw "The ready agent plan must contain exactly one DB, BE and FE decision." }
    }
    $seen = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    foreach ($entry in $entries) {
        if ($null -eq $entry -or $entry.agentId -cnotin @($script:ImplementationPlanRoles.agentId) -or -not $seen.Add([string]$entry.agentId) -or $entry.required -isnot [bool] -or $entry.reason -isnot [string] -or [string]::IsNullOrWhiteSpace($entry.reason)) { throw "The agent plan contains an unsupported, duplicate or incomplete role decision." }
    }
    foreach ($role in $script:ImplementationPlanRoles) {
        $hasDocument = if ($PSBoundParameters.ContainsKey("DocumentPaths")) { $role.assignmentPath -cin $DocumentPaths } else { Test-Path -LiteralPath (Join-Path $Folder $role.assignmentPath) -PathType Leaf }
        $analysisRequired = (Get-JsonPropertyValue $Analysis.workstreams $role.flag) -eq $true
        $entry = if ($explicit) { $entries | Where-Object { $_.agentId -ceq $role.agentId } | Select-Object -First 1 } else { $null }
        $required = if ($explicit) { $entry.required } else { $analysisRequired -or $hasDocument }
        if ($explicit -and $analysisRequired -and -not $required) { throw "The agent plan omits required BA work for $($role.agentId). Re-analyze the scope before approval." }
        if ($required -and -not $hasDocument) { throw "Required agent assignment is missing: $($role.assignmentPath)" }
        if ($explicit -and -not $required -and $PSBoundParameters.ContainsKey("DocumentPaths") -and $hasDocument) { throw "An assignment was returned for an agent marked not required: $($role.agentId)" }
        [pscustomobject]@{
            agentId = $role.agentId; required = [bool]$required; assignmentPath = $role.assignmentPath
            reason = if ($explicit) { $entry.reason } elseif ($required) { "Selected by the saved BA workstream or assignment." } else { $role.omittedReason }
        }
    }
}

<#
.SYNOPSIS
Begins a new analysis revision and invalidates prior approval before any artifact is regenerated.
#>
function Start-AnalysisRevision {
    $previous = Read-WorkflowRevision
    if ((Get-JsonPropertyValue $previous "status") -eq "queued") {
        $script:WorkflowRevision = $previous
        Set-ObjectProperty $script:WorkflowRevision "status" "analyzing"
    }
    else {
        $revision = [int](Get-JsonPropertyValue $previous "revision") + 1
        $script:WorkflowRevision = [pscustomobject]@{
            revision = $revision; status = "analyzing"; dryRun = $DryRun.IsPresent; prompt = ""
            createdAt = (Get-Date).ToUniversalTime().ToString("O")
        }
    }
    $script:RevisionFolder = Join-Path $script:RunFolder ("{0}\{1:D4}" -f $script:WorkflowRevisionRoot, [int]$script:WorkflowRevision.revision)
    New-Item -ItemType Directory -Force -Path $script:RevisionFolder | Out-Null
    [IO.File]::WriteAllText((Join-Path $script:RunFolder "source/revision-request.md"), [string](Get-JsonPropertyValue $script:WorkflowRevision "prompt"))
    [IO.File]::WriteAllText((Join-Path $script:RevisionFolder "change-request.md"), [string](Get-JsonPropertyValue $script:WorkflowRevision "prompt"))
    Write-JsonArtifact $script:WorkflowFileName $script:WorkflowRevision
}

<#
.SYNOPSIS
Saves ready or incomplete analysis snapshots while keeping technical blockers separate from requests for user input.
#>
function Complete-AnalysisRevision {
    $analysisPath = Join-Path $script:RunFolder "analysis/ba-analysis.json"
    $analysis = if (Test-Path -LiteralPath $analysisPath) { Get-Content -LiteralPath $analysisPath -Raw | ConvertFrom-Json } else { $null }
    $decisionPath = Join-Path $script:RunFolder "assignments/orchestrator-decision.json"
    $hasAssignmentDecision = Test-Path -LiteralPath $decisionPath
    if (-not (Test-Path -LiteralPath $decisionPath)) { $decisionPath = Join-Path $script:RunFolder "analysis/orchestrator-intake.json" }
    $decision = if (Test-Path -LiteralPath $decisionPath) { Get-Content -LiteralPath $decisionPath -Raw | ConvertFrom-Json } else { $null }
    $technicalStatus = @($script:State.status, (Get-JsonPropertyValue $analysis "status"), (Get-JsonPropertyValue $decision "status")) |
        Where-Object { $_ -in $script:TechnicalFailureStatuses } | Select-Object -First 1
    $waiting = -not $technicalStatus -and ($analysis.status -eq "needs-user-input" -or @($analysis.openQuestions | Where-Object { $_.blocking }).Count -gt 0 -or
        ($decision -and ($decision.status -eq "needs-user-input" -or @($decision.blockers | Where-Object { $_.owner -eq "user" }).Count -gt 0)))
    $noAction = -not $technicalStatus -and $analysis.status -eq $script:NoActionNeeded
    if ($noAction -and -not (Test-NoActionEvidence $analysis)) {
        $question = [pscustomobject]@{ question = "The no-action proposal needs complete criterion evidence and the same clean Git checkout. Review local changes or missing context, then request a fresh assessment."; impact = "The run cannot close until every criterion is evidenced and the selected checkout matches."; blocking = $true; kind = "text"; options = @(); recommendation = "" }
        $analysis.openQuestions = @($analysis.openQuestions) + $question
        $analysis.status = "needs-user-input"
        Write-JsonArtifact "analysis/ba-analysis.json" $analysis
        $waiting = $true
        $noAction = $false
    }
    $required = @()
    if (-not $waiting -and -not $technicalStatus) { $required += $script:WorkflowRequirements }
    if (-not $waiting -and -not $technicalStatus -and -not $noAction) { $required += $script:WorkflowSpecification }
    foreach ($relative in $required) {
        $path = Join-Path $script:RunFolder $relative
        if (-not (Test-Path -LiteralPath $path) -or [string]::IsNullOrWhiteSpace([IO.File]::ReadAllText($path))) { throw "Required review artifact is missing or empty: $relative" }
        if ((Get-Item -LiteralPath $path).Length -gt $script:MaximumReviewArtifactBytes) { throw "Review artifact exceeds the preview limit: $relative" }
    }
    if (-not $waiting -and -not $technicalStatus -and -not $noAction -and (-not $hasAssignmentDecision -or -not $decision -or $decision.status -notin @("ready", "complete") -or @($decision.blockers).Count -gt 0)) { throw "A ready orchestration decision is required before approval." }
    if (-not $waiting -and -not $technicalStatus -and -not $noAction) { $null = @(Get-ImplementationAgentPlan -Analysis $analysis -Decision $decision -Folder $script:RunFolder) }
    $automatic = $ContinueAfterAnalysis -and $Mode -eq "FullFlow" -and -not $waiting -and -not $technicalStatus -and -not $noAction
    if ($automatic -and $analysis.status -ne "ready") { throw "Automatic implementation requires ready analysis without blocking questions." }
    $incomplete = $waiting -or [bool]$technicalStatus
    $hash = Get-ApprovalBundleHash $script:RunFolder -AllowIncomplete:$incomplete
    if ([string]::IsNullOrWhiteSpace($hash)) { throw "The review bundle is incomplete or contains linked paths." }
    foreach ($relative in (Get-WorkflowBundleFiles $script:RunFolder)) {
        $path = Join-Path $script:RunFolder $relative
        if (Test-Path -LiteralPath $path -PathType Leaf) {
            $destination = Join-Path $script:RevisionFolder $relative
            New-Item -ItemType Directory -Force -Path (Split-Path -Parent $destination) | Out-Null
            Copy-Item -LiteralPath $path -Destination $destination
        }
    }
    if ((Get-ApprovalBundleHash $script:RevisionFolder -AllowIncomplete:$incomplete) -ne $hash) { throw "Review artifacts changed while their snapshot was being saved. Generate a new revision." }
    Set-ObjectProperty $script:WorkflowRevision "contentHash" $hash
    $analysisOnly = $script:SelectedFlow -eq "AnalyzeOnly"
    $status = if ($technicalStatus) { $technicalStatus } elseif ($waiting) { $script:WaitingForInput } elseif ($noAction) { $script:NoActionNeeded } elseif ($automatic) { $script:AutomaticRevisionReady } elseif ($analysisOnly) { "analysis-ready" } else { "awaiting-approval" }
    $outcome = if ($technicalStatus) { $technicalStatus } elseif ($waiting) { $script:WaitingForInput } elseif ($noAction) { $script:NoActionNeeded } elseif ($automatic) { $script:AutomaticRevisionReady } elseif ($analysisOnly) { "analysis-ready" } else { "ready-for-approval" }
    Set-ObjectProperty $script:WorkflowRevision "approvalRequired" (-not $ContinueAfterAnalysis.IsPresent)
    Set-ObjectProperty $script:WorkflowRevision "status" $status
    Set-ObjectProperty $script:WorkflowRevision "outcome" $outcome
    if ($technicalStatus) { Set-ObjectProperty $script:WorkflowRevision "message" $(if ($technicalStatus -eq $script:EnvironmentBlocked) { $script:State.environmentMessage } else { $script:TechnicalFailureMessage }) }
    Write-JsonArtifact $script:WorkflowFileName $script:WorkflowRevision
    [IO.File]::WriteAllText((Join-Path $script:RevisionFolder "revision.json"), ($script:WorkflowRevision | ConvertTo-Json -Depth 12))
    if ($waiting -and $analysis -and ($analysis.status -eq "needs-user-input" -or @($analysis.openQuestions | Where-Object { $_.blocking }).Count -gt 0)) { Set-AgentState "baAnalyst" $script:WaitingForInput "analysis/ba-analysis.json" }
    if ($noAction) {
        foreach ($key in @("orchestrator", "db", "beDb", "fe", "strictReviewer", "verifier")) { Set-AgentState $key "skipped" "analysis/ba-analysis.json" }
    }
    Set-RunState $(if ($automatic) { "implementation" } elseif ($technicalStatus) { $script:State.phase } elseif ($analysisOnly) { "analysis" } else { "approval" }) $status
    $nextAction = if ($technicalStatus) { $script:TechnicalFailureMessage } elseif ($waiting) { "Answer the saved questions and re-analyze." } elseif ($noAction) { "Review the evidence and accept no action; no implementation is proposed." } elseif ($automatic) { "Implementation will continue automatically under the selected run policy." } elseif ($analysisOnly) { "Analysis is ready. Choose Plan implementation to generate a plan for approval." } else { "Implementation requires approval and a separate manual start." }
    Write-RunLog "Revision $($script:WorkflowRevision.revision) saved with outcome '$outcome'. $nextAction"
}

<#
.SYNOPSIS
Rejects implementation unless the live bundle, snapshot, project and simulation match the authorized revision.
.PARAMETER Automatic
Uses the explicit continuation switch and saved opt-out instead of recording a human approval.
#>
function Assert-ApprovedRevision {
    param([switch]$Automatic)
    $script:WorkflowRevision = Read-WorkflowRevision
    $revision = [int](Get-JsonPropertyValue $script:WorkflowRevision "revision")
    $script:RevisionFolder = Join-Path $script:RunFolder ("{0}\{1:D4}" -f $script:WorkflowRevisionRoot, $revision)
    $options = Get-Content -LiteralPath (Join-Path $script:RunFolder "run-options.json") -Raw | ConvertFrom-Json
    if (-not [string]::Equals([string]$options.projectRoot, $ProjectRoot, [StringComparison]::OrdinalIgnoreCase)) {
        throw "Implementation must use the approved project folder. Generate a new revision for a different project."
    }
    $analysis = [IO.File]::ReadAllText((Join-Path $script:RunFolder "analysis/ba-analysis.json")) | ConvertFrom-Json
    $assessment = Get-JsonPropertyValue $analysis "implementationAssessment"
    $expectedBranch = [string](Get-JsonPropertyValue $assessment "branch")
    $expectedRevision = [string](Get-JsonPropertyValue $assessment "revision")
    if ([string]::IsNullOrWhiteSpace($expectedBranch)) { $expectedBranch = [string](Get-JsonPropertyValue $options "projectBranch") }
    if ([string]::IsNullOrWhiteSpace($expectedRevision)) { $expectedRevision = [string](Get-JsonPropertyValue $options "projectRevision") }
    if (-not $DryRun) {
        $actualBranch = Invoke-Git @("--no-optional-locks", "-C", $ProjectRoot, "symbolic-ref", "--quiet", "--short", "HEAD")
        $actualRevision = Invoke-Git @("--no-optional-locks", "-C", $ProjectRoot, "rev-parse", "HEAD")
        $sourceChanges = Invoke-Git @("--no-optional-locks", "-C", $ProjectRoot, "status", "--porcelain", "--untracked-files=normal")
        if ([string]::IsNullOrWhiteSpace($expectedBranch) -or [string]::IsNullOrWhiteSpace($expectedRevision) -or
            $actualBranch.ExitCode -ne 0 -or $actualRevision.ExitCode -ne 0 -or $sourceChanges.ExitCode -ne 0 -or
            ($actualBranch.Output -join "").Trim() -cne $expectedBranch -or ($actualRevision.Output -join "").Trim() -cne $expectedRevision -or
            -not [string]::IsNullOrWhiteSpace(($sourceChanges.Output -join ""))) {
            throw "The source checkout no longer matches the branch and revision reviewed for this run, or it contains local changes. Update the run and regenerate its artifacts before implementation."
        }
        if ([string]::IsNullOrWhiteSpace($ExecutionWorkspacePath) -or -not (Test-Path -LiteralPath $ExecutionWorkspacePath -PathType Container)) {
            throw "The isolated implementation workspace is unavailable. Start implementation again from the dashboard."
        }
    }
    if ($Automatic -and (-not $ContinueAfterAnalysis -or $Mode -ne "FullFlow" -or (Get-JsonPropertyValue $options "stopBeforeCode") -ne $false)) { throw "Automatic implementation was not authorized by the saved run policy." }
    $expectedStatus = if ($Automatic) { $script:AutomaticRevisionReady } else { "approved" }
    $approvedHash = [string](Get-JsonPropertyValue $script:WorkflowRevision $(if ($Automatic) { "contentHash" } else { "approvedHash" }))
    if ((Get-JsonPropertyValue $script:WorkflowRevision "status") -ne $expectedStatus -or [string]::IsNullOrWhiteSpace($approvedHash) -or
        (Get-ApprovalBundleHash $script:RunFolder) -ne $approvedHash -or (Get-ApprovalBundleHash $script:RevisionFolder) -ne $approvedHash) {
        throw "The current requirements and specification must remain unchanged and authorized before implementation."
    }
    if ([bool](Get-JsonPropertyValue $script:WorkflowRevision "dryRun") -ne $DryRun.IsPresent) { throw "Simulated and real artifacts cannot be mixed when starting implementation." }
    $decision = [IO.File]::ReadAllText((Join-Path $script:RunFolder "assignments/orchestrator-decision.json")) | ConvertFrom-Json
    $script:ApprovedAgentPlan = @(Get-ImplementationAgentPlan -Analysis $analysis -Decision $decision -Folder $script:RunFolder)
    $script:ImplementationAuthorized = $true
    Set-ObjectProperty $script:WorkflowRevision "implementationAuthorization" $(if ($Automatic) { "run-policy" } else { "artifact-approval" })
    Set-ObjectProperty $script:WorkflowRevision "status" "implementing"
    Write-JsonArtifact $script:WorkflowFileName $script:WorkflowRevision
}

function Assert-ImplementationWorkerAuthorization {
    $script:WorkflowRevision = Read-WorkflowRevision
    $revision = [int](Get-JsonPropertyValue $script:WorkflowRevision "revision")
    $script:RevisionFolder = Join-Path $script:RunFolder ("{0}\{1:D4}" -f $script:WorkflowRevisionRoot, $revision)
    $options = Get-Content -LiteralPath (Join-Path $script:RunFolder "run-options.json") -Raw | ConvertFrom-Json
    $approvedHash = [string](Get-JsonPropertyValue $script:WorkflowRevision "approvedHash")
    if ([string]::IsNullOrWhiteSpace($approvedHash)) { $approvedHash = [string](Get-JsonPropertyValue $script:WorkflowRevision "contentHash") }
    if ((Get-JsonPropertyValue $script:WorkflowRevision "status") -ne "implementing" -or [string]::IsNullOrWhiteSpace($approvedHash) -or
        (Get-ApprovalBundleHash $script:RunFolder) -ne $approvedHash -or (Get-ApprovalBundleHash $script:RevisionFolder) -ne $approvedHash -or
        -not [string]::Equals([string]$options.projectRoot, $ProjectRoot, [StringComparison]::OrdinalIgnoreCase) -or
        [string]::IsNullOrWhiteSpace($ExecutionWorkspacePath) -or -not (Test-Path -LiteralPath $ExecutionWorkspacePath -PathType Container)) {
        throw "Implementation worker authorization is invalid or no longer matches the approved run snapshot."
    }
    $analysis = [IO.File]::ReadAllText((Join-Path $script:RunFolder "analysis/ba-analysis.json")) | ConvertFrom-Json
    $assessment = Get-JsonPropertyValue $analysis "implementationAssessment"
    $expectedBranch = [string](Get-JsonPropertyValue $assessment "branch")
    $expectedRevision = [string](Get-JsonPropertyValue $assessment "revision")
    $actualBranch = Invoke-Git @("--no-optional-locks", "-C", $ProjectRoot, "symbolic-ref", "--quiet", "--short", "HEAD")
    $actualRevision = Invoke-Git @("--no-optional-locks", "-C", $ProjectRoot, "rev-parse", "HEAD")
    $sourceChanges = Invoke-Git @("--no-optional-locks", "-C", $ProjectRoot, "status", "--porcelain", "--untracked-files=normal")
    if ([string]::IsNullOrWhiteSpace($expectedBranch) -or [string]::IsNullOrWhiteSpace($expectedRevision) -or
        $actualBranch.ExitCode -ne 0 -or $actualRevision.ExitCode -ne 0 -or $sourceChanges.ExitCode -ne 0 -or
        ($actualBranch.Output -join "").Trim() -cne $expectedBranch -or ($actualRevision.Output -join "").Trim() -cne $expectedRevision -or
        -not [string]::IsNullOrWhiteSpace(($sourceChanges.Output -join ""))) {
        throw "The source checkout no longer matches the approved implementation worker snapshot."
    }
    $script:ImplementationAuthorized = $true
}
