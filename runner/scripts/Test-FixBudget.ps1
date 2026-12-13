#requires -Version 7.0
$ErrorActionPreference = 'Stop'
$errors = $null
$tokens = $null
$path = Join-Path $PSScriptRoot 'Start-AgentsTeam.ps1'
$ast = [Management.Automation.Language.Parser]::ParseFile($path, [ref]$tokens, [ref]$errors)
if ($errors.Count -gt 0) { throw "Runner script contains PowerShell syntax errors." }
$definition = $ast.Find({
    param($node)
    $node -is [Management.Automation.Language.FunctionDefinitionAst] -and
        $node.Name -eq 'Assert-ImplementationFixBudget'
}, $true)
if (-not $definition) { throw 'Fix budget guard is missing.' }
Invoke-Expression $definition.Extent.Text

foreach ($limit in 2..5) {
    Assert-ImplementationFixBudget $limit
}
foreach ($limit in @(-1, 0, 1, 6)) {
    $rejected = $false
    try { Assert-ImplementationFixBudget $limit }
    catch { $rejected = $true }
    if (-not $rejected) { throw "Invalid fix budget $limit was accepted." }
}
Write-Output 'Fix budget accepts 2 through 5 and rejects values outside the range.'

$stateDefinition = $ast.Find({
    param($node)
    $node -is [Management.Automation.Language.FunctionDefinitionAst] -and
        $node.Name -eq 'New-ImplementationFixLoopState'
}, $true)
if (-not $stateDefinition) { throw 'Fix budget state guard is missing.' }
Invoke-Expression $stateDefinition.Extent.Text
$fresh = New-ImplementationFixLoopState -Maximum 3 -Previous $null
if ($fresh.maxCycles -ne 3 -or $fresh.cyclesUsed -ne 0) { throw 'Fresh budget is incorrect.' }
$unspent = New-ImplementationFixLoopState -Maximum 3 -Previous ([pscustomobject]@{ cyclesUsed = 0 })
if ($unspent.cyclesUsed -ne 0) { throw 'Unspent budget is incorrect.' }
foreach ($previous in @(
    [pscustomobject]@{ cyclesUsed = 1 },
    [pscustomobject]@{ cyclesUsed = -1 },
    [pscustomobject]@{ cyclesUsed = '1' },
    [pscustomobject]@{}
)) {
    $rejected = $false
    try { New-ImplementationFixLoopState -Maximum 3 -Previous $previous | Out-Null }
    catch { $rejected = $true }
    if (-not $rejected) { throw 'Spent or invalid saved budget was reset.' }
}
Write-Output 'Spent and invalid fix budgets cannot be silently reset.'

$resolution = $ast.Find({
    param($node)
    $node -is [Management.Automation.Language.FunctionDefinitionAst] -and
        $node.Name -eq 'Test-AgentRequestsResolved'
}, $true)
if (-not $resolution) { throw 'Request resolution guard is missing.' }
Invoke-Expression $resolution.Extent.Text
$script:ImplementationAgentIds = @('db', 'be-db', 'fe')
if (-not (Test-AgentRequestsResolved 'fe' 'completed' $false)) { throw 'Completed work was not resolved.' }
foreach ($status in @('failed', 'blocked', 'partial', 'needs-user-input')) {
    if (Test-AgentRequestsResolved 'fe' $status $true) { throw "Stopped $status work was resolved." }
    if (Test-AgentRequestsResolved 'fe' $status $false) { throw "Incomplete $status work was resolved." }
}
if (Test-AgentRequestsResolved 'fe' 'completed' $true) { throw 'Stopped work was resolved.' }
Write-Output 'Incomplete and stopped implementation requests stay unresolved.'

# Exercise the real shared loop with model-free review and fix stubs.
$loopDefinition = $ast.Find({
    param($node)
    $node -is [Management.Automation.Language.FunctionDefinitionAst] -and
        $node.Name -eq 'Invoke-SharedFixLoop'
}, $true)
if (-not $loopDefinition) { throw 'Shared fix loop is missing.' }
Invoke-Expression $loopDefinition.Extent.Text
function Test-RunStopped { return $script:loopStopped }
function Invoke-AutoDiffImpact {}
function Invoke-StrictReviewPass($outputPath) {
    $script:reviewCalls++
    $script:qualityStage = 'review'
    $status = if ($script:reviewPasses) { 'passed' } else { 'failed' }
    [IO.File]::WriteAllText((Join-Path $script:RunFolder $outputPath), (@{ status = $status } | ConvertTo-Json))
}
function Invoke-VerificationPass($outputPath) {
    $script:verificationCalls++
    $script:qualityStage = 'verification'
    [IO.File]::WriteAllText((Join-Path $script:RunFolder $outputPath), '{"status":"failed"}')
}
function Get-OpenImplementationFixTargets {
    if ($script:reviewPasses -and $script:qualityStage -eq 'review') { return @() }
    return @('fe')
}
function Get-JsonPropertyValue($object, $name) { return $object.$name }
function Get-RequestRecords { return @() }
function Invoke-FixRequestImplementationAgents($cycle) {
    $script:fixCalls++
    $script:State.fixLoop.cyclesUsed = $cycle
    return $true
}
function Stop-FixLoop($message, $LimitReached) {
    $script:loopStopped = $true
    $script:limitReached = $LimitReached
}
$script:FixLoopNoActionMessage = 'No action'
$script:FixLoopScopeMessage = 'Out of scope'
$script:FixLoopLimitMessage = 'Limit reached'
$script:RunFolder = Join-Path ([IO.Path]::GetTempPath()) ('d9-fix-budget-' + [Guid]::NewGuid().ToString('N'))
if (-not [IO.Path]::GetFullPath($script:RunFolder).StartsWith(
    [IO.Path]::GetFullPath([IO.Path]::GetTempPath()), [StringComparison]::OrdinalIgnoreCase)) {
    throw 'Temporary fix-budget folder is outside the temporary directory.'
}
[IO.Directory]::CreateDirectory((Join-Path $script:RunFolder 'review')) | Out-Null
[IO.Directory]::CreateDirectory((Join-Path $script:RunFolder 'verification')) | Out-Null
try {
    foreach ($reviewPasses in @($false, $true)) {
      foreach ($limit in @(2, 3, 5)) {
        $MaxFixCycles = $limit
        $script:reviewPasses = $reviewPasses
        $script:State = [pscustomobject]@{ fixLoop = [pscustomobject]@{ cyclesUsed = 0 } }
        $script:loopStopped = $false
        $script:limitReached = $false
        $script:reviewCalls = 0
        $script:verificationCalls = 0
        $script:fixCalls = 0
        Invoke-SharedFixLoop
        $expectedVerification = if ($reviewPasses) { $limit + 1 } else { 0 }
        if (-not $script:limitReached -or $script:fixCalls -ne $limit -or $script:reviewCalls -ne ($limit + 1) -or $script:verificationCalls -ne $expectedVerification) {
            throw "Shared loop did not stop at budget $limit."
        }
      }
    }
    Write-Output 'Review and verification failures stop at each configured fix-round limit.'
}
finally {
    if (Test-Path -LiteralPath $script:RunFolder -PathType Container) {
        Remove-Item -LiteralPath $script:RunFolder -Recurse -Force
    }
}
