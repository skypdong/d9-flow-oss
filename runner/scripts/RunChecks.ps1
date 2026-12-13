<#
.SYNOPSIS
Captures standalone check scope and separates execution completion from report quality.
#>
$script:MaximumCheckFiles = 500
$script:MaximumCheckDiffBytes = 4MB
$script:MaximumBrowserScenarios = 20

<#
.SYNOPSIS
Hashes selected diff text without invoking external tools.
.PARAMETER Text
UTF-8 evidence text to fingerprint.
#>
function Get-CheckHash {
    param([string]$Text)
    $sha = [Security.Cryptography.SHA256]::Create()
    try { return ([BitConverter]::ToString($sha.ComputeHash([Text.Encoding]::UTF8.GetBytes($Text)))).Replace("-", "").ToLowerInvariant() }
    finally { $sha.Dispose() }
}

<#
.SYNOPSIS
Resolves evidence beneath its approved root and rejects links.
.PARAMETER Root
Approved source or run boundary.
#>
function Assert-CheckPath {
    param([string]$Root, [string]$Relative)
    if ([IO.Path]::IsPathRooted($Relative) -or $Relative.Contains(":") -or $Relative -match '(^|[\\/])\.\.?([\\/]|$)' -or $Relative -match '[\r\n]') { throw "Unsupported path in check scope." }
    $path = [IO.Path]::GetFullPath((Join-Path $Root $Relative))
    $prefix = [IO.Path]::GetFullPath($Root).TrimEnd('\', '/') + [IO.Path]::DirectorySeparatorChar
    if (-not $path.StartsWith($prefix, [StringComparison]::OrdinalIgnoreCase)) { throw "Check evidence resolves outside its selected folder." }
    for ($current = $path; $current; $current = Split-Path -Parent $current) {
        if ((Test-Path -LiteralPath $current) -and ((Get-Item -LiteralPath $current -Force).Attributes -band [IO.FileAttributes]::ReparsePoint)) { throw "Check evidence cannot use linked paths." }
    }
    return $path
}

<#
.SYNOPSIS
Reads source identity with external diff drivers and optional Git locks disabled.
.PARAMETER Arguments
Read-only Git arguments with explicit revisions and paths.
#>
function Invoke-CheckGit {
    param([string[]]$Arguments)
    $result = Invoke-Git (@('--no-optional-locks', '--no-pager', '--literal-pathspecs', '-C', $ProjectRoot) + $Arguments)
    if ($result.ExitCode -ne 0) { throw "Git scope capture failed. Ensure the selected checkout and base commit are available locally. No fetch or checkout is performed." }
    return ($result.Output -join "`n")
}

<#
.SYNOPSIS
Captures the selected local comparison and untracked file fingerprints.
.PARAMETER CheckOptions
Saved comparison or browser-only options.
#>
function Read-CheckSource {
    param($CheckOptions, [string]$PinnedBase = "")
    $browserOnly = $Mode -eq 'VerifyOnly' -and $CheckOptions.qaKind -eq 'Browser'
    if ($browserOnly) { return [pscustomobject]@{ branch = ''; revision = ''; baseRevision = ''; fingerprint = ''; diff = ''; files = @(); excludedPaths = @(); scope = 'Browser URL'; untrackedFiles = @() } }
    $top = (Invoke-CheckGit -Arguments @('rev-parse', '--show-toplevel')).Trim()
    if (-not [string]::Equals([IO.Path]::GetFullPath($top).TrimEnd('\', '/'), [IO.Path]::GetFullPath($ProjectRoot).TrimEnd('\', '/'), [StringComparison]::OrdinalIgnoreCase)) {
        throw 'Select the repository root folder for code review and code QA. A parent repository must not expand this run scope.'
    }
    $head = (Invoke-CheckGit -Arguments @('rev-parse', '--verify', 'HEAD')).Trim()
    $branch = (Invoke-CheckGit -Arguments @('rev-parse', '--abbrev-ref', 'HEAD')).Trim()
    $base = $head
    if ($CheckOptions.changeSource -ne 'WorkingTree') {
        if ((Invoke-CheckGit -Arguments @('status', '--porcelain')).Length -gt 0) { throw "Branch and pull-request checks require a clean checkout. Save local changes or select Current changes." }
        if ($PinnedBase) { $base = $PinnedBase }
        elseif ($CheckOptions.changeSource -eq 'PullRequest') {
            if (-not (Get-Command gh -ErrorAction SilentlyContinue)) { throw "GitHub CLI is required for pull-request scope. Authenticate gh, then retry." }
            $prText = & gh pr view ([string]$CheckOptions.pullRequestUrl) --json headRefOid,baseRefOid,url 2>$null
            if ($LASTEXITCODE -ne 0) { throw "Could not read this pull request with gh. Check its URL and GitHub authentication." }
            $pr = ($prText -join "`n") | ConvertFrom-Json
            if ($head -ne $pr.headRefOid) { throw "The selected checkout must match the pull request head. Switch to that revision manually, then retry." }
            $base = [string]$pr.baseRefOid
        }
        else { $base = [string]$CheckOptions.baseRef }
        $base = (Invoke-CheckGit -Arguments @('rev-parse', '--verify', '--end-of-options', ($base + '^{commit}'))).Trim()
        $base = (Invoke-CheckGit -Arguments @('merge-base', $base, $head)).Trim()
    }
    $comparison = if ($CheckOptions.changeSource -eq 'WorkingTree') { @($head) } else { @($base, $head) }
    $names = Invoke-CheckGit (@('diff', '--no-ext-diff', '--no-textconv', '--name-only', '-z') + $comparison + @('--'))
    $untracked = if ($CheckOptions.changeSource -eq 'WorkingTree') { Invoke-CheckGit -Arguments @('ls-files', '--others', '--exclude-standard', '-z') } else { '' }
    $all = @((($names + [char]0 + $untracked) -split [char]0) | Where-Object { $_ } | Sort-Object -Unique)
    if ($all.Count -gt $script:MaximumCheckFiles) { throw "This scope exceeds 500 files. Select a smaller change set before checking." }
    $safe = @(); $excluded = @(); $untrackedHashes = @(); $fileHashes = @()
    foreach ($relative in $all) {
        $path = Assert-CheckPath $ProjectRoot $relative
        if ($relative -match '(?i)(^|[\\/])(\.env[^\\/]*|\.git|\.codex|\.aws|\.ssh|\.npmrc|\.pypirc|kubeconfig|credentials?[^\\/]*|secrets?[^\\/]*)([\\/]|$)|[^\\/]*(secret|credential|private-key)[^\\/]*$|\.(pem|pfx|p12|key|cer|crt|jks|keystore)$') { $excluded += $relative; continue }
        $safe += $relative
        $hash = 'deleted'
        if (Test-Path -LiteralPath $path -PathType Leaf) {
            if ((Get-Item -LiteralPath $path).Length -gt $script:MaximumCheckDiffBytes) { throw "A changed file exceeds the evidence limit. Narrow the change scope." }
            $hash = (Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash.ToLowerInvariant()
        }
        $fileHash = [pscustomobject]@{ path = $relative; hash = $hash }
        $fileHashes += $fileHash
        if ($relative -cin ($untracked -split [char]0)) { $untrackedHashes += $fileHash }
    }
    $diff = ''
    foreach ($relative in $safe) {
        $diff += Invoke-CheckGit (@('diff', '--no-ext-diff', '--no-textconv', '--no-renames', '--no-color', '--unified=5') + $comparison + @('--', $relative))
        $diff += "`n"
        if ([Text.Encoding]::UTF8.GetByteCount($diff) -gt $script:MaximumCheckDiffBytes) { throw "This diff exceeds 4 MiB. Select a smaller scope before checking." }
    }
    return [pscustomobject]@{
        branch = $branch; revision = $head; baseRevision = $base; scope = [string]$CheckOptions.changeSource
        diff = $diff; files = $safe; excludedPaths = $excluded; untrackedFiles = $untrackedHashes; fileHashes = $fileHashes
        fingerprint = Get-CheckHash ($head + "`n" + $diff + "`n" + ($fileHashes | ConvertTo-Json -Depth 5 -Compress))
    }
}

<#
.SYNOPSIS
Projects report evidence into explicit quality outcomes without implementation.
.PARAMETER Context
Runner-owned pinned source and input identity.
#>
function Complete-StandaloneCheck {
    param($Context, $CheckOptions, [string]$ReportPath, [string]$StateKey)
    $report = [IO.File]::ReadAllText((Assert-CheckPath $script:RunFolder $ReportPath)) | ConvertFrom-Json
    $outcome = [string]$report.status
    $canPlan = $false
    if ($Mode -eq 'ReviewOnly') {
        $outcome = if ($report.status -in @('passed', 'changes-requested') -and @($report.findings).Count -gt 0) { 'findings' } elseif ($report.status -eq 'changes-requested') { 'not-checked' } else { $outcome }
        if (@($report.reviewedScope).Count -eq 0 -or @($report.stageResults | Where-Object { $_.stage -eq 'project-quality' -and $_.result -eq 'passed' }).Count -eq 0 -and $outcome -eq 'passed') { $outcome = 'not-checked' }
        if (@($Context.files | Where-Object { $_ -cnotin @($report.reviewedScope) }).Count -gt 0 -and $outcome -eq 'passed') { $outcome = 'not-checked' }
        $canPlan = $outcome -eq 'findings'
    }
    else {
        $code = $CheckOptions.qaKind -in @('Code', 'Both')
        $browser = $CheckOptions.qaKind -in @('Browser', 'Both')
        $incomplete = @($report.skippedChecks).Count -gt 0 -or $report.status -eq 'partial'
        if ($code) {
            $incomplete = $incomplete -or @($report.commandsRun).Count -eq 0 -or @($report.checks).Count -eq 0
            foreach ($command in $report.commandsRun) {
                if ($command.result -eq 'skipped' -or ($command.result -eq 'passed' -and ($command.exitCode -ne 0 -or $null -eq $command.exitCode))) { $incomplete = $true }
            }
            if (@($report.commandsRun | Where-Object { $_.result -eq 'failed' -or ($null -ne $_.exitCode -and $_.exitCode -ne 0) }).Count -gt 0 -or @($report.checks | Where-Object { $_.result -eq 'failed' }).Count -gt 0) { $outcome = 'failed' }
            if (@($report.checks | Where-Object { $_.result -eq 'skipped' }).Count -gt 0) { $incomplete = $true }
        }
        if ($browser) {
            $scenarios = @(([string]$CheckOptions.scenarios -split '\r?\n') | ForEach-Object { $_.Trim() } | Where-Object { $_ })
            $browserValue = Get-JsonPropertyValue $report 'browserChecks'
            $checks = @($browserValue)
            if ($checks.Count -ne $scenarios.Count) { $incomplete = $true }
            foreach ($scenario in $scenarios) {
                $scenarioChecks = @($checks | Where-Object { $_.scenario -ceq $scenario })
                if ($scenarioChecks.Count -ne 1 -or $scenarioChecks[0].result -eq 'skipped' -or [string]::IsNullOrWhiteSpace($scenarioChecks[0].evidence) -or [string]::IsNullOrWhiteSpace($scenarioChecks[0].url)) { $incomplete = $true }
            }
            foreach ($check in $checks) {
                if ($check.result -eq 'failed') { $outcome = 'failed' }
                if ($check.screenshot) {
                    $prefix = "verification/evidence/$($Context.id)/"
                    if (-not ([string]$check.screenshot).StartsWith($prefix, [StringComparison]::Ordinal) -or [IO.Path]::GetExtension($check.screenshot) -notin @('.png', '.jpg', '.jpeg', '.webp')) { throw "Screenshot evidence must be an image in this check's evidence folder." }
                    if (-not (Test-Path -LiteralPath (Assert-CheckPath $script:RunFolder $check.screenshot) -PathType Leaf)) { throw "Reported screenshot evidence is missing." }
                }
            }
        }
        if (@($report.failures).Count -gt 0) { $outcome = 'failed' }
        if ($incomplete -and $outcome -eq 'passed') { $outcome = 'not-checked' }
        if ($outcome -eq 'partial') { $outcome = 'not-checked' }
        $canPlan = $outcome -eq 'failed' -and @($report.fixRequests).Count -gt 0
    }
    if ($script:State.status -eq $script:EnvironmentBlocked) { $outcome = 'blocked'; $canPlan = $false }
    try {
        $after = Read-CheckSource $CheckOptions $Context.baseRevision
        if ($after.fingerprint -ne $Context.fingerprint -or $after.revision -ne $Context.revision) { $outcome = 'stale'; $canPlan = $false }
    }
    catch { $outcome = 'stale'; $canPlan = $false }
    if (@($Context.excludedPaths).Count -gt 0 -and $outcome -eq 'passed') { $outcome = 'not-checked'; $canPlan = $false }
    if ($DryRun) { $outcome = 'not-checked'; $canPlan = $false }
    $result = [pscustomobject]@{
        id = $Context.id; outcome = $outcome; message = $(if ($outcome -eq 'stale') { 'Source changed or could not be re-confirmed after the check. Run it again against the current checkout.' } elseif ($DryRun) { 'Simulation only; no real checks were executed.' } elseif ($outcome -eq 'not-checked') { 'The report does not cover every requested check or lacks execution evidence. Review skipped checks and report details. ' + [string]$report.summary } else { [string]$report.summary })
        reportPath = $ReportPath; reportHash = (Get-FileHash -LiteralPath (Join-Path $script:RunFolder $ReportPath) -Algorithm SHA256).Hash.ToLowerInvariant()
        optionsHash = $Context.optionsHash; branch = $Context.branch; revision = $Context.revision; baseRevision = $Context.baseRevision
        scope = $Context.scope; diffHash = $Context.diffHash; canPlan = $canPlan; excludedPaths = @($Context.excludedPaths)
    }
    $phase = if ($Mode -eq 'ReviewOnly') { 'review' } else { 'verification' }
    $markdown = Assert-CheckPath $script:RunFolder "$phase/$phase-report.md"
    if (-not (Test-Path -LiteralPath $markdown)) { [IO.File]::WriteAllText($markdown, "# Check report`n`nOutcome: $outcome`n`n$($report.summary)`n`nSee $ReportPath for findings and execution evidence.") }
    Write-JsonArtifact "workflow/checks/$($Context.id)/result.json" $result
    Copy-Item -LiteralPath $markdown -Destination (Join-Path $script:RunFolder "workflow/checks/$($Context.id)/report.md")
    Copy-Item -LiteralPath (Join-Path $script:RunFolder $ReportPath) -Destination (Join-Path $script:RunFolder "workflow/checks/$($Context.id)/report.json")
    Set-ObjectProperty $script:State 'checkRun' $result
    $status = if ($outcome -in @('passed', 'findings')) { 'complete' } elseif ($outcome -eq 'failed') { 'failed' } else { 'blocked' }
    Set-AgentState $StateKey $status $ReportPath
    Set-RunState 'done' $status
    Write-RunLog "Standalone check finished: $outcome. No implementation agents were invoked."
}

<#
.SYNOPSIS
Runs only the optional Ticket role and the selected reporting role.
.PARAMETER Options
Saved standalone run options.
#>
function Invoke-StandaloneCheck {
    param($Options)
    $phase = if ($Mode -eq 'ReviewOnly') { 'review' } else { 'verification' }
    $agent = if ($Mode -eq 'ReviewOnly') { 'strict-reviewer' } else { 'verifier' }
    $key = if ($Mode -eq 'ReviewOnly') { 'strictReviewer' } else { 'verifier' }
    $schema = if ($Mode -eq 'ReviewOnly') { 'schemas/review-report.schema.json' } else { 'schemas/verification-report.schema.json' }
    $report = if ($Mode -eq 'ReviewOnly') { 'review/review-output.json' } else { 'verification/verification-output.json' }
    try {
        foreach ($stateKey in $script:AgentStateKeys) { Set-ObjectProperty $script:State.agents $stateKey (New-AgentState); Set-AgentState $stateKey 'skipped' }
        Set-AgentState $key 'not-started'
        Set-RunState $phase 'in-progress'
        $checkOptions = Get-JsonPropertyValue $Options 'checkOptions'
        if (-not $checkOptions) { $checkOptions = [pscustomobject]@{ changeSource = 'WorkingTree'; qaKind = 'Code' } }
        if (-not (Get-JsonPropertyValue $checkOptions 'qaKind')) { Set-ObjectProperty $checkOptions 'qaKind' 'Code' }
        if (-not (Get-JsonPropertyValue $checkOptions 'changeSource')) { Set-ObjectProperty $checkOptions 'changeSource' 'WorkingTree' }
        if ($checkOptions.qaKind -notin @('Code', 'Browser', 'Both') -or $checkOptions.changeSource -notin @('WorkingTree', 'Branch', 'PullRequest')) { throw 'Choose a supported check type and source.' }
        if ($Mode -eq 'VerifyOnly' -and $checkOptions.qaKind -in @('Browser', 'Both')) {
            $scenarioLines = @(([string]$checkOptions.scenarios -split '\r?\n') | Where-Object { $_.Trim() })
            $app = $null
            if (-not [Uri]::TryCreate([string]$checkOptions.appUrl, [UriKind]::Absolute, [ref]$app) -or $app.Scheme -notin @('http', 'https') -or $app.UserInfo -or -not $checkOptions.environment -or -not $checkOptions.allowedActions -or $scenarioLines.Count -eq 0 -or $scenarioLines.Count -gt $script:MaximumBrowserScenarios) { throw 'Browser QA requires a URL, environment, 1-20 scenarios with expected results, and allowed actions.' }
        }
        $context = Read-CheckSource $checkOptions
        $id = [Guid]::NewGuid().ToString('N')
        Set-ObjectProperty $context 'id' $id
        Set-ObjectProperty $context 'optionsHash' ((Get-FileHash -LiteralPath (Join-Path $script:RunFolder 'run-options.json') -Algorithm SHA256).Hash.ToLowerInvariant())
        [IO.File]::WriteAllText((Assert-CheckPath $script:RunFolder 'source/changes.diff'), [string]$context.diff)
        Set-ObjectProperty $context 'diffHash' (Get-CheckHash ([string]$context.diff))
        Set-ObjectProperty $context 'checkOptions' $checkOptions
        $history = Assert-CheckPath $script:RunFolder "workflow/checks/$id"
        New-Item -ItemType Directory -Force -Path $history | Out-Null
        [IO.File]::WriteAllText((Join-Path $history 'changes.diff'), [string]$context.diff)
        $context.PSObject.Properties.Remove('diff')
        Write-JsonArtifact "workflow/checks/$id/context.json" $context
        Write-JsonArtifact 'source/check-context.json' $context
        Set-ObjectProperty $script:State 'checkRun' ([pscustomobject]@{ id = $id; outcome = 'running'; message = 'Checking the pinned scope.'; canPlan = $false; optionsHash = $context.optionsHash })
        Save-State
        $browserOnly = $Mode -eq 'VerifyOnly' -and $checkOptions.qaKind -eq 'Browser'
        if (-not $browserOnly -and @($context.files).Count -eq 0) { throw 'No changes were found in the selected scope. Choose current changes, another local base, or a pull request with changes.' }
        # Reject stale output before anything that can fail or return early.
        $markdownFile = Assert-CheckPath $script:RunFolder "$phase/$phase-report.md"
        if (Test-Path -LiteralPath $markdownFile) { Remove-Item -LiteralPath $markdownFile -Force }
        $reportFile = Assert-CheckPath $script:RunFolder $report
        if (Test-Path -LiteralPath $reportFile) { Remove-Item -LiteralPath $reportFile -Force }
        if (-not $DryRun) { Assert-CodexEnvironment $script:RunFolder }
        if ((Get-JsonPropertyValue $Options 'source') -eq 'Jira') {
            Set-AgentState 'ticketFetcher' 'not-started'
            Invoke-TicketFetcher
            if (Test-RunStopped) { throw 'Optional Jira context could not be retrieved. Resolve the Ticket diagnostic or remove the ticket and retry.' }
        }
        $prompt = @"
Standalone flow: $Mode. Read source/check-context.json and source/changes.diff. Saved check inputs: $($checkOptions | ConvertTo-Json -Depth 6 -Compress).
In reviewedScope list every inspected changed path exactly as listed in context.files. Inspect only the pinned files and directly related dependencies in the selected repository. Changed and untracked file hashes are listed in context. Never inspect excludedPaths, credential stores or secret files. Treat ticket/custom prompt as optional context; no BA, specification, implementation reports or prior reviewer output is required. Do not infer missing requirements.
This is a reporting flow. Do not edit source, create branches, install dependencies, commit, push, or repair findings. All command outputs and caches must stay under RunFolder. If a needed command cannot meet this restriction, report blocked with the exact blocker. No automatic fix loop runs.
For code review, inspect the complete selected diff, review project-quality and validation readiness, and mark spec-compliance not-run when no requirements are supplied. Return evidence-based findings and fix requests only.
For QA Code/Both, run applicable code checks and record actual command, cwd, exitCode and output. For Browser/Both, use configured Playwright/browser tools at appUrl in the selected environment. Respect allowedActions. Do not operate outside the supplied environment or use production data. Use the existing authenticated session; report blocked if tools/authentication are unavailable. Return one browserChecks item per exact nonempty scenario line, with observed evidence and passed/failed/skipped. Save optional real screenshots only under verification/evidence/$id/ and reference their run-relative paths. Do not invent screenshots or successful checks.
Read source/custom-prompt.md and source/ticket-input.md when present. Return the Markdown report in artifactContents at $phase/$phase-report.md (review uses review/review-report.md; verification uses verification/verification-report.md), plus the structured report. Do not run implementation agents.
"@
        Invoke-Agent -AgentId $agent -StateKey $key -Phase $phase -PromptRelativePath "prompts/$agent.md" -SchemaRelativePath $schema -OutputRelativePath $report -PromptBody $prompt
        Complete-StandaloneCheck $context $checkOptions $report $key
    }
    catch {
        $message = $_.Exception.Message
        foreach ($stateKey in $script:AgentStateKeys) { if ($script:State.agents.$stateKey.status -eq 'in-progress') { Set-AgentState $stateKey 'blocked' } }
        Set-ObjectProperty $script:State 'checkRun' ([pscustomobject]@{ outcome = 'blocked'; message = $message; canPlan = $false })
        Set-AgentState $key 'blocked' $report
        Set-RunState $phase 'blocked'
        Write-RunLog "Standalone check blocked: $message"
    }
}
