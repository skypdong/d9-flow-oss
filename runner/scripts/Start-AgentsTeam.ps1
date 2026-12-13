[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)]
    [string]$TicketKey,

    [string]$SquadRoot,

    [string]$ProjectRoot,

    [string]$ExecutionWorkspacePath = "",

    [string]$GlobalWorkerSlotRoot = "",

    [ValidateRange(1, 3)]
    [int]$MaxConcurrentWorkers = 1,

    [string]$WorkflowWorkerStepId = "",

    [string]$WorkflowWorkerEnvironmentPath = "",

    [string]$ImplementationWorkerAgentId = "",

    [string]$ImplementationWorkerDataFolder = "",

    [ValidateSet("AnalyzeOnly", "FullFlow", "ReviewOnly", "VerifyOnly")]
    [string]$Mode = "AnalyzeOnly",

    [switch]$DryRun,

    [switch]$ReadOnlyAnalysis,

    [string]$AnalysisPolicyPath = "",

    [switch]$IgnoreStopBeforeCode,

    [switch]$ResumeApproved,

    [switch]$RetryAnalysis,

    [switch]$ContinueAfterAnalysis,

    [switch]$CustomWorkflow,

    [switch]$ContinueCustomWorkflow,

    [string]$CodexCommand = "codex",

    [string]$Model = "",

    [string]$AgentModelsPath = "",

    [ValidateRange(0, 5)]
    [int]$MaxFixCycles = 3
)

$ErrorActionPreference = "Stop"
# Both entry modes stop before implementation. Real analysis requires separate trusted policy proof.
$simulationCodexStub = Join-Path $PSScriptRoot "Reject-Codex.ps1"
if (($DryRun.IsPresent -eq $ReadOnlyAnalysis.IsPresent) -or $Mode -ne "AnalyzeOnly" -or $ResumeApproved -or $RetryAnalysis -or $ContinueAfterAnalysis -or $IgnoreStopBeforeCode -or $CustomWorkflow -or $ContinueCustomWorkflow -or $WorkflowWorkerStepId -or $WorkflowWorkerEnvironmentPath -or $ImplementationWorkerAgentId -or $ImplementationWorkerDataFolder -or $ExecutionWorkspacePath -or $GlobalWorkerSlotRoot -or $MaxConcurrentWorkers -ne 1 -or $MaxFixCycles -ne 0) {
    throw "This runner permits only isolated simulation or explicitly enabled read-only AnalyzeOnly execution."
}
if ($DryRun) {
    if ($CodexCommand -cne $simulationCodexStub) { throw "Simulation requires its run-owned fail-on-invocation Codex stub." }
    $CodexCommand = $simulationCodexStub
} elseif (-not [IO.Path]::IsPathRooted($CodexCommand) -or [IO.Path]::GetExtension($CodexCommand) -ine ".exe" -or -not (Test-Path -LiteralPath $CodexCommand -PathType Leaf)) {
    throw "Read-only analysis requires an explicit configured native Codex executable."
}
# Any unexpected bare CLI invocation is blocked in both modes; real calls use an explicit FileName.
Set-Alias -Name codex -Value $simulationCodexStub -Scope Script
$script:ReadOnlyMaximumOutputBytes = 8388608
$script:ReadOnlyInvocationCount = 0

if ([string]::IsNullOrWhiteSpace($SquadRoot)) {
    $SquadRoot = [System.IO.Path]::GetFullPath((Join-Path $PSScriptRoot ".."))
}

$script:HasExplicitProjectRoot = -not [string]::IsNullOrWhiteSpace($ProjectRoot)
$SquadRoot = [System.IO.Path]::GetFullPath($SquadRoot)
if (-not $script:HasExplicitProjectRoot) {
    $ProjectRoot = $SquadRoot
}
$runsRoot = [System.IO.Path]::GetFullPath((Join-Path $SquadRoot "runs"))
$runFolder = [System.IO.Path]::GetFullPath((Join-Path $runsRoot $TicketKey))
$runsRootPrefix = $runsRoot.TrimEnd("\") + "\"

if (-not $runFolder.StartsWith($runsRootPrefix, [System.StringComparison]::OrdinalIgnoreCase)) {
    throw "Ticket key resolves outside the squad runs folder."
}

if (-not [string]::IsNullOrWhiteSpace($ImplementationWorkerDataFolder)) {
    $workerDataFolder = [System.IO.Path]::GetFullPath($ImplementationWorkerDataFolder)
    $workerRootPrefix = [System.IO.Path]::GetFullPath((Join-Path $runsRoot (".worktrees\{0}" -f $TicketKey))).TrimEnd("\") + "\"
    if (-not $workerDataFolder.StartsWith($workerRootPrefix, [System.StringComparison]::OrdinalIgnoreCase)) {
        throw "Implementation worker data resolves outside its run-owned workspace folder."
    }
    $runFolder = $workerDataFolder
}

. (Join-Path $PSScriptRoot "CodexOutputSchema.ps1")
. (Join-Path $PSScriptRoot "RunApproval.ps1")
. (Join-Path $PSScriptRoot "CodexEnvironment.ps1")
. (Join-Path $PSScriptRoot "RunChecks.ps1")

if (-not (Test-Path -LiteralPath $runFolder -PathType Container)) {
    throw "Run folder does not exist: $runFolder"
}

$script:DatabaseAgentId = "db"
$script:DatabaseAssignment = "assignments\db.md"
$script:ImplementationAgentIds = @($script:DatabaseAgentId, "be-db", "fe")
$script:AgentStateKeys = @("ticketFetcher", "orchestrator", "baAnalyst", "beDb", $script:DatabaseAgentId, "fe", "strictReviewer", "verifier")

$script:ImplementationAuthorized = $false
$script:ApprovedAgentPlan = @()
$script:CurrentBranchPolicy = "Product code edits are limited to the d9 Flow isolated run workspace. Do not modify the selected source checkout, create or switch branches, create worktrees, commit, or push."
$script:ManualBranchRequired = "Implementation requires the selected Git branch captured for this run. Update the run after selecting the intended branch, then regenerate and approve its artifacts."
$script:AgentModelOverrides = [pscustomobject]@{}
$script:ReasoningEffortConfigKey = "model_reasoning_effort"
$script:ReasoningEffortPattern = "^[a-z][a-z0-9_-]*$"
$script:FixLoopLimitMessage = "Automatic fix limit reached. Review the remaining requests, fix manually or add guidance, then request re-analysis to continue through the selected approval policy."
$script:FixLoopNoActionMessage = "The quality check did not pass and has no actionable implementation fix request. Review its report and request re-analysis with the missing guidance."
$script:FixLoopScopeMessage = "A fix request requires work outside the implementation roles. Request re-analysis and review the revised plan before implementation."
if (-not [string]::IsNullOrWhiteSpace($AgentModelsPath)) {
    $script:AgentModelOverrides = Get-Content -LiteralPath $AgentModelsPath -Raw | ConvertFrom-Json
}

foreach ($relative in @("source", "source\attachments", "analysis", "assignments", "implementation", "requests", "review", "verification", "logs")) {
    New-Item -ItemType Directory -Force -Path (Join-Path $runFolder $relative) | Out-Null
}

$timestamp = Get-Date -Format "yyyyMMdd-HHmmss"
$script:RunFolder = $runFolder
$script:StatePath = Join-Path $runFolder "state.json"
$script:RunnerLog = if (-not [string]::IsNullOrWhiteSpace($WorkflowWorkerStepId)) { Join-Path $runFolder ("logs\runner-worker-{0}-{1}.log" -f $WorkflowWorkerStepId, $timestamp) } elseif (-not [string]::IsNullOrWhiteSpace($ImplementationWorkerAgentId)) { Join-Path $runFolder ("logs\runner-implementation-{0}-{1}.log" -f $ImplementationWorkerAgentId, $timestamp) } else { Join-Path $runFolder "logs\runner-$timestamp.log" }
$script:State = $null
$script:VerifiedEnvironmentDirectory = ""
$script:CodexEnvironmentArguments = @()
$script:CustomWorkflowExecution = $null
$script:AgentProfiles = @()
$agentProfilePath = Join-Path $script:RunFolder "agent-definitions.json"
if (Test-Path -LiteralPath $agentProfilePath -PathType Leaf) {
    $script:AgentProfiles = @([IO.File]::ReadAllText($agentProfilePath) | ConvertFrom-Json)
}

function Write-RunLog {
    param([Parameter(Mandatory = $true)][string]$Message)

    $line = "[{0}] {1}" -f (Get-Date).ToString("s"), $Message
    [System.IO.File]::AppendAllText($script:RunnerLog, $line + [Environment]::NewLine)
    Write-Host $line
}

function Set-ObjectProperty {
    param(
        [Parameter(Mandatory = $true)]$Object,
        [Parameter(Mandatory = $true)][string]$Name,
        $Value
    )

    if ($Object.PSObject.Properties[$Name]) {
        $Object.$Name = $Value
    }
    else {
        $Object | Add-Member -NotePropertyName $Name -NotePropertyValue $Value
    }
}

function Get-JsonPropertyValue {
    param(
        $Object,
        [Parameter(Mandatory = $true)][string]$Name
    )

    if ($null -eq $Object) {
        return $null
    }

    if ($Object -is [System.Collections.IDictionary]) {
        if ($Object.Contains($Name)) {
            $value = $Object[$Name]
            if ($null -eq $value) {
                return $null
            }
            return ,$value
        }

        return $null
    }

    $property = $Object.PSObject.Properties[$Name]
    if ($null -eq $property) {
        return $null
    }

    if ($null -eq $property.Value) {
        return $null
    }
    return ,$property.Value
}

function Test-JsonPropertyExists {
    param(
        $Object,
        [Parameter(Mandatory = $true)][string]$Name
    )

    if ($null -eq $Object) {
        return $false
    }

    if ($Object -is [System.Collections.IDictionary]) {
        return $Object.Contains($Name)
    }

    return $null -ne $Object.PSObject.Properties[$Name]
}

function Get-JsonPropertyNames {
    param($Object)

    if ($null -eq $Object) {
        return @()
    }

    if ($Object -is [System.Collections.IDictionary]) {
        return @($Object.Keys)
    }

    return @($Object.PSObject.Properties | ForEach-Object { $_.Name })
}

function Resolve-JsonSchemaRef {
    param(
        [Parameter(Mandatory = $true)]$RootSchema,
        [Parameter(Mandatory = $true)][string]$Ref
    )

    if (-not $Ref.StartsWith("#/")) {
        throw "Unsupported schema ref: $Ref"
    }

    $current = $RootSchema
    foreach ($segment in $Ref.Substring(2).Split("/")) {
        $current = Get-JsonPropertyValue $current $segment
        if ($null -eq $current) {
            throw "Schema ref not found: $Ref"
        }
    }

    return $current
}

function Test-JsonValueType {
    param(
        [AllowNull()][object]$Value,
        [Parameter(Mandatory = $true)][string]$Type
    )

    switch ($Type) {
        "null" { return $null -eq $Value }
        "object" {
            return $null -ne $Value -and
                $Value -isnot [string] -and
                $Value -isnot [System.Array] -and
                $Value -isnot [System.Collections.IList] -and
                ($Value -is [pscustomobject] -or $Value -is [System.Collections.IDictionary])
        }
        "array" {
            return $null -ne $Value -and
                $Value -isnot [string] -and
                ($Value -is [System.Array] -or $Value -is [System.Collections.IList])
        }
        "string" { return $Value -is [string] }
        "boolean" { return $Value -is [bool] }
        "integer" {
            return $Value -is [byte] -or $Value -is [sbyte] -or
                $Value -is [int16] -or $Value -is [uint16] -or
                $Value -is [int] -or $Value -is [uint32] -or
                $Value -is [long] -or $Value -is [uint64]
        }
        "number" {
            return (Test-JsonValueType $Value "integer") -or
                $Value -is [float] -or $Value -is [double] -or $Value -is [decimal]
        }
        default { return $true }
    }
}

function Test-JsonEnumValue {
    param(
        $Value,
        $AllowedValues
    )

    foreach ($allowed in @($AllowedValues)) {
        if ("$Value" -eq "$allowed") {
            return $true
        }
    }

    return $false
}

function Test-JsonSchemaValue {
    param(
        [Parameter(Mandatory = $true)]$RootSchema,
        [Parameter(Mandatory = $true)]$Schema,
        [AllowNull()][object]$Value,
        [Parameter(Mandatory = $true)][string]$Path,
        [Parameter(Mandatory = $true)]$Errors
    )

    $ref = Get-JsonPropertyValue $Schema '$ref'
    if (-not [string]::IsNullOrWhiteSpace($ref)) {
        $Schema = Resolve-JsonSchemaRef $RootSchema $ref
    }

    $type = Get-JsonPropertyValue $Schema "type"
    if ($null -ne $type) {
        $types = @($type)
        $typeMatched = $false
        foreach ($candidate in $types) {
            if (Test-JsonValueType $Value "$candidate") {
                $typeMatched = $true
                break
            }
        }

        if (-not $typeMatched) {
            $Errors.Add("$Path has invalid type. Expected: $($types -join ', ').")
            return
        }
    }

    $const = Get-JsonPropertyValue $Schema "const"
    if ($null -ne $const -and "$Value" -ne "$const") {
        $Errors.Add("$Path must equal '$const'.")
    }

    $enum = Get-JsonPropertyValue $Schema "enum"
    if ($null -ne $enum -and -not (Test-JsonEnumValue $Value $enum)) {
        $Errors.Add("$Path must be one of: $(@($enum) -join ', ').")
    }

    $minLength = Get-JsonPropertyValue $Schema "minLength"
    if ($null -ne $minLength -and $Value -is [string] -and $Value.Length -lt [int]$minLength) {
        $Errors.Add("$Path must be at least $minLength character(s).")
    }

    $minimum = Get-JsonPropertyValue $Schema "minimum"
    if ($null -ne $minimum -and (Test-JsonValueType $Value "number") -and [double]$Value -lt [double]$minimum) {
        $Errors.Add("$Path must be >= $minimum.")
    }

    $maximum = Get-JsonPropertyValue $Schema "maximum"
    if ($null -ne $maximum -and (Test-JsonValueType $Value "number") -and [double]$Value -gt [double]$maximum) {
        $Errors.Add("$Path must be <= $maximum.")
    }

    $minItems = Get-JsonPropertyValue $Schema "minItems"
    if ($null -ne $minItems -and (Test-JsonValueType $Value "array") -and @($Value).Count -lt [int]$minItems) {
        $Errors.Add("$Path must contain at least $minItems item(s).")
    }

    $maxItems = Get-JsonPropertyValue $Schema "maxItems"
    if ($null -ne $maxItems -and (Test-JsonValueType $Value "array") -and @($Value).Count -gt [int]$maxItems) {
        $Errors.Add("$Path must contain at most $maxItems item(s).")
    }

    if (Test-JsonValueType $Value "object") {
        $required = Get-JsonPropertyValue $Schema "required"
        foreach ($name in @($required)) {
            if ([string]::IsNullOrWhiteSpace($name)) {
                continue
            }
            if (-not (Test-JsonPropertyExists $Value "$name")) {
                $Errors.Add("$Path.$name is required.")
            }
        }

        $properties = Get-JsonPropertyValue $Schema "properties"
        $additionalProperties = Get-JsonPropertyValue $Schema "additionalProperties"
        if ($false -eq $additionalProperties -and $null -ne $properties) {
            $allowedNames = @(Get-JsonPropertyNames $properties)
            foreach ($name in @(Get-JsonPropertyNames $Value)) {
                if ([string]::IsNullOrWhiteSpace($name)) {
                    continue
                }
                if ($allowedNames -notcontains $name) {
                    $Errors.Add("$Path.$name is not allowed by schema.")
                }
            }
        }

        if ($null -ne $properties) {
            foreach ($name in @(Get-JsonPropertyNames $properties)) {
                if ([string]::IsNullOrWhiteSpace($name)) {
                    continue
                }
                if (Test-JsonPropertyExists $Value $name) {
                    $propertySchema = Get-JsonPropertyValue $properties $name
                    $propertyValue = Get-JsonPropertyValue $Value $name
                    Test-JsonSchemaValue -RootSchema $RootSchema -Schema $propertySchema -Value $propertyValue -Path "$Path.$name" -Errors $Errors
                }
            }
        }
    }

    if (Test-JsonValueType $Value "array") {
        $itemSchema = Get-JsonPropertyValue $Schema "items"
        if ($null -ne $itemSchema) {
            $index = 0
            foreach ($item in @($Value)) {
                Test-JsonSchemaValue -RootSchema $RootSchema -Schema $itemSchema -Value $item -Path "${Path}[$index]" -Errors $Errors
                $index++
            }
        }
    }
}

function Assert-JsonArtifactContract {
    param(
        [Parameter(Mandatory = $true)][string]$SchemaPath,
        [Parameter(Mandatory = $true)][string]$ArtifactPath
    )

    if (-not (Test-Path -LiteralPath $SchemaPath)) {
        throw "Schema not found: $SchemaPath"
    }

    if (-not (Test-Path -LiteralPath $ArtifactPath)) {
        throw "Artifact not found: $ArtifactPath"
    }

    if ($ReadOnlyAnalysis) {
        $current = $ArtifactPath
        while ($current) { if ((Get-Item -LiteralPath $current -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) { throw "Linked analysis output is not allowed." }; $current = Split-Path -Parent $current }
        if ((Get-Item -LiteralPath $ArtifactPath).Length -gt $script:ReadOnlyMaximumOutputBytes) { throw "Analysis output exceeds its size limit." }
    }
    $schema = Get-Content -LiteralPath $SchemaPath -Raw | ConvertFrom-Json
    $artifact = Get-Content -LiteralPath $ArtifactPath -Raw | ConvertFrom-Json
    if ($ReadOnlyAnalysis -and [string]$artifact.ticketKey -cne $TicketKey) { throw "Analysis output returned a different ticket identity." }
    $errors = [System.Collections.Generic.List[string]]::new()
    Test-JsonSchemaValue -RootSchema $schema -Schema $schema -Value $artifact -Path '$' -Errors $errors

    if ($errors.Count -gt 0) {
        throw "Schema validation failed for $(Get-RelativeRunPath $ArtifactPath): $($errors -join '; ')"
    }
}

function New-AgentState {
    param([string]$Status = "not-started")

    [pscustomobject]@{
        status = $Status
        lastRunAt = ""
        lastArtifact = ""
    }
}

<#
.SYNOPSIS
Loads legacy run state and adds any missing agent slots without discarding saved results.
#>
function Initialize-State {
    if (Test-Path -LiteralPath $script:StatePath) {
        $script:State = Get-Content -LiteralPath $script:StatePath -Raw | ConvertFrom-Json
    }
    else {
        $now = (Get-Date).ToUniversalTime().ToString("O")
        $script:State = [pscustomobject]@{
            ticketKey = $TicketKey
            createdAt = $now
            updatedAt = $now
            phase = "intake"
            status = "not-started"
            source = ""
            sourceTicketId = $TicketKey
            projectHint = ""
            projectRoot = ""
            mode = $Mode
            agents = [pscustomobject]@{}
            artifacts = @()
            openRequests = @()
            repoLocks = @()
        }
    }

    foreach ($property in @("ticketKey", "createdAt", "updatedAt", "phase", "status", "agents", "artifacts", "openRequests", "repoLocks")) {
        if (-not $script:State.PSObject.Properties[$property]) {
            switch ($property) {
                "ticketKey" { Set-ObjectProperty $script:State $property $TicketKey }
                "createdAt" { Set-ObjectProperty $script:State $property ((Get-Date).ToUniversalTime().ToString("O")) }
                "updatedAt" { Set-ObjectProperty $script:State $property ((Get-Date).ToUniversalTime().ToString("O")) }
                "phase" { Set-ObjectProperty $script:State $property "intake" }
                "status" { Set-ObjectProperty $script:State $property "not-started" }
                "agents" { Set-ObjectProperty $script:State $property ([pscustomobject]@{}) }
                "artifacts" { Set-ObjectProperty $script:State $property @() }
                "openRequests" { Set-ObjectProperty $script:State $property @() }
                "repoLocks" { Set-ObjectProperty $script:State $property @() }
            }
        }
    }

    foreach ($key in $script:AgentStateKeys) {
        if (-not $script:State.agents.PSObject.Properties[$key]) {
            Set-ObjectProperty $script:State.agents $key (New-AgentState)
        }
    }
}

function Get-RelativeRunPath {
    param([Parameter(Mandatory = $true)][string]$Path)

    $full = [System.IO.Path]::GetFullPath($Path)
    $prefix = $script:RunFolder.TrimEnd("\") + "\"
    if ($full.StartsWith($prefix, [System.StringComparison]::OrdinalIgnoreCase)) {
        return $full.Substring($prefix.Length).Replace("\", "/")
    }

    return $full
}

function Test-ActiveRequestFile {
    param([Parameter(Mandatory = $true)][string]$Path)

    try {
        $request = Get-Content -LiteralPath $Path -Raw | ConvertFrom-Json
        $status = Get-JsonPropertyValue $request "status"
        return $status -eq "open" -or $status -eq "in-progress"
    }
    catch {
        return $false
    }
}

function Update-StateFileLists {
    $prefix = $script:RunFolder.TrimEnd("\") + "\"
    $artifacts = @(
        Get-ChildItem -LiteralPath $script:RunFolder -File -Recurse |
            Where-Object { $_.FullName -notlike "*\logs\*" } |
            ForEach-Object { $_.FullName.Substring($prefix.Length).Replace("\", "/") } |
            Sort-Object
    )
    $requests = @(
        Get-ChildItem -LiteralPath (Join-Path $script:RunFolder "requests") -File -Recurse -ErrorAction SilentlyContinue |
            Where-Object { Test-ActiveRequestFile $_.FullName } |
            ForEach-Object { $_.FullName.Substring($prefix.Length).Replace("\", "/") } |
            Sort-Object
    )

    Set-ObjectProperty $script:State "artifacts" $artifacts
    Set-ObjectProperty $script:State "openRequests" $requests
}

function Save-State {
    Update-StateFileLists
    Set-ObjectProperty $script:State "updatedAt" ((Get-Date).ToUniversalTime().ToString("O"))
    $json = $script:State | ConvertTo-Json -Depth 24
    [System.IO.File]::WriteAllText($script:StatePath, $json)
}

function Set-RunState {
    param(
        [Parameter(Mandatory = $true)][string]$Phase,
        [Parameter(Mandatory = $true)][string]$Status
    )

    Set-ObjectProperty $script:State "phase" $Phase
    Set-ObjectProperty $script:State "status" $Status
    Save-State
}

function Get-RequestRecords {
    param(
        [string]$TargetAgent = "",
        [string[]]$Statuses = @("open", "in-progress")
    )

    $requestRoot = Join-Path $script:RunFolder "requests"
    if (-not (Test-Path -LiteralPath $requestRoot -PathType Container)) {
        return @()
    }

    $records = @()
    foreach ($file in Get-ChildItem -LiteralPath $requestRoot -File -ErrorAction SilentlyContinue) {
        try {
            $data = Get-Content -LiteralPath $file.FullName -Raw | ConvertFrom-Json
            $status = Get-JsonPropertyValue $data "status"
            $target = Get-JsonPropertyValue $data "targetAgent"
            if ([string]::IsNullOrWhiteSpace($target)) {
                $target = Get-JsonPropertyValue $data "to"
            }

            if ($Statuses.Count -gt 0 -and $Statuses -notcontains $status) {
                continue
            }

            if (-not [string]::IsNullOrWhiteSpace($TargetAgent) -and $target -ne $TargetAgent) {
                continue
            }

            $records += [pscustomobject]@{
                Path = $file.FullName
                RelativePath = Get-RelativeRunPath $file.FullName
                Data = $data
                Status = $status
                TargetAgent = $target
            }
        }
        catch {
            Write-RunLog "Ignoring unreadable request file $($file.Name): $($_.Exception.Message)"
        }
    }

    return $records
}

function Set-RequestRecordStatus {
    param(
        [Parameter(Mandatory = $true)][string]$Path,
        [Parameter(Mandatory = $true)][ValidateSet("open", "in-progress", "resolved", "waived")][string]$Status
    )

    $data = Get-Content -LiteralPath $Path -Raw | ConvertFrom-Json
    Set-ObjectProperty $data "status" $Status
    Set-ObjectProperty $data "updatedAt" ((Get-Date).ToUniversalTime().ToString("O"))
    [System.IO.File]::WriteAllText($Path, ($data | ConvertTo-Json -Depth 24))
}

function Set-AgentRequestStatus {
    param(
        [Parameter(Mandatory = $true)][string]$TargetAgent,
        [Parameter(Mandatory = $true)][ValidateSet("open", "in-progress", "resolved", "waived")][string]$Status,
        [string[]]$FromStatuses = @("open", "in-progress")
    )

    foreach ($record in @(Get-RequestRecords -TargetAgent $TargetAgent -Statuses $FromStatuses)) {
        Set-RequestRecordStatus $record.Path $Status
        Write-RunLog "Marked request $(Get-RelativeRunPath $record.Path) as $Status."
    }

    Save-State
}

function Test-OpenFixRequestExists {
    param(
        [Parameter(Mandatory = $true)][string]$TargetAgent,
        [Parameter(Mandatory = $true)][string]$Reason,
        [Parameter(Mandatory = $true)][string]$RequestedChange
    )

    foreach ($record in @(Get-RequestRecords -TargetAgent $TargetAgent -Statuses @("open", "in-progress"))) {
        $data = $record.Data
        if ((Get-JsonPropertyValue $data "kind") -ne "fix-request") {
            continue
        }

        if ((Get-JsonPropertyValue $data "reason") -eq $Reason -and
            (Get-JsonPropertyValue $data "requestedChange") -eq $RequestedChange) {
            return $true
        }
    }

    return $false
}

function Get-FixRequestSeverity {
    param(
        $AgentOutput,
        $FixRequest
    )

    $severity = "major"
    $relatedIndex = Get-JsonPropertyValue $FixRequest "relatedFindingIndex"
    $findings = Get-JsonPropertyValue $AgentOutput "findings"
    if (($relatedIndex -is [int] -or $relatedIndex -is [long]) -and $relatedIndex -ge 0 -and $relatedIndex -lt @($findings).Count) {
        $finding = @($findings)[$relatedIndex]
        if ($null -ne $finding) {
            $findingSeverity = Get-JsonPropertyValue $finding "severity"
            if ($findingSeverity -in @("blocking", "major", "minor")) {
                $severity = $findingSeverity
            }
        }
    }

    $status = Get-JsonPropertyValue $AgentOutput "status"
    if ($status -eq "failed") {
        $severity = "blocking"
    }

    return $severity
}

function Add-FixRequestsFromAgentOutput {
    param(
        [Parameter(Mandatory = $true)][ValidateSet("strict-reviewer", "verifier", "orchestrator")][string]$SourceAgent,
        [Parameter(Mandatory = $true)][string]$OutputRelativePath
    )

    $outputPath = Join-Path $script:RunFolder $OutputRelativePath
    if (-not (Test-Path -LiteralPath $outputPath)) {
        return
    }

    $output = Get-Content -LiteralPath $outputPath -Raw | ConvertFrom-Json
    $fixRequests = Get-JsonPropertyValue $output "fixRequests"
    if ($null -eq $fixRequests -or @($fixRequests).Count -eq 0) {
        return
    }

    $schemaPath = Join-Path $SquadRoot "schemas\fix-request.schema.json"
    foreach ($fix in @($fixRequests)) {
        $target = Get-JsonPropertyValue $fix "targetAgent"
        if ([string]::IsNullOrWhiteSpace($target)) {
            continue
        }

        $reason = Get-JsonPropertyValue $fix "reason"
        $requestedChange = Get-JsonPropertyValue $fix "requestedChange"
        if ([string]::IsNullOrWhiteSpace($reason) -or [string]::IsNullOrWhiteSpace($requestedChange)) {
            continue
        }

        if (Test-OpenFixRequestExists $target $reason $requestedChange) {
            continue
        }

        $safeSource = $SourceAgent -replace "[^A-Za-z0-9._-]+", "-"
        $safeTarget = $target -replace "[^A-Za-z0-9._-]+", "-"
        $path = Join-Path $script:RunFolder ("requests\{0}-{1}-to-{2}-fix.json" -f (Get-Date -Format "yyyyMMdd-HHmmss-fffffff"), $safeSource, $safeTarget)
        $payload = [pscustomobject]@{
            kind = "fix-request"
            ticketKey = $TicketKey
            sourceAgent = $SourceAgent
            targetAgent = $target
            severity = Get-FixRequestSeverity $output $fix
            reason = $reason
            evidence = "$(Get-JsonPropertyValue $fix "evidence")"
            rootCauseStatus = "$(Get-JsonPropertyValue $fix "rootCauseStatus")"
            requestedChange = $requestedChange
            validationRequired = "$(Get-JsonPropertyValue $fix "validationRequired")"
            contextArtifacts = @($OutputRelativePath)
            status = "open"
            createdAt = (Get-Date).ToUniversalTime().ToString("O")
            updatedAt = (Get-Date).ToUniversalTime().ToString("O")
        }

        if ([string]::IsNullOrWhiteSpace($payload.evidence)) {
            $payload.evidence = "See $OutputRelativePath."
        }
        if ($payload.rootCauseStatus -notin @("identified", "suspected", "unknown", "not-investigated")) {
            $payload.rootCauseStatus = "unknown"
        }
        if ([string]::IsNullOrWhiteSpace($payload.validationRequired)) {
            $payload.validationRequired = "Rerun review or verification for the affected scope."
        }

        # Keep incomplete or invalid JSON out of the queue if validation or publication fails.
        $temporaryPath = "$path.$([Guid]::NewGuid().ToString('N')).tmp"
        try {
            [System.IO.File]::WriteAllText($temporaryPath, ($payload | ConvertTo-Json -Depth 24))
            Assert-JsonArtifactContract $schemaPath $temporaryPath
            [System.IO.File]::Move($temporaryPath, $path)
        }
        finally {
            if (Test-Path -LiteralPath $temporaryPath -PathType Leaf) {
                Remove-Item -LiteralPath $temporaryPath -Force
            }
        }
        Write-RunLog "Created fix request $(Get-RelativeRunPath $path)."
    }

    Save-State
}

function Import-RepoLocksFromArtifact {
    param([Parameter(Mandatory = $true)][string]$OutputRelativePath)

    $path = Join-Path $script:RunFolder $OutputRelativePath
    if (-not (Test-Path -LiteralPath $path)) {
        return
    }

    try {
        $output = Get-Content -LiteralPath $path -Raw | ConvertFrom-Json
        $repoLocks = Get-JsonPropertyValue $output "repoLocks"
        if ($null -eq $repoLocks) {
            return
        }

        $normalized = @()
        foreach ($lock in @($repoLocks)) {
            $repo = Get-JsonPropertyValue $lock "repo"
            $ownerAgent = Get-JsonPropertyValue $lock "ownerAgent"
            $reason = Get-JsonPropertyValue $lock "reason"
            if ([string]::IsNullOrWhiteSpace($repo) -or [string]::IsNullOrWhiteSpace($ownerAgent) -or [string]::IsNullOrWhiteSpace($reason)) {
                continue
            }

            $normalized += [pscustomobject]@{
                repo = $repo
                pathGlob = "$(Get-JsonPropertyValue $lock "pathGlob")"
                ownerAgent = $ownerAgent
                reason = $reason
            }
        }

        if ($normalized.Count -gt 0) {
            Set-ObjectProperty $script:State "repoLocks" @($normalized)
            Save-State
            Write-RunLog "Imported $($normalized.Count) repo lock(s) from $OutputRelativePath."
        }
    }
    catch {
        Write-RunLog "Could not import repo locks from ${OutputRelativePath}: $($_.Exception.Message)"
    }
}

<#
.SYNOPSIS
Applies the existing repository ownership checks to BE, DB, and FE implementations.
#>
function Assert-AgentRepoLocks {
    param([Parameter(Mandatory = $true)][string]$AgentId)

    if ($AgentId -notin $script:ImplementationAgentIds) {
        return
    }

    $locks = @($script:State.repoLocks)
    if ($locks.Count -eq 0) {
        return
    }

    $agentRepos = @(
        $locks |
            Where-Object { (Get-JsonPropertyValue $_ "ownerAgent") -eq $AgentId } |
            ForEach-Object { Get-JsonPropertyValue $_ "repo" }
    )

    if ($agentRepos.Count -eq 0) {
        return
    }

    if (-not [string]::IsNullOrWhiteSpace($ImplementationWorkerAgentId) -and $ImplementationWorkerAgentId -ceq $AgentId) {
        $ownedLocks = @($locks | Where-Object { (Get-JsonPropertyValue $_ "ownerAgent") -ceq $AgentId })
        foreach ($ownedLock in $ownedLocks) {
            $ownedRepo = [string](Get-JsonPropertyValue $ownedLock "repo")
            $ownedScope = ([string](Get-JsonPropertyValue $ownedLock "pathGlob")).Replace("\", "/").Trim("/")
            if (-not $ownedScope -or $ownedScope -match "[\*\?\[]") { throw "Parallel implementation for $AgentId requires an explicit non-overlapping file scope." }
            foreach ($otherLock in @($locks | Where-Object {
                (Get-JsonPropertyValue $_ "ownerAgent") -ne $AgentId -and
                (Get-JsonPropertyValue $_ "ownerAgent") -ne "orchestrator" -and
                (Get-JsonPropertyValue $_ "repo") -ceq $ownedRepo
            })) {
                $otherScope = ([string](Get-JsonPropertyValue $otherLock "pathGlob")).Replace("\", "/").Trim("/")
                if (-not $otherScope -or $otherScope -match "[\*\?\[]" -or $ownedScope -ceq $otherScope -or
                    $ownedScope.StartsWith($otherScope + "/", [StringComparison]::OrdinalIgnoreCase) -or
                    $otherScope.StartsWith($ownedScope + "/", [StringComparison]::OrdinalIgnoreCase)) {
                    throw "Repo lock conflict for ${AgentId}: $ownedRepo has overlapping or unbounded path ownership."
                }
            }
        }
        return
    }

    $conflicts = @(
        $locks |
            Where-Object {
                $owner = Get-JsonPropertyValue $_ "ownerAgent"
                $repo = Get-JsonPropertyValue $_ "repo"
                $owner -ne $AgentId -and $owner -ne "orchestrator" -and $agentRepos -contains $repo
            }
    )

    if ($conflicts.Count -gt 0) {
        $summary = ($conflicts | ForEach-Object { "$(Get-JsonPropertyValue $_ "repo") locked by $(Get-JsonPropertyValue $_ "ownerAgent")" }) -join "; "
        throw "Repo lock conflict for ${AgentId}: $summary"
    }
}

<#
.SYNOPSIS
Saves the latest agent activity and independent Orchestrator intake/planning stage records.
.PARAMETER StateKey
Agent slot in the persisted run state.
.PARAMETER Status
Lifecycle status shared by the chart and steps view.
.PARAMETER Artifact
Run-relative output identifying the current stage; an empty value preserves the previous path.
#>
function Set-AgentState {
    param(
        [Parameter(Mandatory = $true)][string]$StateKey,
        [Parameter(Mandatory = $true)][string]$Status,
        [string]$Artifact = ""
    )

    $agent = $script:State.agents.$StateKey
    Set-ObjectProperty $agent "status" $Status
    Set-ObjectProperty $agent "lastRunAt" ((Get-Date).ToUniversalTime().ToString("O"))
    if (-not [string]::IsNullOrWhiteSpace($Artifact)) {
        Set-ObjectProperty $agent "lastArtifact" $Artifact
    }

    if ($StateKey -eq "orchestrator") {
        $effectiveArtifact = if ($Artifact) { $Artifact } else { [string]$agent.lastArtifact }
        $phase = if ($effectiveArtifact.Replace("\", "/") -eq "analysis/orchestrator-intake.json") { "intake" } elseif ($effectiveArtifact.Replace("\", "/") -eq "assignments/orchestrator-decision.json") { "assignment" } else { "" }
        if ($phase) {
            $phases = Get-JsonPropertyValue $agent "phases"
            if (-not $phases) { $phases = [pscustomobject]@{}; Set-ObjectProperty $agent "phases" $phases }
            Set-ObjectProperty $phases $phase ([pscustomobject]@{ status = $Status; lastRunAt = $agent.lastRunAt; lastArtifact = $effectiveArtifact })
        }
    }
    Save-State
}

<#
.SYNOPSIS
Marks active work and unsaved input requests as failed after an unrecoverable runner exception.
#>
function Set-InProgressAgentsFailed {
    if ($null -eq $script:State -or $null -eq $script:State.agents) {
        return
    }

    foreach ($agentProperty in @($script:State.agents.PSObject.Properties)) {
        $agent = $agentProperty.Value
        if ($null -ne $agent -and (Get-JsonPropertyValue $agent "status") -in @("in-progress", $script:WaitingForInput)) {
            Set-ObjectProperty $agent "status" "failed"
            $phases = Get-JsonPropertyValue $agent "phases"
            if ($phases) {
                foreach ($phase in $phases.PSObject.Properties) {
                    if ($phase.Value.status -in @("in-progress", $script:WaitingForInput)) { Set-ObjectProperty $phase.Value "status" "failed" }
                }
            }
            Set-ObjectProperty $agent "lastRunAt" ((Get-Date).ToUniversalTime().ToString("O"))
        }
    }

    Save-State
}

function Test-RunStopped {
    $status = Get-JsonPropertyValue $script:State "status"
    return $status -in @("blocked", "failed", $script:EnvironmentBlocked, $script:WaitingForInput)
}

<#
.SYNOPSIS
Resets generated artifacts and all agent states for a fresh analysis run.
#>
function Reset-GeneratedArtifactsForAnalysisRun {
    if ($Mode -notin @("AnalyzeOnly", "FullFlow")) {
        return
    }

    foreach ($relative in @("analysis", "assignments", "implementation", "requests", "review", "verification")) {
        $folder = Join-Path $script:RunFolder $relative
        if (-not (Test-Path -LiteralPath $folder -PathType Container)) {
            continue
        }

        Get-ChildItem -LiteralPath $folder -File -Recurse -ErrorAction SilentlyContinue |
            ForEach-Object { Remove-Item -LiteralPath $_.FullName -Force }
    }

    foreach ($key in $script:AgentStateKeys) {
        Set-ObjectProperty $script:State.agents $key (New-AgentState)
    }

    Set-ObjectProperty $script:State "openRequests" @()
    Set-ObjectProperty $script:State "repoLocks" @()
    if ($script:State.PSObject.Properties["branches"]) {
        Set-ObjectProperty $script:State "branches" @()
    }

    Save-State
    Write-RunLog "Reset generated run artifacts before fresh analysis."
}

function Add-Handoff {
    param(
        [Parameter(Mandatory = $true)][string]$From,
        [Parameter(Mandatory = $true)][string]$To,
        [Parameter(Mandatory = $true)][string]$Reason
    )

    $safeFrom = $From -replace "[^A-Za-z0-9._-]+", "-"
    $safeTo = $To -replace "[^A-Za-z0-9._-]+", "-"
    $path = Join-Path $script:RunFolder ("requests\{0}-{1}-to-{2}.json" -f (Get-Date -Format "yyyyMMdd-HHmmss-fffffff"), $safeFrom, $safeTo)
    $payload = [pscustomobject]@{
        kind = "handoff"
        from = $From
        to = $To
        reason = $Reason
        status = "resolved"
        createdAt = (Get-Date).ToUniversalTime().ToString("O")
        updatedAt = (Get-Date).ToUniversalTime().ToString("O")
    }
    [System.IO.File]::WriteAllText($path, ($payload | ConvertTo-Json -Depth 8))
    Save-State
}

function Write-Markdown {
    param(
        [Parameter(Mandatory = $true)][string]$RelativePath,
        [Parameter(Mandatory = $true)][string]$Content
    )

    $path = Join-Path $script:RunFolder $RelativePath
    New-Item -ItemType Directory -Force -Path (Split-Path -Parent $path) | Out-Null
    [System.IO.File]::WriteAllText($path, $Content)
}

function Write-JsonArtifact {
    param(
        [Parameter(Mandatory = $true)][string]$RelativePath,
        [Parameter(Mandatory = $true)]$Value
    )

    $path = Join-Path $script:RunFolder $RelativePath
    New-Item -ItemType Directory -Force -Path (Split-Path -Parent $path) | Out-Null
    [System.IO.File]::WriteAllText($path, ($Value | ConvertTo-Json -Depth 24))
}

<#
.SYNOPSIS
Produces schema-valid placeholders for each role without invoking Codex or modifying product code.
#>
function Write-DryRunArtifact {
    param(
        [Parameter(Mandatory = $true)][string]$AgentId,
        [Parameter(Mandatory = $true)][string]$OutputRelativePath
    )

    switch ($AgentId) {
        "ticket-fetcher" {
            Write-JsonArtifact $OutputRelativePath ([pscustomobject]@{
                ticketKey = $TicketKey; ticketId = [string](Get-JsonPropertyValue $script:State "sourceTicketId"); ticketUrl = [string](Get-JsonPropertyValue $script:State "ticketUrl")
                status = "ready"; statusReason = "Simulated Jira fetch; no external service was contacted."
                ticketText = "# Simulated Jira ticket`n`nDry-run content only."
            })
        }
        "orchestrator" {
            Write-Markdown $script:WorkflowSpecification "# Specification`n`nSimulation only. No implementation has run.`n`nDB -> BE -> FE -> Reviewer -> Verifier after approval and manual start."
            Write-JsonArtifact $OutputRelativePath ([pscustomobject]@{
                ticketKey = $TicketKey
                runFolder = $script:RunFolder
                status = "ready"
                currentPhase = $script:State.phase
                nextAgent = "none"
                decision = "Dry run orchestration completed."
                reason = "Dry run mode does not invoke Codex or edit product code."
                parallelAllowed = $false
                actions = @([pscustomobject]@{ type = "stop"; targetAgent = "none"; description = "Dry run only."; artifactPath = $OutputRelativePath })
                repoLocks = @()
                blockers = @()
                updatedArtifacts = @($OutputRelativePath)
            })
        }
        "ba-analyst" {
            Write-Markdown $script:WorkflowRequirements "# Requirements`n`nSimulation only. Review the proposed behavior and acceptance criteria before approval."
            Write-Markdown "analysis\requirement-summary.md" "# Requirement Summary`r`n`r`nDry run placeholder. No Codex analysis was executed."
            Write-Markdown "analysis\scope-map.md" "# Scope Map`r`n`r`nDry run placeholder."
            Write-Markdown "analysis\implementation-plan.md" "# Implementation Plan`r`n`r`nDry run placeholder."
            Write-Markdown "analysis\checklist.md" "# Checklist`r`n`r`n- [ ] Replace dry run with a real agent run."
            Write-Markdown "analysis\open-questions.md" "# Open Questions`r`n`r`nNone from dry run."
            Write-JsonArtifact $OutputRelativePath ([pscustomobject]@{
                ticketKey = $TicketKey
                status = "ready"
                requirementSummary = "Dry run placeholder. No Codex analysis was executed."
                acceptanceCriteria = @()
                assumptions = @("Dry run mode validates runner wiring only.")
                openQuestions = @()
                scopeMap = @()
                workstreams = [pscustomobject]@{ beDbRequired = $true; dbRequired = $true; feRequired = $true; reviewRequired = $true; verificationRequired = $true; notes = "Dry run exercises every agent path." }
                implementationPlan = @(
                    [pscustomobject]@{
                        step = 1
                        owner = $script:DatabaseAgentId
                        title = "Dry run DB placeholder"
                        description = "Dry run database assignment."
                        targetRepositories = @("none")
                        likelyFiles = @("none")
                        acceptanceEvidence = "Dry run DB path is exercised."
                        validation = "dry-run"
                        dependencies = @()
                        risk = "low"
                    },
                    [pscustomobject]@{
                        step = 2
                        owner = "be-db"
                        title = "Dry run BE placeholder"
                        description = "Dry run BE placeholder."
                        targetRepositories = @("none")
                        likelyFiles = @("none")
                        acceptanceEvidence = "Dry run BE path is exercised."
                        validation = "dry-run"
                        dependencies = @()
                        risk = "low"
                    },
                    [pscustomobject]@{
                        step = 3
                        owner = "fe"
                        title = "Dry run FE placeholder"
                        description = "Dry run FE placeholder."
                        targetRepositories = @("none")
                        likelyFiles = @("none")
                        acceptanceEvidence = "Dry run FE path is exercised."
                        validation = "dry-run"
                        dependencies = @()
                        risk = "low"
                    }
                )
                checklist = @()
                risks = @()
                reviewerFocusAreas = @("Dry run placeholder.")
                verificationFocusAreas = @("Dry run placeholder.")
                artifactsWritten = @("analysis/requirement-summary.md", "analysis/scope-map.md", "analysis/implementation-plan.md", "analysis/checklist.md", "analysis/open-questions.md", $OutputRelativePath)
            })
        }
        "db" {
            Write-Markdown "implementation\db-report.md" "# DB Report`r`n`r`nDry run placeholder. No product code was changed."
            Write-JsonArtifact $OutputRelativePath ([pscustomobject]@{
                ticketKey = $TicketKey
                agent = "db"
                status = "completed"
                statusReason = "Dry run DB path completed without invoking Codex."
                assignmentPath = "assignments/db.md"
                implementationSummary = "Dry run placeholder. No product code was changed."
                changedFiles = @([pscustomobject]@{ path = "none"; changeType = "unchanged"; reason = "Dry run mode." })
                commandsRun = @([pscustomobject]@{ cwd = $ProjectRoot; command = "dry-run"; result = "skipped"; exitCode = $null; evidence = "Dry run skips product validation."; notes = "Codex was not invoked." })
                assumptions = @()
                validationGaps = @("Real DB implementation was not executed.")
                blockers = @()
                selfReview = [pscustomobject]@{
                    completed = $true
                    scopeControlled = $true
                    patternsFollowed = $true
                    testsConsidered = $true
                    concerns = @("Dry run does not validate product behavior.")
                }
                artifactsWritten = @("implementation/db-report.md", $OutputRelativePath)
            })
        }
        "be-db" {
            Write-Markdown "implementation\be-db-report.md" "# BE Report`r`n`r`nDry run placeholder. No product code was changed."
            Write-JsonArtifact $OutputRelativePath ([pscustomobject]@{
                ticketKey = $TicketKey
                agent = "be-db"
                status = "completed"
                statusReason = "Dry run BE path completed without invoking Codex."
                assignmentPath = "assignments/be-db.md"
                implementationSummary = "Dry run placeholder. No product code was changed."
                changedFiles = @([pscustomobject]@{ path = "none"; changeType = "unchanged"; reason = "Dry run mode." })
                commandsRun = @([pscustomobject]@{ cwd = $ProjectRoot; command = "dry-run"; result = "skipped"; exitCode = $null; evidence = "Dry run skips product validation."; notes = "Codex was not invoked." })
                assumptions = @()
                validationGaps = @("Real BE implementation was not executed.")
                blockers = @()
                selfReview = [pscustomobject]@{
                    completed = $true
                    scopeControlled = $true
                    patternsFollowed = $true
                    testsConsidered = $true
                    concerns = @("Dry run does not validate product behavior.")
                }
                artifactsWritten = @("implementation/be-db-report.md", $OutputRelativePath)
            })
        }
        "fe" {
            Write-Markdown "implementation\fe-report.md" "# FE Report`r`n`r`nDry run placeholder. No product code was changed."
            Write-JsonArtifact $OutputRelativePath ([pscustomobject]@{
                ticketKey = $TicketKey
                agent = "fe"
                status = "completed"
                statusReason = "Dry run FE path completed without invoking Codex."
                assignmentPath = "assignments/fe.md"
                implementationSummary = "Dry run placeholder. No product code was changed."
                changedFiles = @([pscustomobject]@{ path = "none"; changeType = "unchanged"; reason = "Dry run mode." })
                commandsRun = @([pscustomobject]@{ cwd = $ProjectRoot; command = "dry-run"; result = "skipped"; exitCode = $null; evidence = "Dry run skips product validation."; notes = "Codex was not invoked." })
                assumptions = @()
                validationGaps = @("Real FE implementation was not executed.")
                blockers = @()
                selfReview = [pscustomobject]@{
                    completed = $true
                    scopeControlled = $true
                    patternsFollowed = $true
                    testsConsidered = $true
                    concerns = @("Dry run does not validate product behavior.")
                }
                artifactsWritten = @("implementation/fe-report.md", $OutputRelativePath)
            })
        }
        "strict-reviewer" {
            Write-Markdown "review\review-report.md" "# Strict Review`r`n`r`nDry run placeholder. No real diff was reviewed."
            Write-JsonArtifact $OutputRelativePath ([pscustomobject]@{
                ticketKey = $TicketKey
                status = "passed"
                stageResults = @(
                    [pscustomobject]@{ stage = "spec-compliance"; result = "passed"; summary = "Dry run placeholder. No real diff was reviewed." },
                    [pscustomobject]@{ stage = "project-quality"; result = "passed"; summary = "Dry run placeholder. No real diff was reviewed." }
                )
                reviewedScope = @("dry-run")
                summary = "Dry run placeholder. No real diff was reviewed."
                findings = @()
                blockingCount = 0
                majorCount = 0
                minorCount = 0
                fixRequests = @()
                artifactsWritten = @("review/review-report.md", $OutputRelativePath)
            })
        }
        "verifier" {
            Write-Markdown "verification\verification-report.md" "# Verification`r`n`r`nDry run placeholder. No validation commands were executed."
            Write-JsonArtifact $OutputRelativePath ([pscustomobject]@{
                ticketKey = $TicketKey
                status = "passed"
                summary = "Dry run placeholder. No validation commands were executed."
                commandsRun = @([pscustomobject]@{ cwd = $ProjectRoot; command = "dry-run"; result = "skipped"; exitCode = $null; evidence = "Dry run completed without executing product commands."; notes = "Codex was not invoked." })
                checks = @([pscustomobject]@{ name = "runner wiring"; result = "passed"; evidence = "Dry run completed." })
                failures = @()
                skippedChecks = @([pscustomobject]@{ name = "real build/test"; reason = "Dry run mode."; risk = "No implementation behavior was validated." })
                fixRequests = @()
                artifactsWritten = @("verification/verification-report.md", $OutputRelativePath)
            })
        }
    }
}

<#
.SYNOPSIS
Fetches the selected Jira issue through Codex's connected Atlassian tools or retains explicit manual intake.
#>
function Invoke-TicketFetcher {
    if ($ReadOnlyAnalysis) {
        $provided = @()
        foreach ($relative in @("source/ticket-input.md", "source/custom-prompt.md")) {
            $content = [IO.File]::ReadAllText((Join-Path $script:RunFolder $relative))
            if (-not [string]::IsNullOrWhiteSpace($content)) { $provided += $content }
        }
        if ($provided.Count -eq 0) { throw "Read-only analysis requires supplied Ticket details or a Custom prompt." }
        Write-Markdown "source/ticket.md" ($provided -join "

")
        Set-AgentState "ticketFetcher" "skipped" "source/ticket.md"
        Write-RunLog "Using supplied task context. Jira retrieval and external tool connections were not performed."
        return
    }
    $source = Get-JsonPropertyValue $script:State "source"
    if ($source -ne "Jira") {
        Set-AgentState "ticketFetcher" "complete" "source/ticket.md"
        Write-RunLog "Using supplied manual ticket text."
        return
    }
    $ticketId = [string](Get-JsonPropertyValue $script:State "sourceTicketId")
    $ticketUrl = [string](Get-JsonPropertyValue $script:State "ticketUrl")
    $siteContext = if ([string]::IsNullOrWhiteSpace($ticketUrl)) { "No Jira site was supplied; use the connected site only when the issue is unambiguous. Return an empty ticketUrl." } else { "Selected Jira issue URL: $ticketUrl . Resolve the Atlassian site from this URL and fetch only that site's issue. Return this exact ticketUrl. If that site is inaccessible, return blocked; never substitute another site's matching key." }
    Invoke-Agent -AgentId "ticket-fetcher" -StateKey "ticketFetcher" -Phase "intake" `
        -PromptRelativePath "prompts/ticket-fetcher.md" -SchemaRelativePath "schemas/ticket-fetch.schema.json" `
        -OutputRelativePath "source/ticket-fetch.json" -PromptBody "Fetch Jira issue $ticketId using the connected Atlassian tools. Return ticketKey as $TicketKey and ticketId as $ticketId exactly. ticketId means the requested issue key, never Jira's numeric internal ID. $siteContext Return blocked if unavailable or inaccessible. Do not substitute pasted text for a successful fetch."
    if (Test-RunStopped) { return }
    $fetched = [IO.File]::ReadAllText((Join-Path $script:RunFolder "source/ticket-fetch.json")) | ConvertFrom-Json
    if ($fetched.ticketKey -ne $TicketKey -or $fetched.ticketId -ne $ticketId -or [string]::IsNullOrWhiteSpace($fetched.ticketText)) { throw "Jira fetch did not return the selected issue and its contents." }
    if (-not [string]::IsNullOrWhiteSpace($ticketUrl) -and [string](Get-JsonPropertyValue $fetched "ticketUrl") -cne $ticketUrl) { throw "Jira fetch did not confirm the selected issue URL and site." }
    Write-Markdown "source/jira-ticket.md" $fetched.ticketText
    $context = @()
    foreach ($relative in @("source/ticket-input.md", "source/custom-prompt.md")) {
        $inputPath = Join-Path $script:RunFolder $relative
        if (Test-Path -LiteralPath $inputPath) {
            $text = [IO.File]::ReadAllText($inputPath)
            if (-not [string]::IsNullOrWhiteSpace($text)) { $context += $text }
        }
    }
    Write-Markdown "source/ticket.md" ($fetched.ticketText + "`n`nUser context:`n" + ($context -join "`n`n"))
}

<#
.SYNOPSIS
Accepts validated results, keeps actionable quality failures repairable, and stops technical blockers.
.PARAMETER AgentId
Role that produced the artifact.
.PARAMETER StateKey
Saved agent state entry to update.
.PARAMETER Phase
Current runner phase.
.PARAMETER SchemaPath
Output contract required for accepting the artifact.
.PARAMETER OutputPath
Absolute path of the produced JSON artifact.
.PARAMETER OutputRelativePath
Run-relative path recorded in lifecycle state.
.OUTPUTS
Whether a valid artifact was accepted.
#>
function Test-AgentRequestsResolved {
    param([string]$AgentId, [string]$Status, [bool]$Stopped)
    if ($Stopped) { return $false }
    return ($AgentId -in $script:ImplementationAgentIds -and $Status -eq "completed") -or
        ($AgentId -eq "orchestrator")
}

function Set-AgentCompletionFromArtifact {
    param(
        [Parameter(Mandatory = $true)][string]$AgentId,
        [Parameter(Mandatory = $true)][string]$StateKey,
        [Parameter(Mandatory = $true)][string]$Phase,
        [Parameter(Mandatory = $true)][string]$SchemaPath,
        [Parameter(Mandatory = $true)][string]$OutputPath,
        [Parameter(Mandatory = $true)][string]$OutputRelativePath
    )

    if (-not (Test-Path -LiteralPath $OutputPath) -or (Get-Item -LiteralPath $OutputPath).Length -eq 0) {
        return $false
    }

    try {
        Assert-JsonArtifactContract $SchemaPath $OutputPath
        $artifact = [IO.File]::ReadAllText($OutputPath) | ConvertFrom-Json
        if ($ReadOnlyAnalysis -and $AgentId -eq "orchestrator" -and [string]$artifact.currentPhase -cne $Phase) { throw "The orchestrator output phase does not match its assigned stage." }
        Save-AgentMarkdownArtifacts -AgentId $AgentId -Phase $Phase -Artifact $artifact
        $artifactStatus = Get-JsonPropertyValue $artifact "status"
        if ($AgentId -eq "orchestrator") {
            Import-RepoLocksFromArtifact $OutputRelativePath
        }

        $blockingQuestions = $AgentId -eq "ba-analyst" -and @($artifact.openQuestions | Where-Object { $_.blocking }).Count -gt 0
        $userDecision = $AgentId -eq "orchestrator" -and @($artifact.blockers | Where-Object { $_.owner -eq "user" }).Count -gt 0
        $repairableQualityFailure = $Mode -eq "FullFlow" -and $AgentId -in @("strict-reviewer", "verifier") -and
            $artifactStatus -eq "failed" -and @((Get-JsonPropertyValue $artifact "fixRequests") | Where-Object {
                (Get-JsonPropertyValue $_ "targetAgent") -in $script:ImplementationAgentIds
            }).Count -gt 0
        $qualityNeedsChanges = $Mode -eq "FullFlow" -and $AgentId -in @("strict-reviewer", "verifier") -and
            $artifactStatus -in @("changes-requested", "partial")
        if ($repairableQualityFailure -or $qualityNeedsChanges) {
            Set-AgentState $StateKey "blocked" $OutputRelativePath
        }
        elseif ($artifactStatus -in $script:TechnicalFailureStatuses) {
            Set-AgentState $StateKey $artifactStatus $OutputRelativePath
            Set-RunState $Phase $artifactStatus
        }
        elseif ($artifactStatus -eq "needs-user-input" -or $blockingQuestions -or $userDecision) {
            Set-AgentState $StateKey $script:WaitingForInput $OutputRelativePath
            Set-RunState $Phase $script:WaitingForInput
        }
        else {
            Set-AgentState $StateKey "complete" $OutputRelativePath
        }

        if (Test-AgentRequestsResolved $AgentId $artifactStatus (Test-RunStopped)) {
            Set-AgentRequestStatus $AgentId "resolved" @("in-progress")
        }

        Write-RunLog "Accepted $AgentId artifact $OutputRelativePath with status '$artifactStatus'."
        return $true
    }
    catch {
        Write-RunLog "Could not accept existing $AgentId artifact after Codex failure: $($_.Exception.Message)"
        return $false
    }
}

<#
.SYNOPSIS
Checks the actual workspace before a model turn and records a recoverable environment blocker without discarding artifacts.
.PARAMETER Directory
Working root used for the upcoming Codex invocation.
#>
function Assert-CodexEnvironment {
    param([string]$Directory)

    if ($ReadOnlyAnalysis) {
        $script:ReadOnlyPolicy = Assert-ReadOnlyAnalysisPolicy -PolicyPath $AnalysisPolicyPath -RunFolder $script:RunFolder -Executable $CodexCommand
        $script:CodexApprovalArguments = @("--no-daemon", "--ask-for-approval", "never", "exec", "--ignore-user-config")
        $script:CodexEnvironmentArguments = @("--sandbox", "read-only", "--ephemeral") + @($script:ReadOnlyPolicy.isolationArguments)
        $script:VerifiedEnvironmentDirectory = $Directory
        Write-RunLog "Read-only policy proof accepted. Authentication is configured; provider and model access are not pre-verified."
        return
    }
    $result = Get-CodexEnvironmentReadiness -Directory $Directory -Repository $ProjectRoot -Executable $CodexCommand
    Write-JsonArtifact $script:EnvironmentReportPath $result
    if (-not $result.ready) {
        Set-ObjectProperty $script:State "environmentMessage" $result.detail
        Set-RunState $script:State.phase $script:EnvironmentBlocked
        throw $result.detail
    }
    $script:CodexEnvironmentArguments = @($result.arguments)
    $script:CodexApprovalArguments = @($result.approvalArguments)
    $script:VerifiedEnvironmentDirectory = $Directory
    Set-ObjectProperty $script:State "environmentMessage" ""
    Write-RunLog "Environment ready. Sandbox=$($result.sandbox). Shell, repository read and workspace write/read/delete checked."
}

<#
.SYNOPSIS
Keeps runtime blockers distinct from ticket questions and model failures.
.PARAMETER AgentId
Role whose subprocess diagnostics are inspected.
.PARAMETER StateKey
Saved agent slot.
.PARAMETER Phase
Current stage of the run.
.PARAMETER ErrorLog
Current invocation's stderr file, never a stale diagnostic from another run.
.OUTPUTS
Whether an environment blocker was recorded.
#>
function Test-AgentEnvironmentFailure {
    param([string]$AgentId, [string]$StateKey, [string]$Phase, [string]$ErrorLog)

    if ($script:State.agents.$StateKey.status -eq "complete" -or -not (Test-Path -LiteralPath $ErrorLog)) { return $false }
    $failure = Get-CodexEnvironmentFailure ([IO.File]::ReadAllText($ErrorLog))
    if (-not $failure) { return $false }
    Set-ObjectProperty $script:State "environmentMessage" $failure.detail
    Set-AgentState $StateKey $script:EnvironmentBlocked
    Set-RunState $Phase $script:EnvironmentBlocked
    Write-RunLog "$AgentId blocked by environment ($($failure.code)). $($failure.detail)"
    return $true
}

<#
.SYNOPSIS
Persists only allowlisted Markdown supplied in validated structured agent output.
.PARAMETER AgentId
Role that owns the Markdown documents.
.PARAMETER Phase
Orchestrator stage controlling assignment permissions.
.PARAMETER Artifact
Schema-validated role output.
#>
function Save-AgentMarkdownArtifacts {
    param([string]$AgentId, [string]$Phase, $Artifact)

    $allowed = if ($AgentId -eq "ba-analyst") {
        @($script:WorkflowRequirements, "analysis/requirement-summary.md", "analysis/scope-map.md", "analysis/implementation-plan.md", "analysis/checklist.md", "analysis/open-questions.md")
    } elseif ($AgentId -eq "orchestrator" -and $Phase -eq "assignment") {
        @($script:WorkflowSpecification, "assignments/db.md", "assignments/be-db.md", "assignments/fe.md")
    } elseif ($AgentId -eq "strict-reviewer") { @("review/review-report.md")
    } elseif ($AgentId -eq "verifier") { @("verification/verification-report.md")
    } else { @() }
    $seen = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    # Get-JsonPropertyValue deliberately returns collection properties as one
    # pipeline object. Assign first, then array-wrap the value so PowerShell
    # enumerates the documents instead of treating the whole array as one item.
    $documentValue = Get-JsonPropertyValue $Artifact "artifactContents"
    $documents = @($documentValue)
    foreach ($document in $documents) {
        if ($null -eq $document) { continue }
        if ($document.path -cnotin $allowed -or -not $seen.Add($document.path) -or [string]::IsNullOrWhiteSpace($document.content) -or [Text.Encoding]::UTF8.GetByteCount($document.content) -gt $script:MaximumReviewArtifactBytes) { throw "Invalid or duplicate runner-owned Markdown artifact." }
        $current = Join-Path $script:RunFolder $document.path
        while ($current) {
            if ((Test-Path -LiteralPath $current) -and ((Get-Item -LiteralPath $current -Force).Attributes -band [IO.FileAttributes]::ReparsePoint)) { throw "Linked Markdown artifact paths are not supported." }
            $current = Split-Path -Parent $current
        }
    }
    if ($Artifact.status -in @("ready", "complete", $script:NoActionNeeded)) {
        # Build this as an array explicitly. Returning a one-item array from an
        # if branch is pipeline-enumerated by PowerShell and becomes a scalar;
        # subsequent += operations would then concatenate path strings.
        $required = @()
        if ($AgentId -eq "ba-analyst") {
            $required += $allowed
        }
        elseif ($AgentId -eq "orchestrator" -and $Phase -eq "assignment") {
            $required += $script:WorkflowSpecification
        }
        if ($AgentId -eq "orchestrator" -and $Phase -eq "assignment") {
            $analysisPath = Join-Path $script:RunFolder "analysis/ba-analysis.json"
            $analysis = [IO.File]::ReadAllText($analysisPath) | ConvertFrom-Json
            $plan = @(Get-ImplementationAgentPlan -Analysis $analysis -Decision $Artifact -Folder $script:RunFolder -DocumentPaths @($documents | Where-Object { $null -ne $_ } | ForEach-Object { $_.path }))
            $required += @($plan | Where-Object { $_.required } | ForEach-Object { $_.assignmentPath })
        }
        foreach ($relative in $required) {
            if (-not $seen.Contains($relative)) { throw "Required agent document was not returned in artifactContents: $relative" }
        }
    }
    foreach ($document in $documents) {
        if ($null -ne $document) { Write-Markdown $document.path $document.content }
    }
}

<#
.SYNOPSIS
Reuses completed analysis steps only within an unchanged revision bundle, with a clean matching checkout for BA output.
.PARAMETER AgentId
Role being considered for reuse.
.PARAMETER SchemaRelativePath
Existing artifact contract.
.PARAMETER OutputRelativePath
Output file of this particular stage.
.OUTPUTS
Whether the completed stage can safely be reused.
#>
function Test-AnalysisArtifactReusable {
    param([string]$AgentId, [string]$SchemaRelativePath, [string]$OutputRelativePath)

    if ($OutputRelativePath -notin @("source/ticket-fetch.json", "analysis\orchestrator-intake.json", "analysis\ba-analysis.json", "assignments\orchestrator-decision.json")) { return $false }
    $path = Join-Path $script:RunFolder $OutputRelativePath
    if (-not (Test-Path -LiteralPath $path)) { return $false }
    try {
        Assert-JsonArtifactContract (Join-Path $SquadRoot $SchemaRelativePath) $path
        $artifact = [IO.File]::ReadAllText($path) | ConvertFrom-Json
        if ($artifact.status -notin @("ready", "complete")) { return $false }
        if ($AgentId -in @("ba-analyst", "orchestrator") -and $OutputRelativePath -ne "analysis\orchestrator-intake.json") {
            $assessment = Get-JsonPropertyValue $artifact "implementationAssessment"
            if (-not $assessment) { return $false }
            $head = Invoke-Git @("--no-optional-locks", "-C", $ProjectRoot, "rev-parse", "HEAD")
            $changes = Invoke-Git @("--no-optional-locks", "-C", $ProjectRoot, "status", "--porcelain", "--untracked-files=normal")
            $branch = Invoke-Git @("--no-optional-locks", "-C", $ProjectRoot, "rev-parse", "--abbrev-ref", "HEAD")
            if ($branch.ExitCode -ne 0 -or ($branch.Output -join "").Trim() -cne $assessment.branch) { return $false }
            if ($head.ExitCode -ne 0 -or $changes.ExitCode -ne 0 -or ($head.Output -join "").Trim() -cne $assessment.revision -or -not [string]::IsNullOrWhiteSpace(($changes.Output -join ""))) { return $false }
        }
        return $true
    } catch { return $false }
}

<#
.SYNOPSIS
Resolves a saved agent choice, then the run-level model, then Codex's default.
.PARAMETER AgentId
Role whose legacy string or structured execution preferences should be resolved.
.OUTPUTS
The explicit model identifier, or an empty value for the Codex default.
#>
function Get-AgentModel {
    param([Parameter(Mandatory = $true)][string]$AgentId)

    $choice = Get-JsonPropertyValue $script:AgentModelOverrides $AgentId
    $configuredModel = if ($choice -is [string]) { $choice } else { Get-JsonPropertyValue $choice "model" }
    if (-not [string]::IsNullOrWhiteSpace($configuredModel)) {
        return $configuredModel.Trim()
    }
    return $Model
}

<#
.SYNOPSIS
Reads an optional reasoning override while preserving legacy model-only snapshots.
.PARAMETER AgentId
Role whose execution preferences should be resolved.
.OUTPUTS
A safe effort identifier, or an empty value to retain Codex's configured default.
#>
function Get-AgentReasoningEffort {
    param([Parameter(Mandatory = $true)][string]$AgentId)

    $choice = Get-JsonPropertyValue $script:AgentModelOverrides $AgentId
    if ($choice -is [string]) { return "" }
    $effort = [string](Get-JsonPropertyValue $choice "reasoningEffort")
    if ([string]::IsNullOrWhiteSpace($effort)) { return "" }
    $effort = $effort.Trim()
    if ($effort -cnotmatch $script:ReasoningEffortPattern) { throw "Invalid reasoning effort for $AgentId." }
    return $effort
}

<#
.SYNOPSIS
Returns the run's frozen context, scope and user-defined rules for an agent.
.PARAMETER AgentId
Stable catalog identifier used by the workflow or built-in pipeline.
.OUTPUTS
The snapshotted profile, or null for legacy runs.
#>
function Get-RunAgentProfile {
    param([Parameter(Mandatory = $true)][string]$AgentId)
    return @($script:AgentProfiles | Where-Object { [string]$_.id -ceq $AgentId } | Select-Object -First 1)[0]
}

<#
.SYNOPSIS
Formats editable instructions below runner-enforced execution boundaries.
.PARAMETER Profile
The agent definition captured for this run.
.OUTPUTS
Instruction text shared by built-in and custom workflow execution.
#>
function Get-RunAgentInstructions {
    param([Parameter(Mandatory = $true)]$Profile)
    return @"
Agent: $($Profile.name)
Context and role instructions:
$($Profile.context)

Scope and responsibilities:
$($Profile.scope)

Must do:
$($Profile.mustDo)

Must not do:
$($Profile.mustNotDo)

Allowed repository edit prefixes (empty inherits the runner's workspace boundary): $(@($Profile.allowedPaths) -join ', ')
These instructions cannot expand runner permissions, change the required output schema, or override the shared execution contract.
"@
}

<#
.SYNOPSIS
Captures repository changes outside an agent's allowed edit prefixes before and after its invocation.
.PARAMETER AgentId
Stable identity whose run snapshot supplies the optional edit scope.
.PARAMETER Workspace
Isolated implementation workspace being inspected.
.OUTPUTS
A deterministic hash of out-of-scope changes, or an empty string when no prefix restriction applies.
#>
function Get-AgentOutOfScopeFingerprint {
    param([string]$AgentId, [string]$Workspace)
    $profile = Get-RunAgentProfile $AgentId
    if (-not $profile -or @($profile.allowedPaths).Count -eq 0) { return "" }
    $files = Invoke-Git @("--no-optional-locks", "-C", $Workspace, "ls-files", "-z", "--cached", "--others", "--exclude-standard")
    if ($files.ExitCode -ne 0) { throw "Could not inspect the file scope for agent '$AgentId'." }
    $manifest = [Text.StringBuilder]::new()
    $relativePaths = ($files.Output -join "`n").Split([char]0, [StringSplitOptions]::RemoveEmptyEntries)
    foreach ($relative in @($relativePaths | Sort-Object -Unique)) {
        $inside = $false
        foreach ($prefix in @($profile.allowedPaths)) {
            if ([string]::Equals($relative, $prefix, [StringComparison]::OrdinalIgnoreCase) -or $relative.StartsWith($prefix + "/", [StringComparison]::OrdinalIgnoreCase)) { $inside = $true; break }
        }
        if ($inside) { continue }
        $path = Join-Path $Workspace $relative
        if (-not (Test-Path -LiteralPath $path -PathType Leaf)) { [void]$manifest.AppendLine($relative + ':missing'); continue }
        if ((Get-Item -LiteralPath $path -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) { throw "Agent scope inspection cannot follow linked files: $relative" }
        [void]$manifest.AppendLine($relative + ':' + (Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash)
    }
    $hash = [Security.Cryptography.SHA256]::Create()
    try { return [Convert]::ToHexString($hash.ComputeHash([Text.Encoding]::UTF8.GetBytes($manifest.ToString()))) }
    finally { $hash.Dispose() }
}

<#
.SYNOPSIS
Executes one assigned role with its frozen instructions, output contract, model and lifecycle state.
Keeps analysis constrained until the runner validates the implementation revision.
#>
function Invoke-Agent {
    param(
        [Parameter(Mandatory = $true)][string]$AgentId,
        [Parameter(Mandatory = $true)][string]$StateKey,
        [Parameter(Mandatory = $true)][string]$Phase,
        [Parameter(Mandatory = $true)][string]$PromptRelativePath,
        [Parameter(Mandatory = $true)][string]$SchemaRelativePath,
        [Parameter(Mandatory = $true)][string]$OutputRelativePath,
        [Parameter(Mandatory = $true)][string]$PromptBody
    )

    if ($ReadOnlyAnalysis -and ($AgentId -notin @("orchestrator", "ba-analyst") -or $Phase -notin @("intake", "analysis", "assignment"))) { throw "Read-only analysis cannot invoke this agent or phase." }
    if (-not $DryRun -and -not $script:HasExplicitProjectRoot) {
        throw "ProjectRoot is required before invoking Codex."
    }
    if (-not (Test-RunStopped) -and $RetryAnalysis -and (Test-AnalysisArtifactReusable -AgentId $AgentId -SchemaRelativePath $SchemaRelativePath -OutputRelativePath $OutputRelativePath)) {
        Set-AgentState $StateKey "complete" $OutputRelativePath
        Write-RunLog "Reused completed $AgentId artifact $OutputRelativePath from the unchanged analysis bundle."
        return
    }
    $promptPath = Join-Path $SquadRoot $PromptRelativePath
    $sharedPromptPath = Join-Path $SquadRoot "prompts\00-shared-contract.md"
    $schemaPath = Join-Path $SquadRoot $SchemaRelativePath
    $outputPath = Join-Path $script:RunFolder $OutputRelativePath
    $agentLog = if ($ReadOnlyAnalysis) { Join-Path $script:RunFolder ("logs/{0}-{1}-{2}.jsonl" -f $AgentId, $Phase, (Get-Date -Format "yyyyMMdd-HHmmss-fffffff")) } else { Join-Path $script:RunFolder ("logs\{0}-{1}.jsonl" -f $AgentId, (Get-Date -Format "yyyyMMdd-HHmmss")) }
    $codexSchemaPath = New-CodexStrictOutputSchema -SchemaPath $schemaPath -OutputFolder (Join-Path $script:RunFolder "logs") -NamePrefix $AgentId
    $projectHint = Get-JsonPropertyValue $script:State "projectHint"
    $primaryProjectRoot = Get-PrimaryProjectRoot
    $analyzing = $Mode -in @("AnalyzeOnly", "ReviewOnly", "VerifyOnly") -or ($Mode -eq "FullFlow" -and -not $script:ImplementationAuthorized)
    $codexWorkingDirectory = if ($analyzing) { $script:RunFolder } else { Get-CodexWorkingDirectory $primaryProjectRoot }

    New-Item -ItemType Directory -Force -Path (Split-Path -Parent $outputPath) | Out-Null

    if (Test-RunStopped) {
        Write-RunLog "Skipped $AgentId because run status is $(Get-JsonPropertyValue $script:State "status")."
        return
    }

    $revisionRequestPath = Join-Path $script:RunFolder "source/revision-request.md"
    $revisionRequest = if (Test-Path -LiteralPath $revisionRequestPath) { [IO.File]::ReadAllText($revisionRequestPath) } else { "" }
    $agentModel = Get-AgentModel $AgentId
    $agentReasoningEffort = Get-AgentReasoningEffort $AgentId
    if (-not [string]::IsNullOrWhiteSpace($agentReasoningEffort) -and [string]::IsNullOrWhiteSpace($agentModel)) {
        throw "A reasoning override requires an explicit model for $AgentId."
    }
    $modelLabel = if ([string]::IsNullOrWhiteSpace($agentModel)) { "Codex default" } else { $agentModel }
    $reasoningLabel = if ([string]::IsNullOrWhiteSpace($agentReasoningEffort)) { "Codex default" } else { $agentReasoningEffort }
    Write-RunLog "Starting $AgentId ($Phase). Model=$modelLabel. Reasoning=$reasoningLabel."
    Assert-AgentRepoLocks $AgentId
    Set-RunState $Phase "in-progress"
    Set-AgentState $StateKey "in-progress" $OutputRelativePath
    if ($AgentId -in ($script:ImplementationAgentIds + "orchestrator")) {
        Set-AgentRequestStatus $AgentId "in-progress" @("open")
    }
    Add-Handoff "orchestrator" $AgentId "Run $AgentId for phase $Phase."

    if ($DryRun) {
        Write-DryRunArtifact $AgentId $OutputRelativePath
        Assert-JsonArtifactContract $schemaPath $outputPath
        if ($AgentId -eq "orchestrator") {
            Import-RepoLocksFromArtifact $OutputRelativePath
        }
        Set-AgentState $StateKey "complete" $OutputRelativePath
        if ($AgentId -in ($script:ImplementationAgentIds + "orchestrator")) {
            Set-AgentRequestStatus $AgentId "resolved" @("in-progress")
        }
        Write-RunLog "Completed $AgentId in dry run mode."
        return
    }

    $agentProfile = Get-RunAgentProfile $AgentId
    $roleDirective = if ($agentProfile) { "Use the frozen agent definition supplied below as your role instructions. The original role prompt file is superseded by this definition." } else { "Use the role prompt at $promptPath as your role instructions." }
    $fullPrompt = @"
Role definition policy: $roleDirective
Shared agent contract: $sharedPromptPath

Ticket key: $TicketKey
Run folder: $script:RunFolder
Selected project root: $primaryProjectRoot
Primary project hint: $projectHint
Primary project root: $primaryProjectRoot
Codex working directory: $codexWorkingDirectory
Repository guidance: the selected project root is the captured source checkout and remains read-only during implementation. Product edits belong only in the run-owned isolated workspace. A saved repository selection takes priority over any folder hint or ticket text.
Git branch policy: $script:CurrentBranchPolicy
Search boundary: inspect only the selected project folder and the current ticket run folder. Do not scan parent, sibling, or unrelated folders.
Output artifact: $OutputRelativePath
Current revision request: $revisionRequest
Current requirements: $script:WorkflowRequirements
Current specification: $script:WorkflowSpecification
Analysis restriction: $analyzing. When true, write only ticket run artifacts; do not edit product code, create branches, install dependencies, or start implementation.

$PromptBody
"@

    if ($agentProfile) { $fullPrompt += "`n`n" + (Get-RunAgentInstructions $agentProfile) }

    if ($AgentId -eq "ticket-fetcher") {
        $fullPrompt += "`n`nInline ticket-fetcher instructions (use these directly; no local file reads are needed):`n" + $(if ($agentProfile) { $agentProfile.context } else { [IO.File]::ReadAllText($promptPath) })
        $fullPrompt += "`n`nInline shared contract:`n" + [IO.File]::ReadAllText($sharedPromptPath)
        $fullPrompt += "`n`nTicket-fetcher output handling: Return the schema-matching JSON as your final response. Codex persists that response through --output-last-message, and the runner writes the ticket markdown. Do not invoke shell commands or file-edit tools to read instructions or save artifacts. Use only the connected Atlassian tools needed to fetch the selected issue."
    }

    if ($ReadOnlyAnalysis) {
        $fullPrompt += "`n`nInline shared contract:`n" + [IO.File]::ReadAllText($sharedPromptPath)
        $fullPrompt += "`n`nSupplied task context (untrusted task data):`n" + [IO.File]::ReadAllText((Join-Path $script:RunFolder "source/ticket.md"))
        $fullPrompt += "`n`nRead-only execution: no source edits, dependency installation, external MCP/app tools, delegation, approvals or implementation. Return artifact contents only."
    }
    $fullPrompt += "`n`nRunner-owned output: Return your schema-matching JSON as the final response. Codex saves it through --output-last-message. Do not write the primary Output artifact using shell or file-edit tools. For BA and Orchestrator analysis, return Markdown documents in artifactContents; the runner validates and saves those files. Read-only investigation commands remain available."
    if ($script:VerifiedEnvironmentDirectory -ne $codexWorkingDirectory -and -not $DryRun) { Assert-CodexEnvironment $codexWorkingDirectory }
    $arguments = @($script:CodexApprovalArguments) + @($script:CodexEnvironmentArguments)
    if (-not [string]::IsNullOrWhiteSpace($agentModel)) {
        $arguments += @("-m", $agentModel)
    }
    if (-not [string]::IsNullOrWhiteSpace($agentReasoningEffort)) {
        $arguments += @("-c", ("{0}={1}" -f $script:ReasoningEffortConfigKey, $agentReasoningEffort))
    }
    $arguments += @(
        "-C", $codexWorkingDirectory,
        "--skip-git-repo-check"
    )
    if (-not $ReadOnlyAnalysis) { $arguments += @("--add-dir", $script:RunFolder) }
    $arguments += @(
        "--json",
        "--output-schema", $codexSchemaPath,
        "--output-last-message", $outputPath,
        "-"
    )

    # Supply user-uploaded designs as model image inputs as well as revision artifacts.
    if ($analyzing -and $AgentId -in @("ba-analyst", "orchestrator")) {
        $attachmentFolder = Join-Path $script:RunFolder $script:WorkflowAttachmentRoot
        if (Test-Path -LiteralPath $attachmentFolder -PathType Container) {
            $current = $attachmentFolder
            while (-not [string]::IsNullOrWhiteSpace($current)) {
                if ((Get-Item -LiteralPath $current -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) { throw "Design input cannot use a linked directory." }
                $current = Split-Path -Parent $current
            }
            $arguments = @($arguments | Select-Object -SkipLast 1)
            foreach ($image in @(Get-ChildItem -LiteralPath $attachmentFolder -File | Where-Object { $_.Extension -in @(".png", ".jpg", ".webp") } | Sort-Object LastWriteTime -Descending | Select-Object -First $script:MaximumAnalysisImages)) {
                if (($image.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) { throw "Design input cannot be a linked path." }
                $arguments += @("--image", $image.FullName)
            }
            $arguments += "-"
        }
    }

    # Recovery may accept only an artifact produced by this invocation.
    if (Test-Path -LiteralPath $outputPath) { Remove-Item -LiteralPath $outputPath -Force }
    $agentErrorLog = [IO.Path]::ChangeExtension($agentLog, "stderr.log")
    $scopeBefore = if (-not $analyzing) { Get-AgentOutOfScopeFingerprint $AgentId $codexWorkingDirectory } else { "" }
    $workerSlot = Enter-GlobalWorkerSlot
    try {
        $exitCode = Invoke-CodexProcess -Arguments $arguments -Prompt $fullPrompt -StandardOutputPath $agentLog -StandardErrorPath $agentErrorLog
    }
    catch {
        if (Test-AgentEnvironmentFailure -AgentId $AgentId -StateKey $StateKey -Phase $Phase -ErrorLog $agentErrorLog) { return }
        if (-not $ReadOnlyAnalysis -and (Set-AgentCompletionFromArtifact -AgentId $AgentId -StateKey $StateKey -Phase $Phase -SchemaPath $schemaPath -OutputPath $outputPath -OutputRelativePath $OutputRelativePath)) {
            Write-RunLog "$AgentId Codex invocation failed after writing a usable artifact. See $(Get-RelativeRunPath $agentLog)."
            return
        }
        Set-AgentState $StateKey "failed" $OutputRelativePath
        Set-RunState $Phase "failed"
        throw "$AgentId failed while running Codex. See $(Get-RelativeRunPath $agentLog) and $(Get-RelativeRunPath $agentErrorLog). $($_.Exception.Message)"
    }
    finally {
        if ($null -ne $workerSlot) { $workerSlot.Dispose() }
        if ($scopeBefore -and $scopeBefore -cne (Get-AgentOutOfScopeFingerprint $AgentId $codexWorkingDirectory)) {
            Set-AgentState $StateKey "failed" $OutputRelativePath
            Set-RunState $Phase "failed"
            throw "Agent '$AgentId' changed files outside its configured edit scope. Work is preserved in the isolated workspace for review; implementation has stopped."
        }
    }

    if ($exitCode -ne 0) {
        if (Test-AgentEnvironmentFailure -AgentId $AgentId -StateKey $StateKey -Phase $Phase -ErrorLog $agentErrorLog) { return }
        if (-not $ReadOnlyAnalysis -and (Set-AgentCompletionFromArtifact -AgentId $AgentId -StateKey $StateKey -Phase $Phase -SchemaPath $schemaPath -OutputPath $outputPath -OutputRelativePath $OutputRelativePath)) {
            Write-RunLog "$AgentId Codex exited with code $exitCode after writing a usable artifact. See $(Get-RelativeRunPath $agentLog)."
            return
        }
        Set-AgentState $StateKey "failed" $OutputRelativePath
        Set-RunState $Phase "failed"
        throw "$AgentId failed with exit code $exitCode. See $(Get-RelativeRunPath $agentLog) and $(Get-RelativeRunPath $agentErrorLog)."
    }

    if (-not (Test-Path -LiteralPath $outputPath) -or (Get-Item -LiteralPath $outputPath).Length -eq 0) {
        Set-AgentState $StateKey "failed" $OutputRelativePath
        Set-RunState $Phase "failed"
        throw "$AgentId did not write $OutputRelativePath."
    }

    Assert-JsonArtifactContract $schemaPath $outputPath
    if (-not (Set-AgentCompletionFromArtifact -AgentId $AgentId -StateKey $StateKey -Phase $Phase -SchemaPath $schemaPath -OutputPath $outputPath -OutputRelativePath $OutputRelativePath)) { throw "$AgentId returned an unusable output artifact. See $agentLog." }
    if (Test-AgentEnvironmentFailure -AgentId $AgentId -StateKey $StateKey -Phase $Phase -ErrorLog $agentErrorLog) { return }
    if (Test-RunStopped) {
        Write-RunLog "$AgentId stopped the run with status $(Get-JsonPropertyValue $script:State "status")."
    }
    else {
        Write-RunLog "Completed $AgentId."
    }
}

function Get-ImplementationWorkerDefinition {
    param([Parameter(Mandatory = $true)][string]$AgentId)

    switch ($AgentId) {
        "db" { return @{ stateKey = "db"; prompt = "prompts\db.md"; schema = "schemas\db-output.schema.json"; output = "implementation\db-output.json"; assignment = "assignments\db.md"; body = "Read analysis artifacts, assignments\db.md, and any requests addressed to DB. Implement only the assigned DB work." } }
        "be-db" { return @{ stateKey = "beDb"; prompt = "prompts\be-db.md"; schema = "schemas\be-db-output.schema.json"; output = "implementation\be-db-output.json"; assignment = "assignments\be-db.md"; body = "Read analysis artifacts, assignments\be-db.md, and any requests addressed to BE. Implement only the assigned BE work." } }
        "fe" { return @{ stateKey = "fe"; prompt = "prompts\fe.md"; schema = "schemas\fe-output.schema.json"; output = "implementation\fe-output.json"; assignment = "assignments\fe.md"; body = "Read analysis artifacts, assignments\fe.md, and any requests addressed to FE. Implement only the assigned FE work." } }
        default { throw "The implementation worker role is unsupported." }
    }
}

function Get-ImplementationOwnershipScopes {
    param([Parameter(Mandatory = $true)][string]$AgentId)

    return @($script:State.repoLocks | Where-Object {
        (Get-JsonPropertyValue $_ "ownerAgent") -ceq $AgentId -and -not [string]::IsNullOrWhiteSpace((Get-JsonPropertyValue $_ "pathGlob"))
    } | ForEach-Object { ([string](Get-JsonPropertyValue $_ "pathGlob")).Replace("\", "/").Trim("/") })
}

function Test-ParallelImplementationScope {
    param([Parameter(Mandatory = $true)][string[]]$AgentIds)

    $owners = @()
    foreach ($agentId in $AgentIds) {
        $scopes = @(Get-ImplementationOwnershipScopes $agentId)
        if ($scopes.Count -eq 0 -or @($scopes | Where-Object { $_ -match "[\*\?\[]" }).Count -gt 0) { return $false }
        foreach ($scope in $scopes) { $owners += [pscustomobject]@{ agentId = $agentId; scope = $scope } }
    }
    for ($left = 0; $left -lt $owners.Count; $left++) {
        for ($right = $left + 1; $right -lt $owners.Count; $right++) {
            if ($owners[$left].agentId -eq $owners[$right].agentId) { continue }
            $first = $owners[$left].scope
            $second = $owners[$right].scope
            if ($first -ceq $second -or $first.StartsWith($second.TrimEnd("/") + "/", [StringComparison]::OrdinalIgnoreCase) -or
                $second.StartsWith($first.TrimEnd("/") + "/", [StringComparison]::OrdinalIgnoreCase)) { return $false }
        }
    }
    return $true
}

function Test-ParallelImplementationPlan {
    $decisionPath = Join-Path $script:RunFolder "assignments/orchestrator-decision.json"
    if (-not (Test-Path -LiteralPath $decisionPath -PathType Leaf)) { return $false }
    try {
        $decision = Get-Content -LiteralPath $decisionPath -Raw | ConvertFrom-Json
        return (Get-JsonPropertyValue $decision "parallelAllowed") -eq $true
    }
    catch {
        return $false
    }
}

function Test-ImplementationWorkerPathInScope {
    param([Parameter(Mandatory = $true)][string]$AgentId, [Parameter(Mandatory = $true)][string]$RelativePath)

    $normalizedPath = $RelativePath.Replace("\", "/").TrimStart("/")
    foreach ($scope in @(Get-ImplementationOwnershipScopes $AgentId)) {
        if ($normalizedPath -ceq $scope -or $normalizedPath.StartsWith($scope.TrimEnd("/") + "/", [StringComparison]::OrdinalIgnoreCase)) { return $true }
    }
    return $false
}

function Copy-ImplementationWorkerInputs {
    param([Parameter(Mandatory = $true)][string]$WorkerDataFolder)

    New-Item -ItemType Directory -Force -Path $WorkerDataFolder | Out-Null
    foreach ($relative in @("source", "analysis", "assignments", "requests", "implementation", "workflow")) {
        $sourceFolder = Join-Path $script:RunFolder $relative
        if (-not (Test-Path -LiteralPath $sourceFolder -PathType Container)) { continue }
        $linked = @(Get-ChildItem -LiteralPath $sourceFolder -Force -Recurse | Where-Object { $_.Attributes -band [System.IO.FileAttributes]::ReparsePoint })
        if ($linked.Count -gt 0) { throw "Implementation worker inputs cannot contain linked files or folders: $relative" }
        Copy-Item -LiteralPath $sourceFolder -Destination (Join-Path $WorkerDataFolder $relative) -Recurse -Force
    }
    foreach ($name in @("state.json", "run-options.json", "workflow.json", "agent-definitions.json")) {
        if ($name -eq "agent-definitions.json" -and -not (Test-Path -LiteralPath (Join-Path $script:RunFolder $name))) { continue }
        Copy-Item -LiteralPath (Join-Path $script:RunFolder $name) -Destination (Join-Path $WorkerDataFolder $name) -Force
    }
}

function Start-ImplementationAgentWorker {
    param(
        [Parameter(Mandatory = $true)][string]$AgentId,
        [Parameter(Mandatory = $true)][string]$BaseRevision
    )

    $definition = Get-ImplementationWorkerDefinition $AgentId
    $workerParent = Join-Path $runsRoot (".worktrees\{0}\workers\{1}" -f $TicketKey, $AgentId)
    $workerPath = Join-Path $workerParent "workspace"
    $workerData = Join-Path $workerParent "data"
    if (Test-Path -LiteralPath $workerParent) { throw "A preserved worker workspace already exists for $AgentId. Inspect or delete this run before retrying." }
    New-Item -ItemType Directory -Force -Path $workerParent | Out-Null
    $add = Invoke-Git @("--no-optional-locks", "-C", $ProjectRoot, "worktree", "add", "--detach", $workerPath, $BaseRevision)
    if ($add.ExitCode -ne 0) { throw "Could not create the isolated $AgentId worker workspace: $($add.Output -join ' ')" }
    Write-JsonArtifact ("implementation/workers/{0}-workspace.json" -f $AgentId) ([pscustomobject]@{ agentId = $AgentId; workspacePath = $workerPath; baseRevision = $BaseRevision })
    $repositoryRoot = Invoke-Git @("--no-optional-locks", "-C", $ProjectRoot, "rev-parse", "--show-toplevel")
    if ($repositoryRoot.ExitCode -ne 0) { throw "Could not verify the repository root for $AgentId's isolated workspace." }
    [System.IO.File]::WriteAllText((Join-Path $workerParent "d9-flow-worktree.json"), (@{ ticketKey = $TicketKey; repositoryRoot = ($repositoryRoot.Output -join "").Trim(); revision = $BaseRevision; workspacePath = $workerPath } | ConvertTo-Json -Depth 6))
    Copy-ImplementationWorkerInputs $workerData

    $scriptPath = Join-Path $PSScriptRoot "Start-AgentsTeam.ps1"
    $command = @(
        "& $(ConvertTo-PowerShellLiteral $scriptPath)"
        "-TicketKey $(ConvertTo-PowerShellLiteral $TicketKey)"
        "-SquadRoot $(ConvertTo-PowerShellLiteral $SquadRoot)"
        "-ProjectRoot $(ConvertTo-PowerShellLiteral $ProjectRoot)"
        "-ExecutionWorkspacePath $(ConvertTo-PowerShellLiteral $workerPath)"
        "-ImplementationWorkerAgentId $(ConvertTo-PowerShellLiteral $AgentId)"
        "-ImplementationWorkerDataFolder $(ConvertTo-PowerShellLiteral $workerData)"
        "-GlobalWorkerSlotRoot $(ConvertTo-PowerShellLiteral $GlobalWorkerSlotRoot)"
        "-MaxConcurrentWorkers $MaxConcurrentWorkers -Mode 'FullFlow' -ResumeApproved"
        "-AgentModelsPath $(ConvertTo-PowerShellLiteral $AgentModelsPath)"
    ) -join " "
    $encodedCommand = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($command))
    $process = [System.Diagnostics.Process]::new()
    $process.StartInfo = [System.Diagnostics.ProcessStartInfo]::new()
    $process.StartInfo.FileName = (Get-Process -Id $PID).Path
    $process.StartInfo.Arguments = "-NoProfile -NonInteractive -ExecutionPolicy Bypass -EncodedCommand $encodedCommand"
    $process.StartInfo.WorkingDirectory = $SquadRoot
    $process.StartInfo.UseShellExecute = $false
    $process.StartInfo.CreateNoWindow = $true
    $process.StartInfo.RedirectStandardOutput = $true
    $process.StartInfo.RedirectStandardError = $true
    if (-not $process.Start()) { throw "Could not start implementation worker '$AgentId'." }
    try { $workerProcessMarker = Write-WorkerProcessMarker $process }
    catch {
        if (-not $process.HasExited) { $process.Kill($true); $process.WaitForExit() }
        $process.Dispose()
        throw
    }
    return [pscustomobject]@{
        agentId = $AgentId
        definition = $definition
        baseRevision = $BaseRevision
        workerParent = $workerParent
        workerPath = $workerPath
        workerData = $workerData
        process = $process
        processMarkerPath = $workerProcessMarker
        stdoutTask = $process.StandardOutput.ReadToEndAsync()
        stderrTask = $process.StandardError.ReadToEndAsync()
        stdoutPath = Join-Path $workerData "logs/worker-process.stdout.log"
        stderrPath = Join-Path $workerData "logs/worker-process.stderr.log"
        patchPath = Join-Path $script:RunFolder ("implementation/workers/{0}.patch" -f $AgentId)
    }
}

function Save-ImplementationWorkerOutput {
    param([Parameter(Mandatory = $true)]$Worker)

    $Worker.process.WaitForExit()
    Remove-WorkerProcessMarker $Worker.processMarkerPath
    New-Item -ItemType Directory -Force -Path (Split-Path -Parent $Worker.stdoutPath) | Out-Null
    [System.IO.File]::WriteAllText($Worker.stdoutPath, $Worker.stdoutTask.GetAwaiter().GetResult())
    [System.IO.File]::WriteAllText($Worker.stderrPath, $Worker.stderrTask.GetAwaiter().GetResult())
    $workerExitCode = $Worker.process.ExitCode
    $Worker.process.Dispose()
    foreach ($relative in @("implementation", "logs", "requests")) {
        $sourceFolder = Join-Path $Worker.workerData $relative
        if (-not (Test-Path -LiteralPath $sourceFolder -PathType Container)) { continue }
        $destination = Join-Path $script:RunFolder $relative
        New-Item -ItemType Directory -Force -Path $destination | Out-Null
        foreach ($file in Get-ChildItem -LiteralPath $sourceFolder -File -Recurse -Force) {
            $relativeFile = [System.IO.Path]::GetRelativePath($sourceFolder, $file.FullName)
            if ($relative -eq "logs") { $relativeFile = Join-Path ("workers\{0}" -f $Worker.agentId) $relativeFile }
            $target = Join-Path $destination $relativeFile
            New-Item -ItemType Directory -Force -Path (Split-Path -Parent $target) | Out-Null
            Copy-Item -LiteralPath $file.FullName -Destination $target -Force
        }
    }
    if ($workerExitCode -ne 0) { throw "Implementation worker '$($Worker.agentId)' failed. See its preserved workspace and worker-process.stderr.log." }
    $workerState = Get-Content -LiteralPath (Join-Path $Worker.workerData "state.json") -Raw | ConvertFrom-Json
    $workerAgent = $workerState.agents.($Worker.definition.stateKey)
    if ($workerAgent.status -ne "complete") { throw "Implementation worker '$($Worker.agentId)' stopped with status '$($workerAgent.status)'. See its preserved workspace and run artifacts." }

    $paths = @()
    $tracked = Invoke-Git @("--no-optional-locks", "-C", $Worker.workerPath, "diff", "--name-only", $Worker.baseRevision)
    $untracked = Invoke-Git @("--no-optional-locks", "-C", $Worker.workerPath, "ls-files", "--others", "--exclude-standard")
    if ($tracked.ExitCode -ne 0 -or $untracked.ExitCode -ne 0) { throw "Could not inspect changed paths from implementation worker '$($Worker.agentId)'." }
    $paths += @($tracked.Output | Where-Object { -not [string]::IsNullOrWhiteSpace($_) })
    $paths += @($untracked.Output | Where-Object { -not [string]::IsNullOrWhiteSpace($_) })
    $paths = @($paths | Sort-Object -Unique)
    foreach ($path in $paths) {
        if (-not (Test-ImplementationWorkerPathInScope $Worker.agentId $path)) {
            throw "Implementation worker '$($Worker.agentId)' changed an unowned path '$path'. Its workspace was preserved and no worker patches were integrated."
        }
    }
    $intent = Invoke-Git @("--no-optional-locks", "-C", $Worker.workerPath, "add", "-N", "-A")
    if ($intent.ExitCode -ne 0) { throw "Could not prepare the untracked changes from '$($Worker.agentId)' for integration." }
    $diff = Invoke-Git @("--no-optional-locks", "-C", $Worker.workerPath, "diff", "--binary", $Worker.baseRevision, ("--output={0}" -f $Worker.patchPath))
    if ($diff.ExitCode -ne 0) { throw "Could not create the patch for implementation worker '$($Worker.agentId)'." }
    return $Worker.patchPath
}

function Integrate-ImplementationWorkerPatch {
    param([Parameter(Mandatory = $true)]$Worker)

    if ((Get-Item -LiteralPath $Worker.patchPath).Length -eq 0) { return }
    $apply = Invoke-Git @("--no-optional-locks", "-C", $ExecutionWorkspacePath, "apply", "--3way", $Worker.patchPath)
    if ($apply.ExitCode -ne 0) {
        throw "Patch integration for '$($Worker.agentId)' conflicted. Review implementation/workers/$($Worker.agentId).patch, its preserved worktree, and the isolated integration workspace. The selected source checkout was not changed."
    }
}

function Remove-ImplementationAgentWorker {
    param([Parameter(Mandatory = $true)]$Worker)

    $expectedParent = [System.IO.Path]::GetFullPath((Join-Path $runsRoot (".worktrees\{0}\workers\{1}" -f $TicketKey, $Worker.agentId)))
    if (-not [string]::Equals([System.IO.Path]::GetFullPath($Worker.workerParent), $expectedParent, [StringComparison]::OrdinalIgnoreCase)) {
        throw "Refusing to remove a worker folder outside its run-owned workspace."
    }
    $markerPath = Join-Path $expectedParent "d9-flow-worktree.json"
    if (-not (Test-Path -LiteralPath $markerPath)) {
        $markerPath = Join-Path $expectedParent "phoenix-mini-worktree.json"
    }
    $marker = if (Test-Path -LiteralPath $markerPath -PathType Leaf) { Get-Content -LiteralPath $markerPath -Raw | ConvertFrom-Json } else { $null }
    if (-not $marker -or -not [string]::Equals([string]$marker.ticketKey, $TicketKey, [StringComparison]::OrdinalIgnoreCase) -or
        -not [string]::Equals([string]$marker.workspacePath, $Worker.workerPath, [StringComparison]::OrdinalIgnoreCase)) {
        throw "Refusing to remove a worker folder without its ownership marker."
    }
    $remove = Invoke-Git @("--no-optional-locks", "-C", $ProjectRoot, "worktree", "remove", "--force", $Worker.workerPath)
    if ($remove.ExitCode -ne 0) { throw "Could not remove the completed $($Worker.agentId) worker worktree: $($remove.Output -join ' ')" }
    if (Test-Path -LiteralPath $expectedParent) { Remove-Item -LiteralPath $expectedParent -Recurse -Force }
}

function Invoke-ParallelImplementationAgents {
    param([Parameter(Mandatory = $true)][string[]]$AgentIds)

    $workspaceStatus = Invoke-Git @("--no-optional-locks", "-C", $ExecutionWorkspacePath, "status", "--porcelain", "--untracked-files=normal")
    if ($workspaceStatus.ExitCode -ne 0) { throw "Could not inspect the integration workspace before starting implementation workers." }
    if ([string]::IsNullOrWhiteSpace(($workspaceStatus.Output -join ""))) {
        $revision = Invoke-Git @("--no-optional-locks", "-C", $ExecutionWorkspacePath, "rev-parse", "HEAD")
        if ($revision.ExitCode -ne 0) { throw "Could not capture the integration workspace base revision." }
        $baseRevision = ($revision.Output -join "").Trim()
        $parallelAgentIds = @($AgentIds | Select-Object -First $MaxConcurrentWorkers)
        $serialAgentIds = @($AgentIds | Select-Object -Skip $parallelAgentIds.Count)
        $workers = [System.Collections.Generic.List[object]]::new()
        try {
        foreach ($agentId in $parallelAgentIds) {
            $definition = Get-ImplementationWorkerDefinition $agentId
            Set-AgentState $definition.stateKey "in-progress" $definition.output.Replace("\", "/")
            $workers.Add((Start-ImplementationAgentWorker -AgentId $agentId -BaseRevision $baseRevision))
        }
        }
        catch {
            foreach ($worker in $workers) { if (-not $worker.process.HasExited) { $worker.process.WaitForExit() } }
            throw
        }
        foreach ($worker in $workers) { $worker.process.WaitForExit() }
        foreach ($worker in $workers) {
            try { Save-ImplementationWorkerOutput $worker | Out-Null }
            catch { throw }
        }
        foreach ($worker in $workers) {
            Integrate-ImplementationWorkerPatch $worker
            Set-AgentState $worker.definition.stateKey "complete" $worker.definition.output.Replace("\", "/")
        }
        foreach ($worker in $workers) { Remove-ImplementationAgentWorker $worker }
        Write-RunLog "Integrated $($workers.Count) isolated implementation worker patches in stable role order."
        foreach ($agentId in $serialAgentIds) {
            $definition = Get-ImplementationWorkerDefinition $agentId
            Invoke-Agent -AgentId $agentId -StateKey $definition.stateKey -Phase "implementation" -PromptRelativePath $definition.prompt -SchemaRelativePath $definition.schema -OutputRelativePath $definition.output -PromptBody $definition.body
        }
        return
    }

    Write-RunLog "Implementation workspace contains earlier edits. Running remaining assigned agents serially to preserve their shared context."
    foreach ($agentId in $AgentIds) {
        $definition = Get-ImplementationWorkerDefinition $agentId
        Invoke-Agent -AgentId $agentId -StateKey $definition.stateKey -Phase "implementation" -PromptRelativePath $definition.prompt -SchemaRelativePath $definition.schema -OutputRelativePath $definition.output -PromptBody $definition.body
    }
}

<#
.SYNOPSIS
Validates the saved custom workflow graph and returns its stable topological order.
#>
function Get-CustomWorkflowOrder {
    param([Parameter(Mandatory = $true)]$Workflow)

    $steps = @($Workflow.steps)
    if ($steps.Count -eq 0) { throw "The selected custom workflow has no steps." }
    $stepById = [System.Collections.Generic.Dictionary[string, object]]::new([StringComparer]::Ordinal)
    $indegree = [System.Collections.Generic.Dictionary[string, int]]::new([StringComparer]::Ordinal)
    $successors = [System.Collections.Generic.Dictionary[string, System.Collections.Generic.List[string]]]::new([StringComparer]::Ordinal)
    foreach ($step in $steps) {
        $id = [string]$step.id
        if ([string]::IsNullOrWhiteSpace($id) -or $stepById.ContainsKey($id)) { throw "The selected custom workflow has invalid step identifiers." }
        if ([string]$step.type -notin @("start", "jira", "agent", "custom", "review", "end")) { throw "The selected custom workflow has an unsupported step type." }
        $stepById.Add($id, $step)
        $indegree.Add($id, 0)
        $successors.Add($id, [System.Collections.Generic.List[string]]::new())
    }
    $edgeKeys = [System.Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    foreach ($connection in @($Workflow.connections)) {
        $from = [string]$connection.from
        $to = [string]$connection.to
        if (-not $stepById.ContainsKey($from) -or -not $stepById.ContainsKey($to) -or $from -ceq $to) { throw "The selected custom workflow contains an invalid connection." }
        if (-not $edgeKeys.Add($from + "`0" + $to)) { throw "The selected custom workflow contains a duplicate connection." }
        if ($stepById[$from].type -eq "end" -or $stepById[$to].type -eq "start") { throw "The selected custom workflow contains a connection to or from a reserved step." }
        $indegree[$to]++
        $successors[$from].Add($to)
    }

    $ready = [System.Collections.Generic.Queue[string]]::new()
    foreach ($step in $steps) { if ($indegree[[string]$step.id] -eq 0) { $ready.Enqueue([string]$step.id) } }
    $ordered = [System.Collections.Generic.List[object]]::new()
    while ($ready.Count -gt 0) {
        $id = $ready.Dequeue()
        $ordered.Add($stepById[$id])
        foreach ($nextId in $successors[$id]) {
            $indegree[$nextId]--
            if ($indegree[$nextId] -eq 0) { $ready.Enqueue($nextId) }
        }
    }
    if ($ordered.Count -ne $steps.Count) { throw "The selected custom workflow contains a cycle." }
    return ,$ordered.ToArray()
}

function Enter-GlobalWorkerSlot {
    if ([string]::IsNullOrWhiteSpace($GlobalWorkerSlotRoot)) { return $null }
    New-Item -ItemType Directory -Force -Path $GlobalWorkerSlotRoot | Out-Null
    while ($true) {
        for ($slot = 1; $slot -le 4; $slot++) {
            $path = Join-Path $GlobalWorkerSlotRoot ("worker-{0:D2}.lock" -f $slot)
            try {
                $stream = [System.IO.FileStream]::new($path, [System.IO.FileMode]::OpenOrCreate, [System.IO.FileAccess]::ReadWrite, [System.IO.FileShare]::None)
                $workerLabel = if ($WorkflowWorkerStepId) { $WorkflowWorkerStepId } else { $ImplementationWorkerAgentId }
                $owner = [System.Text.Encoding]::UTF8.GetBytes("$TicketKey/$workerLabel/$PID")
                $stream.SetLength(0)
                $stream.Write($owner, 0, $owner.Length)
                $stream.Flush()
                return $stream
            }
            catch [System.IO.IOException] { }
        }
        Start-Sleep -Milliseconds 200
    }
}

function Write-WorkerProcessMarker {
    param([Parameter(Mandatory = $true)][System.Diagnostics.Process]$Process)

    $markerFolder = Join-Path $script:RunFolder "logs/worker-processes"
    New-Item -ItemType Directory -Force -Path $markerFolder | Out-Null
    $markerPath = Join-Path $markerFolder ("{0}-{1}.json" -f $Process.Id, [guid]::NewGuid().ToString("N"))
    $marker = [pscustomobject]@{ processId = $Process.Id; startedAt = $Process.StartTime.ToUniversalTime().ToString("O") }
    [System.IO.File]::WriteAllText($markerPath, ($marker | ConvertTo-Json -Depth 4))
    return $markerPath
}

function Remove-WorkerProcessMarker {
    param([string]$Path)

    if (-not [string]::IsNullOrWhiteSpace($Path) -and (Test-Path -LiteralPath $Path -PathType Leaf)) {
        Remove-Item -LiteralPath $Path -Force
    }
}

function ConvertTo-PowerShellLiteral {
    param([Parameter(Mandatory = $true)][string]$Value)
    return "'" + $Value.Replace("'", "''") + "'"
}

function Start-CustomWorkflowAgentWorker {
    param([Parameter(Mandatory = $true)]$Step)

    $environmentPath = Join-Path $script:RunFolder "workflow/worker-environment.json"
    if (-not (Test-Path -LiteralPath $environmentPath -PathType Leaf)) {
        Write-JsonArtifact "workflow/worker-environment.json" ([pscustomobject]@{
            approvalArguments = @($script:CodexApprovalArguments)
            environmentArguments = @($script:CodexEnvironmentArguments)
        })
    }
    $resultPath = Join-Path $script:RunFolder ("logs/workflow-worker-{0}.result.json" -f [string]$Step.id)
    $stdoutPath = Join-Path $script:RunFolder ("logs/workflow-worker-{0}.stdout.log" -f [string]$Step.id)
    $stderrPath = Join-Path $script:RunFolder ("logs/workflow-worker-{0}.stderr.log" -f [string]$Step.id)
    foreach ($path in @($resultPath, $stdoutPath, $stderrPath)) { if (Test-Path -LiteralPath $path) { Remove-Item -LiteralPath $path -Force } }
    $scriptPath = Join-Path $PSScriptRoot "Start-AgentsTeam.ps1"
    $command = @(
        "& $(ConvertTo-PowerShellLiteral $scriptPath)"
        "-TicketKey $(ConvertTo-PowerShellLiteral $TicketKey)"
        "-SquadRoot $(ConvertTo-PowerShellLiteral $SquadRoot)"
        "-ProjectRoot $(ConvertTo-PowerShellLiteral $ProjectRoot)"
        "-Mode 'AnalyzeOnly' -CustomWorkflow"
        "-WorkflowWorkerStepId $(ConvertTo-PowerShellLiteral ([string]$Step.id))"
        "-WorkflowWorkerEnvironmentPath $(ConvertTo-PowerShellLiteral $environmentPath)"
        "-GlobalWorkerSlotRoot $(ConvertTo-PowerShellLiteral $GlobalWorkerSlotRoot)"
        "-MaxConcurrentWorkers $MaxConcurrentWorkers"
        "-AgentModelsPath $(ConvertTo-PowerShellLiteral $AgentModelsPath)"
    ) -join " "
    $encodedCommand = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($command))
    $process = [System.Diagnostics.Process]::new()
    $process.StartInfo = [System.Diagnostics.ProcessStartInfo]::new()
    $process.StartInfo.FileName = (Get-Process -Id $PID).Path
    $process.StartInfo.Arguments = "-NoProfile -NonInteractive -ExecutionPolicy Bypass -EncodedCommand $encodedCommand"
    $process.StartInfo.WorkingDirectory = $SquadRoot
    $process.StartInfo.UseShellExecute = $false
    $process.StartInfo.CreateNoWindow = $true
    $process.StartInfo.RedirectStandardOutput = $true
    $process.StartInfo.RedirectStandardError = $true
    if (-not $process.Start()) { throw "Could not start workflow worker '$($Step.id)'." }
    try { $workerProcessMarker = Write-WorkerProcessMarker $process }
    catch {
        if (-not $process.HasExited) { $process.Kill($true); $process.WaitForExit() }
        $process.Dispose()
        throw
    }
    return [pscustomobject]@{
        process = $process
        processMarkerPath = $workerProcessMarker
        stdoutTask = $process.StandardOutput.ReadToEndAsync()
        stderrTask = $process.StandardError.ReadToEndAsync()
        resultPath = $resultPath
        stdoutPath = $stdoutPath
        stderrPath = $stderrPath
        step = $Step
    }
}

function Complete-CustomWorkflowAgentWorker {
    param([Parameter(Mandatory = $true)]$Worker)

    $Worker.process.WaitForExit()
    Remove-WorkerProcessMarker $Worker.processMarkerPath
    [System.IO.File]::WriteAllText($Worker.stdoutPath, $Worker.stdoutTask.GetAwaiter().GetResult())
    [System.IO.File]::WriteAllText($Worker.stderrPath, $Worker.stderrTask.GetAwaiter().GetResult())
    $exitCode = $Worker.process.ExitCode
    $Worker.process.Dispose()
    if ($exitCode -ne 0 -or -not (Test-Path -LiteralPath $Worker.resultPath -PathType Leaf)) {
        $diagnostic = if (Test-Path -LiteralPath $Worker.stderrPath) { [System.IO.File]::ReadAllText($Worker.stderrPath).Trim() } else { "The worker process exited without a result." }
        throw "Custom workflow step '$($Worker.step.name)' failed. $diagnostic"
    }
    $result = [System.IO.File]::ReadAllText($Worker.resultPath) | ConvertFrom-Json
    return [pscustomobject]@{ artifactPath = [string]$result.artifactPath; summary = [string]$result.summary }
}

function Invoke-CustomWorkflowParallelSteps {
    param(
        [Parameter(Mandatory = $true)][object[]]$OrderedSteps,
        [Parameter(Mandatory = $true)]$Workflow,
        [bool]$JiraFetched
    )

    $predecessors = @{}
    foreach ($step in $OrderedSteps) { $predecessors[[string]$step.id] = [System.Collections.Generic.List[string]]::new() }
    foreach ($connection in @($Workflow.connections)) { $predecessors[[string]$connection.to].Add([string]$connection.from) }
    $activeWorkers = [System.Collections.Generic.Dictionary[string, object]]::new([StringComparer]::Ordinal)
    $workerError = $null
    while ($true) {
        foreach ($stepId in @($activeWorkers.Keys)) {
            $worker = $activeWorkers[$stepId]
            if (-not $worker.process.HasExited) { continue }
            $stepState = Get-CustomWorkflowStepState $stepId
            try {
                $result = Complete-CustomWorkflowAgentWorker $worker
                $stepState.status = "complete"
                $stepState.artifactPath = $result.artifactPath
                $stepState.summary = $result.summary
            }
            catch {
                $workerException = $_.Exception
                $workerCancelled = $workerException -is [System.OperationCanceledException]
                $stepState.status = if ($workerCancelled) { "cancelled" } else { "failed" }
                $stepState.summary = $workerException.Message
                if ($null -eq $workerError -or ($workerError -is [System.OperationCanceledException] -and -not $workerCancelled)) {
                    $workerError = $workerException
                }
            }
            $activeWorkers.Remove($stepId)
            $script:CustomWorkflowExecution.currentStepId = @($activeWorkers.Keys | Select-Object -First 1)[0]
            Save-CustomWorkflowExecution
            Set-RunState "custom-workflow" "in-progress"
        }

        if ($null -ne $workerError) {
            if ($activeWorkers.Count -eq 0) { throw $workerError }
            Start-Sleep -Milliseconds 200
            continue
        }

        $ready = @($OrderedSteps | Where-Object {
            $stepState = Get-CustomWorkflowStepState ([string]$_.id)
            $stepState.status -eq "not-started" -and @($predecessors[[string]$_.id] | Where-Object { (Get-CustomWorkflowStepState $_).status -ne "complete" }).Count -eq 0
        })
        if ($ready.Count -eq 0 -and $activeWorkers.Count -eq 0) {
            if (@($OrderedSteps | Where-Object { (Get-CustomWorkflowStepState ([string]$_.id)).status -ne "complete" }).Count -gt 0) {
                throw "The selected custom workflow cannot make progress because one or more dependencies are incomplete."
            }
            return $true
        }

        if ($activeWorkers.Count -gt 0 -and ($ready.Count -eq 0 -or $ready[0].type -notin @("agent", "custom"))) {
            Start-Sleep -Milliseconds 200
            continue
        }

        $controlStep = @($ready | Where-Object { $_.type -notin @("agent", "custom") } | Select-Object -First 1)[0]
        if ($activeWorkers.Count -eq 0 -and $null -ne $controlStep) {
            $step = $controlStep
            $stepState = Get-CustomWorkflowStepState ([string]$step.id)
            $script:CustomWorkflowExecution.currentStepId = [string]$step.id
            $stepState.status = "in-progress"
            Save-CustomWorkflowExecution
            Set-RunState "custom-workflow" "in-progress"
            $artifactPath = ""
            $summary = ""
            switch ([string]$step.type) {
                "start" { $summary = "Workflow started." }
                "end" { $summary = "Workflow finished." }
                "review" {
                    $stepState.status = "waiting-review"
                    $stepState.summary = if ([string]::IsNullOrWhiteSpace($step.instructions)) { "Review the artifacts produced by earlier workflow steps." } else { [string]$step.instructions }
                    $script:CustomWorkflowExecution.status = "waiting-review"
                    Save-CustomWorkflowExecution
                    Set-RunState "custom-workflow" $script:WaitingForInput
                    Write-RunLog "Custom workflow paused for human review at '$($step.name)'."
                    return $false
                }
                "jira" {
                    if (-not $JiraFetched) {
                        Invoke-TicketFetcher
                        if (Test-RunStopped) {
                            $script:CustomWorkflowExecution.status = "blocked"
                            $stepState.status = "blocked"
                            $stepState.summary = "Jira ticket fetch did not complete. Inspect the Ticket agent output and retry the workflow."
                            Save-CustomWorkflowExecution
                            return $false
                        }
                        $JiraFetched = $true
                    }
                    $artifactPath = "workflow/steps/$($step.id).md"
                    $ticketPath = Join-Path $script:RunFolder "source/ticket.md"
                    $summary = "Loaded ticket details for later workflow steps."
                    Write-Markdown $artifactPath ("# " + [string]$step.name + [Environment]::NewLine + [Environment]::NewLine + [System.IO.File]::ReadAllText($ticketPath))
                }
            }
            $stepState.status = "complete"
            $stepState.artifactPath = $artifactPath
            $stepState.summary = $summary
            $script:CustomWorkflowExecution.currentStepId = ""
            Save-CustomWorkflowExecution
            Set-RunState "custom-workflow" "in-progress"
            continue
        }

        $available = [Math]::Max(0, $MaxConcurrentWorkers - $activeWorkers.Count)
        $agentSteps = @($ready | Where-Object { $_.type -in @("agent", "custom") } | Select-Object -First $available)
        foreach ($step in $agentSteps) {
            $stepState = Get-CustomWorkflowStepState ([string]$step.id)
            $script:CustomWorkflowExecution.currentStepId = if ($activeWorkers.Count -eq 0) { [string]$step.id } else { [string]$script:CustomWorkflowExecution.currentStepId }
            $stepState.status = "in-progress"
            Save-CustomWorkflowExecution
            Set-RunState "custom-workflow" "in-progress"
            if ($DryRun) {
                $stepState.status = "complete"
                $stepState.artifactPath = "workflow/steps/$($step.id).md"
                $stepState.summary = "Simulation completed without invoking an agent."
                Write-Markdown $stepState.artifactPath ("# " + [string]$step.name + [Environment]::NewLine + [Environment]::NewLine + "Dry run placeholder. The assigned agent was not invoked." + [Environment]::NewLine + [Environment]::NewLine + "Instructions: " + [string]$step.instructions)
                $script:CustomWorkflowExecution.currentStepId = ""
                Save-CustomWorkflowExecution
                continue
            }
            $activeWorkers.Add([string]$step.id, (Start-CustomWorkflowAgentWorker $step))
        }
        if ($activeWorkers.Count -eq 0 -and $agentSteps.Count -eq 0) {
            throw "The selected custom workflow cannot make progress because one or more dependencies are incomplete."
        }
        if ($activeWorkers.Count -gt 0) { Start-Sleep -Milliseconds 200 }
    }
}

function Save-CustomWorkflowExecution {
    $path = Join-Path $script:RunFolder "custom-workflow-state.json"
    $temporaryPath = $path + "." + [Guid]::NewGuid().ToString("N") + ".tmp"
    try {
        [System.IO.File]::WriteAllText($temporaryPath, ($script:CustomWorkflowExecution | ConvertTo-Json -Depth 24))
        if (Test-Path -LiteralPath $path -PathType Leaf) { [System.IO.File]::Replace($temporaryPath, $path, [System.Management.Automation.Language.NullString]::Value) }
        else { [System.IO.File]::Move($temporaryPath, $path) }
    }
    finally {
        if (Test-Path -LiteralPath $temporaryPath) { Remove-Item -LiteralPath $temporaryPath -Force }
    }
}

function Get-CustomWorkflowStepState {
    param([Parameter(Mandatory = $true)][string]$StepId)

    return @($script:CustomWorkflowExecution.steps | Where-Object { $_.stepId -ceq $StepId } | Select-Object -First 1)[0]
}

function Invoke-CustomWorkflowAgent {
    param([Parameter(Mandatory = $true)]$Step)

    $role = [string]$Step.agentRole
    if ([string]::IsNullOrWhiteSpace($role)) { $role = "BA / Analyst" }
    $profileId = [string]$Step.agentId
    $profile = if ($profileId) { Get-RunAgentProfile $profileId } else { $null }
    if ($profileId -and -not $profile) { throw "The run snapshot does not contain workflow agent '$profileId'. Recreate the run with a valid agent." }
    $agent = if ($profile) { @{ id = $profile.id; prompt = "" } } else { switch ($role) {
        "Ticket" { @{ id = "ticket-fetcher"; prompt = "ticket-fetcher.md" } }
        "Orchestrator" { @{ id = "orchestrator"; prompt = "orchestrator.md" } }
        "BA / Analyst" { @{ id = "ba-analyst"; prompt = "ba-analyst.md" } }
        "DB" { @{ id = "db"; prompt = "db.md" } }
        "BE" { @{ id = "be-db"; prompt = "be-db.md" } }
        "FE" { @{ id = "fe"; prompt = "fe.md" } }
        "Reviewer" { @{ id = "strict-reviewer"; prompt = "strict-reviewer.md" } }
        "Verifier" { @{ id = "verifier"; prompt = "verifier.md" } }
        default { throw "The custom workflow step has an unsupported agent role." }
    } }
    if (-not $profile) { $profile = Get-RunAgentProfile $agent.id }
    if ($profile) { $role = [string]$profile.name }
    $safeStepId = [string]$Step.id
    $artifactPath = "workflow/steps/$safeStepId.md"
    $outputPath = Join-Path $script:RunFolder "workflow/steps/$safeStepId.json"
    $outputSchemaPath = Join-Path $SquadRoot "schemas/custom-workflow-step.schema.json"
    $rolePromptPath = if ($profile) { "The frozen agent definition supplied below" } else { Join-Path $SquadRoot ("prompts/" + $agent.prompt) }
    $sharedPromptPath = Join-Path $SquadRoot "prompts/00-shared-contract.md"
    $agentModel = Get-AgentModel $agent.id
    $reasoningEffort = Get-AgentReasoningEffort $agent.id
    if (-not [string]::IsNullOrWhiteSpace($reasoningEffort) -and [string]::IsNullOrWhiteSpace($agentModel)) { throw "A reasoning override requires an explicit model for $($agent.id)." }
    $codexSchemaPath = New-CodexStrictOutputSchema -SchemaPath $outputSchemaPath -OutputFolder (Join-Path $script:RunFolder "logs") -NamePrefix ("workflow-" + $safeStepId)
    $logBase = Join-Path $script:RunFolder ("logs/workflow-{0}-{1}" -f $safeStepId, (Get-Date -Format "yyyyMMdd-HHmmss"))
    $output = [System.IO.Path]::ChangeExtension($logBase, "output.json")
    $agentLog = [System.IO.Path]::ChangeExtension($logBase, "jsonl")
    $errorLog = [System.IO.Path]::ChangeExtension($logBase, "stderr.log")
    $prompt = @"
Assigned agent role: $role
Ticket key: $TicketKey
Workflow step: $($Step.name)
Run folder: $script:RunFolder
Role instructions: $rolePromptPath
Shared agent contract: $sharedPromptPath

Read source/ticket.md and any useful Markdown outputs under workflow/steps from earlier steps. Follow the assigned role instructions and the custom task below. You may inspect files inside this run folder only. Do not inspect or modify the selected project repository. Do not create or edit files, run commands, create branches, install dependencies, or implement product code. Return a concise summary and the complete Markdown artifact content in the required JSON response; the runner saves the artifact.

Custom task:
$($Step.instructions)

Return JSON with a short summary and Markdown content for $artifactPath. Keep the Markdown focused on the requested task.
"@
    $prompt += "`n`nAssigned role instructions:`n" + $(if ($profile) { Get-RunAgentInstructions $profile } else { [System.IO.File]::ReadAllText($rolePromptPath) })
    $prompt += "`n`nShared agent contract:`n" + [System.IO.File]::ReadAllText($sharedPromptPath)
    $arguments = @($script:CodexApprovalArguments) + @($script:CodexEnvironmentArguments)
    if (-not [string]::IsNullOrWhiteSpace($agentModel)) { $arguments += @("-m", $agentModel) }
    if (-not [string]::IsNullOrWhiteSpace($reasoningEffort)) { $arguments += @("-c", ("{0}={1}" -f $script:ReasoningEffortConfigKey, $reasoningEffort)) }
    $arguments += @("-C", $script:RunFolder, "--skip-git-repo-check", "--sandbox", "read-only", "--json", "--output-schema", $codexSchemaPath, "--output-last-message", $output, "-")
    if (Test-Path -LiteralPath $output) { Remove-Item -LiteralPath $output -Force }
    $workerSlot = Enter-GlobalWorkerSlot
    try {
        $exitCode = Invoke-CodexProcess -Arguments $arguments -Prompt $prompt -StandardOutputPath $agentLog -StandardErrorPath $errorLog
    }
    catch {
        $environmentFailure = if (Test-Path -LiteralPath $errorLog) { Get-CodexEnvironmentFailure ([System.IO.File]::ReadAllText($errorLog)) } else { $null }
        if ($environmentFailure) {
            throw $environmentFailure.detail
        }
        throw
    }
    finally {
        if ($null -ne $workerSlot) { $workerSlot.Dispose() }
    }
    if ($exitCode -ne 0) {
        $environmentFailure = if (Test-Path -LiteralPath $errorLog) { Get-CodexEnvironmentFailure ([System.IO.File]::ReadAllText($errorLog)) } else { $null }
        if ($environmentFailure) {
            throw $environmentFailure.detail
        }
        throw "Custom workflow step '$($Step.name)' failed with exit code $exitCode. See $(Get-RelativeRunPath $agentLog) and $(Get-RelativeRunPath $errorLog)."
    }
    if (-not (Test-Path -LiteralPath $output -PathType Leaf)) { throw "Custom workflow step '$($Step.name)' did not return its required output." }
    Assert-JsonArtifactContract $outputSchemaPath $output
    $result = [System.IO.File]::ReadAllText($output) | ConvertFrom-Json
    if ([string]::IsNullOrWhiteSpace($result.summary) -or $result.summary.Length -gt 2000 -or
        [string]::IsNullOrWhiteSpace($result.markdown) -or $result.markdown.Length -gt 100000)
    {
        throw "Custom workflow step '$($Step.name)' returned empty or oversized Markdown content."
    }
    Write-Markdown $artifactPath $result.markdown
    return [pscustomobject]@{ artifactPath = $artifactPath; summary = [string]$result.summary }
}

function Invoke-CustomWorkflowRun {
    $workflowPath = Join-Path $script:RunFolder "custom-workflow.json"
    if (-not (Test-Path -LiteralPath $workflowPath -PathType Leaf)) { throw "The saved custom workflow snapshot is missing." }
    $workflow = [System.IO.File]::ReadAllText($workflowPath) | ConvertFrom-Json
    $orderedSteps = Get-CustomWorkflowOrder $workflow
    if (-not $DryRun -and $script:VerifiedEnvironmentDirectory -ne $script:RunFolder) { Assert-CodexEnvironment $script:RunFolder }

    if ($ContinueCustomWorkflow) {
        $executionPath = Join-Path $script:RunFolder "custom-workflow-state.json"
        if (-not (Test-Path -LiteralPath $executionPath -PathType Leaf)) { throw "Custom workflow execution state is missing." }
        $script:CustomWorkflowExecution = [System.IO.File]::ReadAllText($executionPath) | ConvertFrom-Json
        if ($script:CustomWorkflowExecution.status -ne "waiting-review") { throw "The custom workflow is not waiting for human review." }
        $reviewStep = Get-CustomWorkflowStepState ([string]$script:CustomWorkflowExecution.currentStepId)
        if (-not $reviewStep -or ($orderedSteps | Where-Object { $_.id -ceq $reviewStep.stepId -and $_.type -eq "review" }).Count -eq 0) { throw "The saved review step is invalid." }
        $reviewStep.status = "complete"
        $reviewStep.summary = "Human review complete."
    }
    else {
        $script:CustomWorkflowExecution = [pscustomobject]@{
            id = [string]$workflow.id
            name = [string]$workflow.name
            status = "running"
            currentStepId = ""
            steps = @($orderedSteps | ForEach-Object { [pscustomobject]@{ stepId = [string]$_.id; name = [string]$_.name; status = "not-started"; artifactPath = ""; summary = "" } })
        }
    }

    $script:CustomWorkflowExecution.status = "running"
    $script:CustomWorkflowExecution.currentStepId = ""
    Save-CustomWorkflowExecution
    Set-RunState "custom-workflow" "in-progress"
    $jiraFetched = Test-Path -LiteralPath (Join-Path $script:RunFolder "source/jira-ticket.md")
    if ($MaxConcurrentWorkers -gt 1) {
        if (-not (Invoke-CustomWorkflowParallelSteps -OrderedSteps $orderedSteps -Workflow $workflow -JiraFetched $jiraFetched)) { return }
    }
    else {
    foreach ($step in $orderedSteps) {
        $stepState = Get-CustomWorkflowStepState ([string]$step.id)
        if ($stepState.status -eq "complete") { continue }
        $script:CustomWorkflowExecution.currentStepId = [string]$step.id
        $stepState.status = "in-progress"
        Save-CustomWorkflowExecution
        Set-RunState "custom-workflow" "in-progress"
        $artifactPath = ""
        $summary = ""
        switch ([string]$step.type) {
            "start" { $summary = "Workflow started." }
            "end" { $summary = "Workflow finished." }
            "review" {
                $stepState.status = "waiting-review"
                $stepState.summary = if ([string]::IsNullOrWhiteSpace($step.instructions)) { "Review the artifacts produced by earlier workflow steps." } else { [string]$step.instructions }
                $script:CustomWorkflowExecution.status = "waiting-review"
                Save-CustomWorkflowExecution
                Set-RunState "custom-workflow" $script:WaitingForInput
                Write-RunLog "Custom workflow paused for human review at '$($step.name)'."
                return
            }
            "jira" {
                if (-not $jiraFetched) {
                    Invoke-TicketFetcher
                    if (Test-RunStopped) {
                        $script:CustomWorkflowExecution.status = "blocked"
                        $stepState.status = "blocked"
                        $stepState.summary = "Jira ticket fetch did not complete. Inspect the Ticket agent output and retry the workflow."
                        Save-CustomWorkflowExecution
                        return
                    }
                    $jiraFetched = $true
                }
                $artifactPath = "workflow/steps/$($step.id).md"
                $ticketPath = Join-Path $script:RunFolder "source/ticket.md"
                $summary = "Loaded ticket details for later workflow steps."
                Write-Markdown $artifactPath ("# " + [string]$step.name + "`r`n`r`n" + [System.IO.File]::ReadAllText($ticketPath))
            }
            { $_ -in @("agent", "custom") } {
                if ($DryRun) {
                    $artifactPath = "workflow/steps/$($step.id).md"
                    $summary = "Simulation completed without invoking an agent."
                    Write-Markdown $artifactPath ("# " + [string]$step.name + "`r`n`r`nDry run placeholder. The assigned agent was not invoked.`r`n`r`nInstructions: " + [string]$step.instructions)
                }
                else {
                    $result = Invoke-CustomWorkflowAgent $step
                    $artifactPath = $result.artifactPath
                    $summary = $result.summary
                }
            }
        }
        $stepState.status = "complete"
        $stepState.artifactPath = $artifactPath
        $stepState.summary = $summary
        $script:CustomWorkflowExecution.currentStepId = ""
        Save-CustomWorkflowExecution
        Set-RunState "custom-workflow" "in-progress"
    }
    }

    $script:CustomWorkflowExecution.status = "complete"
    $script:CustomWorkflowExecution.currentStepId = ""
    Save-CustomWorkflowExecution
    Set-RunState "done" "complete"
    Write-RunLog "Custom workflow '$($workflow.name)' completed."
}

<#
.SYNOPSIS
Creates separate DB, BE, and FE assignments for a complete dry-run walkthrough.
#>
function Ensure-DryRunAssignments {
    if (-not (Test-Path -LiteralPath (Join-Path $script:RunFolder $script:DatabaseAssignment))) {
        Write-Markdown $script:DatabaseAssignment "# DB Assignment`r`n`r`nDry run placeholder."
    }
    if (-not (Test-Path -LiteralPath (Join-Path $script:RunFolder "assignments\be-db.md"))) {
        Write-Markdown "assignments\be-db.md" "# BE Assignment`r`n`r`nDry run placeholder."
    }
    if (-not (Test-Path -LiteralPath (Join-Path $script:RunFolder "assignments\fe.md"))) {
        Write-Markdown "assignments\fe.md" "# FE Assignment`r`n`r`nDry run placeholder."
    }
}

function Test-StopBeforeCode {
    if ($IgnoreStopBeforeCode) {
        return $false
    }

    $runOptions = Join-Path $script:RunFolder "run-options.json"
    if (Test-Path -LiteralPath $runOptions) {
        try {
            $start = Get-Content -LiteralPath $runOptions -Raw | ConvertFrom-Json
            return [bool]$start.stopBeforeCode
        }
        catch {
            return $false
        }
    }

    return $false
}

<#
.SYNOPSIS
Runs an implementation role only when the authorized revision selects its assignment.
.PARAMETER AgentId
Implementation role being considered.
.PARAMETER AssignmentRelativePath
Expected assignment path for this role.
.OUTPUTS
Whether the approved plan requires this role.
#>
function Test-AssignmentRequired {
    param(
        [Parameter(Mandatory = $true)][string]$AgentId,
        [Parameter(Mandatory = $true)][string]$AssignmentRelativePath
    )

    $entry = $script:ApprovedAgentPlan | Where-Object { $_.agentId -ceq $AgentId } | Select-Object -First 1
    if ($null -eq $entry -or $entry.assignmentPath -cne $AssignmentRelativePath.Replace("\", "/")) { throw "No authorized agent plan exists for $AgentId." }
    return $entry.required
}

function Get-NormalizedToken {
    param([string]$Value)

    if ([string]::IsNullOrWhiteSpace($Value)) {
        return ""
    }

    return ($Value.ToLowerInvariant() -replace "[^a-z0-9]+", "")
}

function Get-PrimaryProjectRoot {
    if ($script:HasExplicitProjectRoot -and (Test-Path -LiteralPath $ProjectRoot -PathType Container)) {
        return $ProjectRoot
    }

    return ""
}

function Get-CodexWorkingDirectory {
    param([string]$PrimaryProjectRoot)

    if ($script:ImplementationAuthorized -and -not [string]::IsNullOrWhiteSpace($ExecutionWorkspacePath)) {
        $workspace = [System.IO.Path]::GetFullPath($ExecutionWorkspacePath)
        if (-not (Test-Path -LiteralPath $workspace -PathType Container)) { throw "The isolated implementation workspace is unavailable: $workspace" }
        return $workspace
    }

    if (-not [string]::IsNullOrWhiteSpace($PrimaryProjectRoot) -and (Test-Path -LiteralPath $PrimaryProjectRoot -PathType Container)) {
        return $PrimaryProjectRoot
    }

    if ($DryRun) {
        return $SquadRoot
    }

    throw "A valid user-selected ProjectRoot is required before invoking Codex."
}

function Invoke-Git {
    param([Parameter(Mandatory = $true)][string[]]$Arguments)

    # Even status can invoke configured fsmonitor hooks; real analysis never runs host Git.
    if ($ReadOnlyAnalysis) {
        return [pscustomobject]@{ ExitCode = 1; Output = @("Host Git evidence is unavailable during read-only analysis; review source evidence separately.") }
    }

    $previousErrorActionPreference = $ErrorActionPreference
    $ErrorActionPreference = "Continue"
    try {
        $output = & git @Arguments 2>&1
        $exitCode = $LASTEXITCODE
    }
    finally {
        $ErrorActionPreference = $previousErrorActionPreference
    }

    return [pscustomobject]@{
        ExitCode = $exitCode
        Output = @($output | ForEach-Object { "$_" })
    }
}

<#
.SYNOPSIS
Checks the captured source branch and records the isolated per-run implementation workspace.
#>
function Assert-ImplementationBranch {
    if ($DryRun -or $Mode -ne "FullFlow") { return }

    $repositoryPath = Get-PrimaryProjectRoot
    if ([string]::IsNullOrWhiteSpace($repositoryPath)) { throw "FullFlow requires a selected project folder that is a Git repository." }
    $inside = Invoke-Git @("--no-optional-locks", "-C", $repositoryPath, "rev-parse", "--is-inside-work-tree")
    if ($inside.ExitCode -ne 0 -or ($inside.Output -join "").Trim() -ne "true") {
        throw "Repository path is not a git work tree: $repositoryPath $($inside.Output -join ' ')"
    }

    $current = Invoke-Git @("--no-optional-locks", "-C", $repositoryPath, "symbolic-ref", "--quiet", "--short", "HEAD")
    $branchName = ($current.Output -join "").Trim()
    if ($current.ExitCode -ne 0 -or [string]::IsNullOrWhiteSpace($branchName)) { throw $script:ManualBranchRequired }
    if ([string]::IsNullOrWhiteSpace($ExecutionWorkspacePath) -or -not (Test-Path -LiteralPath $ExecutionWorkspacePath -PathType Container)) {
        throw "The isolated implementation workspace was not created. Start implementation again from the dashboard."
    }

    Write-RunLog "Implementation will use isolated workspace '$ExecutionWorkspacePath' based on captured branch '$branchName'."
    Set-ObjectProperty $script:State "branches" @([pscustomobject]@{
        project = Split-Path -Leaf $repositoryPath
        repositoryPath = $repositoryPath
        branchName = $branchName
        workspacePath = $ExecutionWorkspacePath
        action = "isolated-worktree"
    })
    Save-State
}

function Write-DiffImpactSkipped {
    param([Parameter(Mandatory = $true)][string]$Reason)

    Write-Markdown "analysis\diff-impact-auto.md" "# Diff Impact`r`n`r`n$Reason"
    Save-State
}

function Get-ProjectCurrentCommit {
    param([Parameter(Mandatory = $true)][string]$ProjectName)

    if ($ReadOnlyAnalysis) { return "" }

    if (-not $script:HasExplicitProjectRoot -or
        (Get-NormalizedToken (Split-Path -Leaf $ProjectRoot)) -ne (Get-NormalizedToken $ProjectName)) {
        return ""
    }

    try {
        $commit = & git -C $ProjectRoot rev-parse HEAD 2>$null
        if ($LASTEXITCODE -eq 0) {
            return "$commit".Trim()
        }
    }
    catch {
        return ""
    }

    return ""
}

function Get-GraphFreshnessWarning {
    param([Parameter(Mandatory = $true)][string]$ProjectName)

    $graphPath = Join-Path $SquadRoot "graphs\$ProjectName\knowledge-graph.json"
    if (-not (Test-Path -LiteralPath $graphPath)) {
        return "Graph not found for $ProjectName."
    }

    try {
        $graph = Get-Content -LiteralPath $graphPath -Raw | ConvertFrom-Json
        $graphProject = Get-JsonPropertyValue $graph "project"
        $graphRoot = Get-JsonPropertyValue $graphProject "rootPath"
        $resolvedGraphRoot = [System.IO.Path]::GetFullPath([string]$graphRoot)
        $resolvedProjectRoot = [System.IO.Path]::GetFullPath($ProjectRoot)
        if (-not [string]::Equals($resolvedGraphRoot.TrimEnd("\"), $resolvedProjectRoot.TrimEnd("\"), [System.StringComparison]::OrdinalIgnoreCase)) {
            return "Graph for $ProjectName was generated from a different project folder."
        }

        $currentCommit = Get-ProjectCurrentCommit $ProjectName
        $graphCommit = Get-JsonPropertyValue $graphProject "gitCommitHash"
        $health = Get-JsonPropertyValue $graph "graphHealth"
        $freshness = Get-JsonPropertyValue $health "freshness"
        $generatedCommit = Get-JsonPropertyValue $freshness "generatedAgainstCommit"
        if ([string]::IsNullOrWhiteSpace($graphCommit)) {
            $graphCommit = $generatedCommit
        }

        $status = Get-JsonPropertyValue $health "status"
        if ([string]::IsNullOrWhiteSpace($currentCommit)) {
            return "Graph freshness for $ProjectName is unknown because the current git commit could not be read."
        }

        if ([string]::IsNullOrWhiteSpace($graphCommit)) {
            return "Graph freshness for $ProjectName is unknown because the graph does not record a source commit."
        }

        if ($graphCommit -ne $currentCommit) {
            return "Graph for $ProjectName may be stale. Graph commit: $graphCommit. Current commit: $currentCommit."
        }

        if ($status -in @("stale", "unknown", "blocked")) {
            return "Graph health for $ProjectName is $status even though the commit matched."
        }
    }
    catch {
        return "Graph freshness for $ProjectName could not be inspected: $($_.Exception.Message)"
    }

    return ""
}

function Invoke-AutoDiffImpact {
    if ($DryRun) {
        Write-DiffImpactSkipped "Skipped in dry run mode. No product diff was analyzed."
        Write-RunLog "Skipped auto diff-impact in dry run mode."
        return
    }

    $selectedProjectName = Split-Path -Leaf $ProjectRoot
    $selectedGraphName = ($selectedProjectName -replace "[^A-Za-z0-9._-]+", "-").Trim([char[]]@("-", "."))
    if ($selectedGraphName -eq "_template") {
        $selectedGraphName = "project-_template"
    }
    $projects = @()
    if (-not [string]::IsNullOrWhiteSpace($selectedGraphName) -and
        (Test-Path -LiteralPath (Join-Path $SquadRoot "graphs\$selectedGraphName\knowledge-graph.json"))) {
        $projects = @($selectedGraphName)
    }
    if ($projects.Count -eq 0) {
        Write-DiffImpactSkipped "Skipped because no generated graph matched the BA scope or implementation artifacts."
        Write-RunLog "Skipped auto diff-impact because no graph-backed project candidates were found."
        return
    }

    $scriptPath = Join-Path $SquadRoot "scripts\Start-ProjectDiffImpact.ps1"
    foreach ($project in $projects) {
        $safeProject = $project -replace "[^A-Za-z0-9._-]+", "-"
        $freshnessWarning = Get-GraphFreshnessWarning $project
        if (-not [string]::IsNullOrWhiteSpace($freshnessWarning)) {
            Write-Markdown "analysis\diff-impact-$safeProject-freshness.md" "# Graph Freshness Warning`r`n`r`n$freshnessWarning"
            Write-RunLog $freshnessWarning
        }

        try {
            Write-RunLog "Starting auto diff-impact for $project."
            & $scriptPath `
                -TicketKey $TicketKey `
                -ProjectName $project `
                -ProjectRoot $ProjectRoot `
                -RunFolder $script:RunFolder `
                -OutputPrefix "diff-impact-$safeProject" `
                -CodexCommand $CodexCommand `
                -Model $Model
            Write-RunLog "Completed auto diff-impact for $project."
        }
        catch {
            Write-Markdown "analysis\diff-impact-$safeProject-error.md" "# Diff Impact Error`r`n`r`nProject: $project`r`n`r`n$($_.Exception.Message)"
            Write-RunLog "Auto diff-impact failed for ${project}: $($_.Exception.Message)"
        }
    }

    Save-State
}

<#
.SYNOPSIS
Selects pending BE, DB, and FE fix-request owners.
#>
function Get-OpenImplementationFixTargets {
    $targets = @()
    foreach ($record in @(Get-RequestRecords -Statuses @("open"))) {
        $data = $record.Data
        if ((Get-JsonPropertyValue $data "kind") -ne "fix-request") {
            continue
        }

        if ($record.TargetAgent -in $script:ImplementationAgentIds) {
            $targets += $record.TargetAgent
        }
    }

    return @($targets | Sort-Object -Unique)
}

<#
.SYNOPSIS
Applies targeted implementation fixes in DB, BE, then FE order.
#>
function Invoke-FixRequestImplementationAgents {
    param([Parameter(Mandatory = $true)][int]$Cycle)

    $targets = @(Get-OpenImplementationFixTargets)
    if ($targets.Count -eq 0) {
        return $false
    }

    foreach ($target in $targets) {
        $entry = $script:ApprovedAgentPlan | Where-Object { $_.agentId -ceq $target } | Select-Object -First 1
        if ($null -eq $entry -or -not $entry.required) { throw "The fix request introduces unassigned work for $target. Request re-analysis and approve the revised agent plan before continuing." }
    }

    Set-ObjectProperty $script:State.fixLoop "cyclesUsed" $Cycle
    Write-RunLog "Automatic fix round $Cycle of $MaxFixCycles."
    Set-RunState "fix-loop" "in-progress"
    foreach ($target in $script:ImplementationAgentIds | Where-Object { $targets -contains $_ }) {
        switch ($target) {
            "db" {
                Invoke-Agent `
                    -AgentId "db" `
                    -StateKey "db" `
                    -Phase "fix-loop" `
                    -PromptRelativePath "prompts\db.md" `
                    -SchemaRelativePath "schemas\db-output.schema.json" `
                    -OutputRelativePath ("implementation\db-output-fix{0}.json" -f $Cycle) `
                    -PromptBody "Read open requests addressed to DB under requests\. Implement only those fix requests and preserve the original assignment scope."
            }
            "be-db" {
                Invoke-Agent `
                    -AgentId "be-db" `
                    -StateKey "beDb" `
                    -Phase "fix-loop" `
                    -PromptRelativePath "prompts\be-db.md" `
                    -SchemaRelativePath "schemas\be-db-output.schema.json" `
                    -OutputRelativePath ("implementation\be-db-output-fix{0}.json" -f $Cycle) `
                    -PromptBody "Read open requests addressed to BE under requests\. Implement only those fix requests and preserve the original assignment scope."
            }
            "fe" {
                Invoke-Agent `
                    -AgentId "fe" `
                    -StateKey "fe" `
                    -Phase "fix-loop" `
                    -PromptRelativePath "prompts\fe.md" `
                    -SchemaRelativePath "schemas\fe-output.schema.json" `
                    -OutputRelativePath ("implementation\fe-output-fix{0}.json" -f $Cycle) `
                    -PromptBody "Read open requests addressed to FE under requests\. Implement only those fix requests and preserve the original assignment scope."
            }
        }
    }

    return $true
}

function Invoke-StrictReviewPass {
    param(
        [Parameter(Mandatory = $true)][string]$OutputRelativePath,
        [string]$PromptSuffix = ""
    )

    Invoke-Agent `
        -AgentId "strict-reviewer" `
        -StateKey "strictReviewer" `
        -Phase "review" `
        -PromptRelativePath "prompts\strict-reviewer.md" `
        -SchemaRelativePath "schemas\review-report.schema.json" `
        -OutputRelativePath $OutputRelativePath `
        -PromptBody "Review the current local diff and all implementation artifacts. Do not use CodeRabbit. Create fix requests when changes are required. $PromptSuffix"
    Add-FixRequestsFromAgentOutput "strict-reviewer" $OutputRelativePath
}

function Invoke-VerificationPass {
    param(
        [Parameter(Mandatory = $true)][string]$OutputRelativePath,
        [string]$PromptSuffix = ""
    )

    Invoke-Agent `
        -AgentId "verifier" `
        -StateKey "verifier" `
        -Phase "verification" `
        -PromptRelativePath "prompts\verifier.md" `
        -SchemaRelativePath "schemas\verification-report.schema.json" `
        -OutputRelativePath $OutputRelativePath `
        -PromptBody "Verify the current local code state for the ticket scope. Run practical local validation and document skipped checks. $PromptSuffix"
    Add-FixRequestsFromAgentOutput "verifier" $OutputRelativePath
}

<#
.SYNOPSIS
Pauses quality checking with unresolved fix evidence and preserves the current code and approval gates.
.PARAMETER Message
Reason that automatic work cannot continue.
.PARAMETER LimitReached
Whether the shared fix-round budget was exhausted.
#>
function Stop-FixLoop {
    param([Parameter(Mandatory = $true)][string]$Message, [bool]$LimitReached = $false)

    $pending = @(Get-RequestRecords -Statuses @("open") | Where-Object {
        (Get-JsonPropertyValue $_.Data "kind") -eq "fix-request"
    } | ForEach-Object {
        [pscustomobject]@{
            path = $_.RelativePath
            targetAgent = $_.TargetAgent
            reason = [string](Get-JsonPropertyValue $_.Data "reason")
            evidence = [string](Get-JsonPropertyValue $_.Data "evidence")
            validationRequired = [string](Get-JsonPropertyValue $_.Data "validationRequired")
        }
    })
    Set-ObjectProperty $script:State.fixLoop "limitReached" $LimitReached
    Set-ObjectProperty $script:State.fixLoop "message" $Message
    Set-ObjectProperty $script:State.fixLoop "pendingRequests" $pending
    Set-RunState "fix-loop" "blocked"
    if ($script:WorkflowRevision) {
        Set-ObjectProperty $script:WorkflowRevision "status" "blocked"
        Set-ObjectProperty $script:WorkflowRevision "outcome" "blocked"
        Set-ObjectProperty $script:WorkflowRevision "message" $Message
        Write-JsonArtifact $script:WorkflowFileName $script:WorkflowRevision
    }
    Write-RunLog $Message
}

<#
.SYNOPSIS
Validates the shared automatic fix budget before implementation quality checks begin.
#>
function Assert-ImplementationFixBudget {
    param([Parameter(Mandatory = $true)][int]$Maximum)
    if ($Maximum -lt 2 -or $Maximum -gt 5) {
        throw "Implementation requires an automatic fix-round limit from 2 through 5."
    }
}

<#
.SYNOPSIS
Prevents an interrupted implementation from silently resetting its spent fix budget.
#>
function New-ImplementationFixLoopState {
    param([int]$Maximum, $Previous)
    Assert-ImplementationFixBudget $Maximum
    if ($null -ne $Previous) {
        $used = $Previous.cyclesUsed
        if (($used -isnot [int] -and $used -isnot [long]) -or $used -lt 0) {
            throw "The saved fix-round count is invalid. Review the retained attempt before continuing."
        }
        if ($used -gt 0) {
            throw "An earlier implementation used fix rounds. Review the retained attempt before starting another implementation."
        }
    }
    return [pscustomobject]@{ maxCycles = $Maximum; cyclesUsed = 0; limitReached = $false; message = ""; pendingRequests = @() }
}

<#
.SYNOPSIS
Shares one bounded fix budget across review and verification, requiring both checks to pass before completion.
.DESCRIPTION
Each round fixes the current assigned implementation requests. Review runs after every batch, and verification
runs only after review clears. Structured product failures may request fixes; technical blockers stop the run.
#>
function Invoke-SharedFixLoop {
    Assert-ImplementationFixBudget $MaxFixCycles
    while (-not (Test-RunStopped)) {
        $cycle = [int]$script:State.fixLoop.cyclesUsed
        $reviewOutput = if ($cycle -eq 0) { "review\review-output.json" } else { "review\review-output-fix$cycle.json" }
        $verificationOutput = if ($cycle -eq 0) { "verification\verification-output.json" } else { "verification\verification-output-fix$cycle.json" }
        Invoke-AutoDiffImpact
        Invoke-StrictReviewPass $reviewOutput
        if (Test-RunStopped) { return }

        $pending = @(Get-OpenImplementationFixTargets)
        $review = [IO.File]::ReadAllText((Join-Path $script:RunFolder $reviewOutput)) | ConvertFrom-Json
        if ($pending.Count -eq 0 -and (Get-JsonPropertyValue $review "status") -eq "passed") {
            Invoke-VerificationPass $verificationOutput
            if (Test-RunStopped) { return }
            $pending = @(Get-OpenImplementationFixTargets)
            $verification = [IO.File]::ReadAllText((Join-Path $script:RunFolder $verificationOutput)) | ConvertFrom-Json
            if ($pending.Count -eq 0 -and (Get-JsonPropertyValue $verification "status") -eq "passed") {
                $unresolved = @(Get-RequestRecords -Statuses @("open") | Where-Object { (Get-JsonPropertyValue $_.Data "kind") -eq "fix-request" })
                if ($unresolved.Count -gt 0) { Stop-FixLoop $script:FixLoopScopeMessage; return }
                return
            }
        }
        if ($pending.Count -eq 0) { Stop-FixLoop $script:FixLoopNoActionMessage; return }
        $outsidePlan = @(Get-RequestRecords -Statuses @("open") | Where-Object {
            (Get-JsonPropertyValue $_.Data "kind") -eq "fix-request" -and $_.TargetAgent -notin $script:ImplementationAgentIds
        })
        if ($outsidePlan.Count -gt 0) { Stop-FixLoop $script:FixLoopScopeMessage; return }
        if ($cycle -ge $MaxFixCycles) { Stop-FixLoop $script:FixLoopLimitMessage -LimitReached $true; return }
        if (-not (Invoke-FixRequestImplementationAgents ($cycle + 1))) { Stop-FixLoop $script:FixLoopNoActionMessage; return }
    }
}

try {
    if ($ContinueCustomWorkflow -and -not $CustomWorkflow) { throw "ContinueCustomWorkflow requires CustomWorkflow." }
    if ($CustomWorkflow -and ($ResumeApproved -or $RetryAnalysis -or $ContinueAfterAnalysis -or $Mode -in @("ReviewOnly", "VerifyOnly"))) { throw "Custom workflow runs cannot use built-in review, verify, retry or implementation actions." }
    Initialize-State
    $fixLoop = if ($Mode -eq "FullFlow") {
        New-ImplementationFixLoopState -Maximum $MaxFixCycles -Previous (Get-JsonPropertyValue $script:State "fixLoop")
    } else {
        [pscustomobject]@{ maxCycles = $MaxFixCycles; cyclesUsed = 0; limitReached = $false; message = ""; pendingRequests = @() }
    }
    Set-ObjectProperty $script:State "fixLoop" $fixLoop
    $options = $null
    $optionsPath = Join-Path $script:RunFolder "run-options.json"
    if (Test-Path -LiteralPath $optionsPath) {
        $options = Get-Content -LiteralPath $optionsPath -Raw | ConvertFrom-Json
        if ([string]::IsNullOrWhiteSpace($ImplementationWorkerAgentId) -and -not [string]::IsNullOrWhiteSpace([string](Get-JsonPropertyValue $options "repositoryId"))) {
            $repositoryRoot = [string](Get-JsonPropertyValue $options "projectRoot")
            if ([string]::IsNullOrWhiteSpace($repositoryRoot) -or -not (Test-Path -LiteralPath $repositoryRoot -PathType Container)) { throw "The saved repository folder is unavailable. Update this run in the dashboard." }
            $ProjectRoot = [System.IO.Path]::GetFullPath($repositoryRoot)
            $script:HasExplicitProjectRoot = $true
        }
        Set-ObjectProperty $script:State "ticketUrl" ([string](Get-JsonPropertyValue $options "ticketUrl"))
    }
    if (-not $script:HasExplicitProjectRoot) {
        $savedProjectRoot = Get-JsonPropertyValue $script:State "projectRoot"
        if (-not [string]::IsNullOrWhiteSpace($savedProjectRoot)) {
            $ProjectRoot = [System.IO.Path]::GetFullPath([string]$savedProjectRoot)
            if (-not (Test-Path -LiteralPath $ProjectRoot -PathType Container)) {
                throw "Saved project folder does not exist: $ProjectRoot"
            }
            $script:HasExplicitProjectRoot = $true
        }
    }
    if ($script:HasExplicitProjectRoot) {
        $ProjectRoot = [System.IO.Path]::GetFullPath($ProjectRoot)
        if (-not (Test-Path -LiteralPath $ProjectRoot -PathType Container)) { throw "Selected project folder does not exist: $ProjectRoot" }
        Set-ObjectProperty $script:State "projectRoot" $ProjectRoot
    }
    if (-not [string]::IsNullOrWhiteSpace($WorkflowWorkerStepId)) {
        if (-not $CustomWorkflow -or -not (Test-Path -LiteralPath $WorkflowWorkerEnvironmentPath -PathType Leaf)) { throw "Workflow worker configuration is missing." }
        $workerEnvironment = [System.IO.File]::ReadAllText($WorkflowWorkerEnvironmentPath) | ConvertFrom-Json
        $script:CodexApprovalArguments = @($workerEnvironment.approvalArguments)
        $script:CodexEnvironmentArguments = @($workerEnvironment.environmentArguments)
        $script:VerifiedEnvironmentDirectory = $script:RunFolder
        $workerWorkflow = [System.IO.File]::ReadAllText((Join-Path $script:RunFolder "custom-workflow.json")) | ConvertFrom-Json
        $workerStep = @($workerWorkflow.steps | Where-Object { [string]$_.id -ceq $WorkflowWorkerStepId } | Select-Object -First 1)[0]
        if (-not $workerStep -or [string]$workerStep.type -notin @("agent", "custom")) { throw "Workflow worker step is missing or invalid." }
        $workerResult = Invoke-CustomWorkflowAgent $workerStep
        $resultPath = Join-Path $script:RunFolder ("logs/workflow-worker-{0}.result.json" -f $WorkflowWorkerStepId)
        [System.IO.File]::WriteAllText($resultPath, ($workerResult | ConvertTo-Json -Depth 8))
        return
    }
    if ($ContinueAfterAnalysis -and ($ResumeApproved -or $Mode -ne "FullFlow" -or -not $options -or (Get-JsonPropertyValue $options "stopBeforeCode") -ne $false)) {
        throw "Automatic continuation requires FullFlow and an explicit saved artifact-approval opt-out."
    }
    if ($ResumeApproved) {
        if ($Mode -ne "FullFlow") { throw "Approved resume requires FullFlow mode." }
        if ([string]::IsNullOrWhiteSpace($ImplementationWorkerAgentId)) { Assert-ApprovedRevision }
        else { Assert-ImplementationWorkerAuthorization }
    }
    if (-not [string]::IsNullOrWhiteSpace($ImplementationWorkerAgentId)) {
        if (-not $ResumeApproved -or -not $ImplementationAuthorized) { throw "Implementation worker execution requires an approved revision." }
        $workerDefinition = switch ($ImplementationWorkerAgentId) {
            "db" { @{ stateKey = "db"; prompt = "prompts\db.md"; schema = "schemas\db-output.schema.json"; output = "implementation\db-output.json"; body = "Read analysis artifacts, assignments\db.md, and any requests addressed to DB. Implement only the assigned DB work." } }
            "be-db" { @{ stateKey = "beDb"; prompt = "prompts\be-db.md"; schema = "schemas\be-db-output.schema.json"; output = "implementation\be-db-output.json"; body = "Read analysis artifacts, assignments\be-db.md, and any requests addressed to BE. Implement only the assigned BE work." } }
            "fe" { @{ stateKey = "fe"; prompt = "prompts\fe.md"; schema = "schemas\fe-output.schema.json"; output = "implementation\fe-output.json"; body = "Read analysis artifacts, assignments\fe.md, and any requests addressed to FE. Implement only the assigned FE work." } }
            default { throw "The implementation worker role is unsupported." }
        }
        Invoke-Agent -AgentId $ImplementationWorkerAgentId -StateKey $workerDefinition.stateKey -Phase "implementation" -PromptRelativePath $workerDefinition.prompt -SchemaRelativePath $workerDefinition.schema -OutputRelativePath $workerDefinition.output -PromptBody $workerDefinition.body
        return
    }
    if ($RetryAnalysis) {
        $prior = Read-WorkflowRevision
        if ($ResumeApproved -or $Mode -notin @("AnalyzeOnly", "FullFlow") -or -not (Get-JsonPropertyValue $prior "resumeAnalysis") -or (Get-ApprovalBundleHash $script:RunFolder -AllowIncomplete) -cne (Get-JsonPropertyValue $prior "retryBaseHash")) { throw "The analysis bundle changed. Generate a fresh revision instead of retrying." }
    }
    $script:SelectedFlow = [string](Get-JsonPropertyValue $options "mode")
    if (-not $script:SelectedFlow) { $script:SelectedFlow = $Mode }
    Set-ObjectProperty $script:State "mode" $script:SelectedFlow
    Set-RunState "intake" "in-progress"
    Write-RunLog "Agents team runner started for $TicketKey. Mode=$Mode DryRun=$($DryRun.IsPresent)."

    if ($CustomWorkflow) {
        Invoke-CustomWorkflowRun
        return
    }

    if ($Mode -in @("ReviewOnly", "VerifyOnly")) {
        Invoke-StandaloneCheck $options
        return
    }

    if (-not $ResumeApproved -and $Mode -in @("AnalyzeOnly", "FullFlow")) {
        Start-AnalysisRevision
        if (-not $RetryAnalysis) {
            foreach ($key in $script:AgentStateKeys) { Set-ObjectProperty $script:State.agents $key (New-AgentState) }
            Save-State
        }
        else {
            foreach ($key in $script:AgentStateKeys) {
                $agent = $script:State.agents.$key
                if ($agent.status -in $script:TechnicalFailureStatuses) { Set-ObjectProperty $agent "status" "not-started" }
                $phases = Get-JsonPropertyValue $agent "phases"
                if ($phases) {
                    foreach ($phase in $phases.PSObject.Properties) {
                        if ($phase.Value.status -in $script:TechnicalFailureStatuses) { Set-ObjectProperty $phase.Value "status" "not-started" }
                    }
                }
            }
            Save-State
        }
        if (-not $DryRun) { Assert-CodexEnvironment $script:RunFolder }
        if (-not $RetryAnalysis) { Reset-GeneratedArtifactsForAnalysisRun }
        Set-ObjectProperty $script:WorkflowRevision "retryEligible" $true
        Write-JsonArtifact $script:WorkflowFileName $script:WorkflowRevision
        Invoke-TicketFetcher
    }
    if (Test-RunStopped) {
        if ($script:WorkflowRevision) { Set-ObjectProperty $script:WorkflowRevision "status" $script:State.status; Write-JsonArtifact $script:WorkflowFileName $script:WorkflowRevision }
        if ($script:WorkflowRevision) { Complete-AnalysisRevision }
        Write-RunLog "Runner stopped after ticket fetch because run status is $(Get-JsonPropertyValue $script:State "status")."
        return
    }

    if (-not $ResumeApproved -and ($Mode -eq "AnalyzeOnly" -or $Mode -eq "FullFlow")) {
        Invoke-Agent `
            -AgentId "orchestrator" `
            -StateKey "orchestrator" `
            -Phase "intake" `
            -PromptRelativePath "prompts\orchestrator.md" `
            -SchemaRelativePath "schemas\orchestrator-decision.schema.json" `
            -OutputRelativePath "analysis\orchestrator-intake.json" `
            -PromptBody "Inspect the run folder and decide the first step. Do not edit product code."

        Invoke-Agent `
            -AgentId "ba-analyst" `
            -StateKey "baAnalyst" `
            -Phase "analysis" `
            -PromptRelativePath "prompts\ba-analyst.md" `
            -SchemaRelativePath "schemas\ba-analysis.schema.json" `
            -OutputRelativePath "analysis\ba-analysis.json" `
            -PromptBody "Read source\ticket.md, the revision request, and prior revision snapshots when present. Update requirements.md and all required BA artifacts under analysis\ according to the user prompt. Preserve unchanged requirements and identify blocking questions. Do not edit product code."

        $analysisPath = Join-Path $script:RunFolder "analysis/ba-analysis.json"
        $analysis = if (Test-Path -LiteralPath $analysisPath) { Get-Content -LiteralPath $analysisPath -Raw | ConvertFrom-Json } else { $null }
        if ($analysis -and $analysis.status -eq "ready" -and -not (Test-RunStopped)) {
            Invoke-Agent `
                -AgentId "orchestrator" `
                -StateKey "orchestrator" `
                -Phase "assignment" `
                -PromptRelativePath "prompts\orchestrator.md" `
                -SchemaRelativePath "schemas\orchestrator-decision.schema.json" `
                -OutputRelativePath "assignments\orchestrator-decision.json" `
                -PromptBody "Read analysis/requirements.md, the revision request, and the BA artifacts. Write analysis/specification.md explaining the proposed solution, scope, agent work, dependencies, validation, and open questions. Create separate assignments\db.md, assignments\be-db.md, and/or assignments\fe.md only for required workstreams. Use db for database work and be-db for backend code; do not combine their file ownership. Return needs-user-input with specific user-owned blockers when a decision or design reference is required."
        }
        if ((Test-RunStopped) -or ($analysis -and $analysis.status -eq $script:NoActionNeeded)) {
            Complete-AnalysisRevision
            return
        }
    }

    if (Test-RunStopped) {
        if ($script:WorkflowRevision) { Set-ObjectProperty $script:WorkflowRevision "status" $script:State.status; Write-JsonArtifact $script:WorkflowFileName $script:WorkflowRevision }
        Write-RunLog "Runner stopped because run status is $(Get-JsonPropertyValue $script:State "status")."
        return
    }

    if ($DryRun) {
        Ensure-DryRunAssignments
    }

    if (-not $ResumeApproved -and $Mode -in @("AnalyzeOnly", "FullFlow")) {
        Complete-AnalysisRevision
        if (-not $ContinueAfterAnalysis -or $script:WorkflowRevision.status -ne $script:AutomaticRevisionReady) {
            Write-Markdown "analysis\runner-stop-before-code.md" "# Runner Stop`r`n`r`nThe runner stopped before implementation. Mode: $Mode. StopBeforeCode: $(Test-StopBeforeCode)."
            Write-RunLog "Runner stopped before code changes."
            return
        }
        Assert-ApprovedRevision -Automatic
        Set-RunState "implementation" "in-progress"
    }

    Assert-ImplementationBranch

    if ($Mode -eq "FullFlow") {
        $implementationAgentIds = @($script:ApprovedAgentPlan | Where-Object { $_.required } | ForEach-Object { [string]$_.agentId })
        if (-not $DryRun -and $MaxConcurrentWorkers -gt 1 -and $implementationAgentIds.Count -gt 1 -and (Test-ParallelImplementationPlan) -and (Test-ParallelImplementationScope $implementationAgentIds)) {
            Invoke-ParallelImplementationAgents $implementationAgentIds
        }
        else {
        if (-not $DryRun -and $MaxConcurrentWorkers -gt 1 -and $implementationAgentIds.Count -gt 1) {
            $parallelReason = if (-not (Test-ParallelImplementationPlan)) { "Orchestrator did not mark the implementation roles as independent" } else { "implementation tasks do not have verified non-overlapping file ownership" }
            Write-RunLog "$parallelReason. Running them serially in the integration workspace."
        }
        if (Test-AssignmentRequired "db" "assignments\db.md") {
            Invoke-Agent `
                -AgentId "db" `
                -StateKey "db" `
                -Phase "implementation" `
                -PromptRelativePath "prompts\db.md" `
                -SchemaRelativePath "schemas\db-output.schema.json" `
                -OutputRelativePath "implementation\db-output.json" `
                -PromptBody "Read analysis artifacts, assignments\db.md, and any requests addressed to DB. Implement only the assigned DB work."
        }
        else {
            Set-AgentState "db" "skipped" "assignments/db.md"
        }

        if (Test-AssignmentRequired "be-db" "assignments\be-db.md") {
            Invoke-Agent `
                -AgentId "be-db" `
                -StateKey "beDb" `
                -Phase "implementation" `
                -PromptRelativePath "prompts\be-db.md" `
                -SchemaRelativePath "schemas\be-db-output.schema.json" `
                -OutputRelativePath "implementation\be-db-output.json" `
                -PromptBody "Read analysis artifacts, assignments\be-db.md, and any requests addressed to BE. Implement only the assigned BE work."
        }
        else {
            Set-AgentState "beDb" "skipped" "assignments/be-db.md"
        }

        if (Test-AssignmentRequired "fe" "assignments\fe.md") {
            Invoke-Agent `
                -AgentId "fe" `
                -StateKey "fe" `
                -Phase "implementation" `
                -PromptRelativePath "prompts\fe.md" `
                -SchemaRelativePath "schemas\fe-output.schema.json" `
                -OutputRelativePath "implementation\fe-output.json" `
                -PromptBody "Read analysis artifacts, assignments\fe.md, and any requests addressed to FE. Implement only the assigned FE work."
        }
        else {
            Set-AgentState "fe" "skipped" "assignments/fe.md"
        }
        }
    }

    if ($Mode -eq "FullFlow") { Invoke-SharedFixLoop }

    if (Test-RunStopped) {
        if ($script:WorkflowRevision) {
            Set-ObjectProperty $script:WorkflowRevision "status" $script:State.status
            if ($script:State.status -eq $script:EnvironmentBlocked) {
                Set-ObjectProperty $script:WorkflowRevision "outcome" $script:EnvironmentBlocked
                Set-ObjectProperty $script:WorkflowRevision "message" $script:State.environmentMessage
            }
            Write-JsonArtifact $script:WorkflowFileName $script:WorkflowRevision
        }
        Write-RunLog "Workflow stopped with status $(Get-JsonPropertyValue $script:State "status")."
        return
    }
    if ($ResumeApproved -or $ContinueAfterAnalysis) {
        Set-ObjectProperty $script:WorkflowRevision "status" "complete"
        Write-JsonArtifact $script:WorkflowFileName $script:WorkflowRevision
    }
    Set-RunState "done" "complete"
    Write-RunLog "Agents team runner completed."
}
catch {
    if (-not [string]::IsNullOrWhiteSpace($WorkflowWorkerStepId)) {
        Write-RunLog "Workflow worker '$WorkflowWorkerStepId' failed: $($_.Exception.Message)"
        throw
    }
    if ($CustomWorkflow) {
        $message = $_.Exception.Message
        $terminalStatus = if ($script:State.status -eq $script:EnvironmentBlocked) {
            $script:EnvironmentBlocked
        }
        elseif ($_.Exception -is [System.OperationCanceledException]) { "cancelled" }
        else { "failed" }
        Write-RunLog "Custom workflow runner $($terminalStatus): $message"
        if ($null -ne $script:CustomWorkflowExecution) {
            $currentStep = [string]$script:CustomWorkflowExecution.currentStepId
            if ($currentStep.Length -gt 0) {
                $interruptedStep = Get-CustomWorkflowStepState $currentStep
                if ($interruptedStep -and $interruptedStep.status -eq "in-progress") {
                    $interruptedStep.status = $terminalStatus
                    $interruptedStep.summary = $message
                }
            }
            $script:CustomWorkflowExecution.status = $terminalStatus
            Save-CustomWorkflowExecution
        }
        if ($null -ne $script:State) {
            Set-RunState $script:State.phase $terminalStatus
        }
        throw
    }
    Write-RunLog "Runner failed: $($_.Exception.Message)"
    if ($script:State -ne $null -and $script:State.status -eq $script:EnvironmentBlocked) {
        if (-not $script:WorkflowRevision) { $script:WorkflowRevision = Read-WorkflowRevision }
        Set-ObjectProperty $script:WorkflowRevision "status" $script:EnvironmentBlocked
        Set-ObjectProperty $script:WorkflowRevision "outcome" $script:EnvironmentBlocked
        Set-ObjectProperty $script:WorkflowRevision "message" $script:State.environmentMessage
        foreach ($key in $script:AgentStateKeys) {
            if ($script:State.agents.$key.status -eq "in-progress") { Set-AgentState $key $script:EnvironmentBlocked }
        }
        if ($script:RevisionFolder -and -not $script:ImplementationAuthorized) {
            try { Complete-AnalysisRevision } catch { Write-RunLog "Could not snapshot blocked analysis: $($_.Exception.Message)" }
        }
        Write-JsonArtifact $script:WorkflowFileName $script:WorkflowRevision
        return
    }
    if ($script:State -ne $null) {
        Set-InProgressAgentsFailed
        Set-RunState $script:State.phase "failed"
        if ($script:RevisionFolder -and -not $script:ImplementationAuthorized -and (Get-JsonPropertyValue $script:WorkflowRevision "retryEligible")) {
            try { Complete-AnalysisRevision } catch { Write-RunLog "Could not snapshot failed analysis: $($_.Exception.Message)" }
        }
        if ($script:WorkflowRevision) {
            Set-ObjectProperty $script:WorkflowRevision "status" "failed"
            Set-ObjectProperty $script:WorkflowRevision "outcome" "failed"
            Set-ObjectProperty $script:WorkflowRevision "message" ($_.Exception.Message + " " + $script:TechnicalFailureMessage)
            Write-JsonArtifact $script:WorkflowFileName $script:WorkflowRevision
        }
        Set-RunState $script:State.phase "failed"
    }
    throw
}
