param(
    [string]$EnvironmentWorkspace = "",
    [string]$EnvironmentRepository = "",
    [string]$EnvironmentCodex = "codex"
)

$script:EnvironmentProbeMarker = "D9_ENVIRONMENT_OK"
$script:EnvironmentProbeTimeoutMilliseconds = 15000
$script:EnvironmentBlocked = "environment-blocked"
$script:EnvironmentReportPath = "logs/environment-readiness.json"

<#
.SYNOPSIS
Runs a bounded diagnostic in the same PowerShell host as the runner, with separate native output streams.
.PARAMETER Command
Fixed command text built from quoted executable paths and arguments.
.PARAMETER Directory
Workspace used for command and configuration resolution.
.OUTPUTS
Exit code and private diagnostic output; callers expose only classified messages.
#>
function Invoke-EnvironmentCommand {
    param([string]$Command, [string]$Directory)

    $process = New-Object Diagnostics.Process
    try {
        $wrapper = "`$ErrorActionPreference = 'Continue'; [Console]::OutputEncoding = [Text.UTF8Encoding]::new(`$false); $Command"
        $encoded = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($wrapper))
        $process.StartInfo = New-Object Diagnostics.ProcessStartInfo
        $process.StartInfo.FileName = (Get-Process -Id $PID).Path
        $process.StartInfo.Arguments = "-NoProfile -NonInteractive -EncodedCommand $encoded"
        $process.StartInfo.WorkingDirectory = $Directory
        $process.StartInfo.UseShellExecute = $false
        $process.StartInfo.CreateNoWindow = $true
        $process.StartInfo.RedirectStandardOutput = $true
        $process.StartInfo.RedirectStandardError = $true
        if (-not $process.Start()) { throw "Cannot start environment check." }
        $stdout = $process.StandardOutput.ReadToEndAsync()
        $stderr = $process.StandardError.ReadToEndAsync()
        if (-not $process.WaitForExit($script:EnvironmentProbeTimeoutMilliseconds)) {
            # Windows PowerShell cannot kill a process tree through Process.Kill(bool).
            & taskkill.exe /PID $process.Id /T /F 2>&1 | Out-Null
            return [pscustomobject]@{ exitCode = -1; output = "probe-timeout" }
        }
        return [pscustomobject]@{ exitCode = $process.ExitCode; output = $stdout.GetAwaiter().GetResult() + $stderr.GetAwaiter().GetResult() }
    }
    catch { return [pscustomobject]@{ exitCode = -1; output = "probe-start-failed" } }
    finally { $process.Dispose() }
}

<#
.SYNOPSIS
Converts private runtime diagnostics into bounded, actionable messages without returning command output or credentials.
.PARAMETER Diagnostic
Captured sandbox or agent diagnostics.
.OUTPUTS
A stable error code and recovery message, or null for an unrelated agent failure.
#>
function Get-CodexEnvironmentFailure {
    param([string]$Diagnostic)

    if ($Diagnostic -match 'os error 32|being used by another process') {
        return [pscustomobject]@{ code = "runtime-file-locked"; detail = "Codex runtime files are in use and sandbox permissions could not be refreshed. Finish other Codex sessions, fully restart Codex, then retry. d9 Flow does not stop unrelated processes." }
    }
    if ($Diagnostic -match '1385|requested logon type') {
        return [pscustomobject]@{ code = "sandbox-logon-policy"; detail = "Windows denied the sandbox logon type (1385). Use a working MXC sandbox or ask IT to provision the legacy sandbox and required logon rights." }
    }
    if ($Diagnostic -match 'approval.*not supported in exec mode|approval request failed') {
        return [pscustomobject]@{ code = "approval-unavailable"; detail = "Codex could not obtain a required approval. Automatic review remains subject to managed policy; check the CLI approval policy and run logs before retrying." }
    }
    if ($Diagnostic -match 'setup refresh|sandbox failed|failed_to_write_file|probe-start-failed') {
        return [pscustomobject]@{ code = "sandbox-setup-failed"; detail = "The configured sandbox could not start or access this workspace. Check Codex sandbox setup and managed permissions, then retry. See logs/environment-readiness.json." }
    }
    if ($Diagnostic -match 'probe-timeout') {
        return [pscustomobject]@{ code = "sandbox-timeout"; detail = "The sandbox readiness check timed out. Resolve sandbox setup or finish other Codex sessions, then retry." }
    }
    return $null
}

<#
.SYNOPSIS
Selects a working sandbox and checks shell startup, repository reads and run-folder writes before any model turn.
.PARAMETER Directory
The actual working directory and only directory where a temporary probe file may be created.
.PARAMETER Repository
Selected project to read, without granting it write access during analysis.
.PARAMETER Executable
Codex CLI used by the runner and status page.
.OUTPUTS
Readiness, safe diagnostics and invocation arguments; global configuration is never modified.
#>
function Get-CodexEnvironmentReadiness {
    param([string]$Directory, [string]$Repository, [string]$Executable = "codex")

    $checkedAt = (Get-Date).ToUniversalTime().ToString("O")
    $directoryPath = [IO.Path]::GetFullPath($Directory)
    $repositoryPath = if ([string]::IsNullOrWhiteSpace($Repository)) { $directoryPath } else { [IO.Path]::GetFullPath($Repository) }
    $quote = { param($value) "'" + ([string]$value).Replace("'", "''") + "'" }
    $cli = & $quote $Executable
    $execHelp = Invoke-EnvironmentCommand -Directory $directoryPath -Command "& $cli exec --help; exit `$LASTEXITCODE"
    $rootHelp = Invoke-EnvironmentCommand -Directory $directoryPath -Command "& $cli --help; exit `$LASTEXITCODE"
    $approvalArguments = @()
    $approvalMode = ""
    if ($execHelp.exitCode -eq 0 -and $execHelp.output -match '\-\-approve-for-me') {
        $approvalArguments = @("exec", "--approve-for-me")
        $approvalMode = "automatic-review"
    }
    elseif ($rootHelp.exitCode -eq 0 -and $rootHelp.output -match '\-\-(?:ask-for-approval|ask-for-approval\s)') {
        # --ask-for-approval is a root option in current Codex CLI releases and
        # therefore must precede the exec subcommand.
        $approvalArguments = @("--ask-for-approval", "never", "exec")
        $approvalMode = "sandbox-only"
    }
    else {
        return [pscustomobject]@{ ready = $false; status = "Blocked"; code = "approval-review-unavailable"; detail = "This runner requires Codex CLI support for either --approve-for-me or --ask-for-approval. Use a compatible CLI permitted by your organization."; checkedAt = $checkedAt; sandbox = ""; approvalMode = ""; approvalArguments = @(); arguments = @() }
    }
    $probePath = Join-Path $directoryPath (".d9-probe-{0}.tmp" -f [Guid]::NewGuid().ToString("N"))
    $shell = & $quote (Get-Process -Id $PID).Path
    $probe = "`$ErrorActionPreference='Stop'; `$probePath=$(& $quote $probePath); try { `$null=[IO.Directory]::EnumerateFileSystemEntries($(& $quote $repositoryPath)).GetEnumerator().MoveNext(); [IO.File]::WriteAllText(`$probePath, '$script:EnvironmentProbeMarker'); if ([IO.File]::ReadAllText(`$probePath) -ne '$script:EnvironmentProbeMarker') { throw 'probe mismatch' }; [IO.File]::Delete(`$probePath); Write-Output '$script:EnvironmentProbeMarker' } catch { [Console]::Error.WriteLine('workspace-access-failed'); exit 1 }"
    $encodedProbe = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($probe))
    $failure = $null
    foreach ($sandbox in @("mxc", "configured")) {
        $configArguments = if ($sandbox -eq "mxc") { @("-c", "windows.sandbox=mxc") } else { @() }
        $quotedConfig = ($configArguments | ForEach-Object { & $quote $_ }) -join " "
        $result = Invoke-EnvironmentCommand -Directory $directoryPath -Command "& $cli $quotedConfig sandbox --include-managed-config --permission-profile :workspace --cd $(& $quote $directoryPath) -- $shell -NoProfile -NonInteractive -EncodedCommand $encodedProbe; exit `$LASTEXITCODE"
        if ($result.exitCode -eq 0 -and $result.output.Split([char[]]"`r`n", [StringSplitOptions]::RemoveEmptyEntries) -contains $script:EnvironmentProbeMarker) {
            $approvalDetail = if ($approvalMode -eq "automatic-review") { "Command approvals use automatic review and remain subject to managed policy." } else { "Interactive approvals are disabled for this unattended run; sandbox and managed policy remain enforced." }
            return [pscustomobject]@{ ready = $true; status = "Ready"; code = ""; detail = "Shell startup, repository listing and temporary workspace write/read/delete succeeded. Sandbox: $sandbox. $approvalDetail"; checkedAt = $checkedAt; sandbox = $sandbox; approvalMode = $approvalMode; approvalArguments = $approvalArguments; arguments = $configArguments }
        }
        $classified = Get-CodexEnvironmentFailure $result.output
        if ($classified) { $failure = $classified }
        if (Test-Path -LiteralPath $probePath -PathType Leaf) { Remove-Item -LiteralPath $probePath -Force }
    }
    if (-not $failure) { $failure = [pscustomobject]@{ code = "workspace-access-failed"; detail = "The sandbox could not read the selected repository or write, read and remove a temporary file in the run folder. Check filesystem and managed permissions." } }
    return [pscustomobject]@{ ready = $false; status = "Blocked"; code = $failure.code; detail = $failure.detail; checkedAt = $checkedAt; sandbox = ""; approvalMode = $approvalMode; approvalArguments = $approvalArguments; arguments = @() }
}

<#
.SYNOPSIS
Captures Codex events and diagnostics independently of PowerShell's native error handling.
.PARAMETER Arguments
Codex arguments, preserved as literal PowerShell strings when invoking its installed shim.
.PARAMETER Prompt
UTF-8 prompt supplied through the child process's standard input.
.PARAMETER StandardOutputPath
JSONL event log, created before starting Codex and readable while the process runs.
.PARAMETER StandardErrorPath
Separate diagnostic log for native warnings and errors.
.OUTPUTS
The child process exit code after both output streams have been drained.
#>
function Invoke-CodexProcess {
    param(
        [Parameter(Mandatory = $true)][string[]]$Arguments,
        [Parameter(Mandatory = $true)][string]$Prompt,
        [Parameter(Mandatory = $true)][string]$StandardOutputPath,
        [Parameter(Mandatory = $true)][string]$StandardErrorPath
    )

    if ($ReadOnlyAnalysis) { return Invoke-ReadOnlyCodexProcess -Arguments $Arguments -Prompt $Prompt -StandardOutputPath $StandardOutputPath -StandardErrorPath $StandardErrorPath }
    $process = New-Object System.Diagnostics.Process
    $stdoutFile = $null
    $stderrFile = $null
    try {
        $stdoutFile = [IO.FileStream]::new($StandardOutputPath, [IO.FileMode]::Create, [IO.FileAccess]::Write, [IO.FileShare]::ReadWrite, 1, $true)
        $stderrFile = [IO.FileStream]::new($StandardErrorPath, [IO.FileMode]::Create, [IO.FileAccess]::Write, [IO.FileShare]::ReadWrite, 1, $true)
        $command = Get-Command -Name $CodexCommand -CommandType Application, ExternalScript -ErrorAction Stop | Select-Object -First 1
        $quotedArguments = (@($command.Source) + $Arguments | ForEach-Object { "'" + $_.Replace("'", "''") + "'" }) -join " "
        $childCommand = @"
`$ErrorActionPreference = 'Continue'
`$ProgressPreference = 'SilentlyContinue'
`$OutputEncoding = New-Object System.Text.UTF8Encoding(`$false)
[Console]::InputEncoding = `$OutputEncoding
[Console]::OutputEncoding = `$OutputEncoding
try {
    `$input | & $quotedArguments 2>&1 | ForEach-Object {
        if (`$_ -is [Management.Automation.ErrorRecord]) {
            [Console]::Error.WriteLine(`$_.ToString())
        }
        else {
            [Console]::Out.WriteLine([string]`$_)
        }
    }
    if (`$null -eq `$LASTEXITCODE) { exit 1 }
    exit `$LASTEXITCODE
}
catch {
    [Console]::Error.WriteLine(`$_.Exception.Message)
    exit 1
}
"@
        $encodedCommand = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($childCommand))
        $process.StartInfo = New-Object System.Diagnostics.ProcessStartInfo
        $process.StartInfo.FileName = (Get-Process -Id $PID).Path
        $process.StartInfo.Arguments = "-NoProfile -NonInteractive -InputFormat Text -OutputFormat Text -EncodedCommand $encodedCommand"
        $process.StartInfo.WorkingDirectory = $SquadRoot
        $process.StartInfo.UseShellExecute = $false
        $process.StartInfo.CreateNoWindow = $true
        $process.StartInfo.RedirectStandardInput = $true
        $process.StartInfo.RedirectStandardOutput = $true
        $process.StartInfo.RedirectStandardError = $true
        if (-not $process.Start()) { throw "Codex process could not be started." }

        $stdoutCopy = $process.StandardOutput.BaseStream.CopyToAsync($stdoutFile)
        $stderrCopy = $process.StandardError.BaseStream.CopyToAsync($stderrFile)
        $promptBytes = [Text.Encoding]::UTF8.GetBytes($Prompt + [Environment]::NewLine)
        $inputError = $null
        try {
            $null = $process.StandardInput.BaseStream.WriteAsync($promptBytes, 0, $promptBytes.Length).GetAwaiter().GetResult()
        }
        catch { $inputError = $_ }
        finally { $process.StandardInput.Close() }
        $process.WaitForExit()
        $null = [Threading.Tasks.Task]::WhenAll([Threading.Tasks.Task[]]@($stdoutCopy, $stderrCopy)).GetAwaiter().GetResult()
        if ($inputError -and $process.ExitCode -eq 0) { throw $inputError }
        return $process.ExitCode
    }
    finally {
        if ($stdoutFile) { $stdoutFile.Dispose() }
        if ($stderrFile) { $stderrFile.Dispose() }
        $process.Dispose()
    }
}

<#
.SYNOPSIS
Validates host-created read-only proof and rejects arbitrary policy or executable selection.
.PARAMETER PolicyPath
Exact attempt-owned policy file created by the trusted supervisor.
.PARAMETER RunFolder
Fresh attempt directory, outside the selected source checkout.
.PARAMETER Executable
Pinned native CLI selected by trusted startup configuration.
.OUTPUTS
Sanitized immutable policy settings for the inner process.
#>
function Assert-ReadOnlyAnalysisPolicy {
    param([string]$PolicyPath, [string]$RunFolder, [string]$Executable)
    $expected = Join-Path $RunFolder "analysis-policy.json"
    if (-not [string]::Equals([IO.Path]::GetFullPath($PolicyPath), [IO.Path]::GetFullPath($expected), [StringComparison]::OrdinalIgnoreCase)) { throw "Read-only policy must belong to the current attempt." }
    $current = $PolicyPath
    while ($current) { if ((Get-Item -LiteralPath $current -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) { throw "Linked read-only policy paths are not allowed." }; $current = Split-Path -Parent $current }
    if ((Get-Item -LiteralPath $PolicyPath).Length -gt 16384) { throw "Read-only policy metadata is too large." }
    $policy = [IO.File]::ReadAllText($PolicyPath) | ConvertFrom-Json
    if ($policy.ready -ne $true -or $policy.cliVersion -cne "0.162.1" -or $policy.authStatus -cne "configured" -or -not [string]::Equals([IO.Path]::GetFullPath([string]$policy.codexPath), [IO.Path]::GetFullPath($Executable), [StringComparison]::OrdinalIgnoreCase)) { throw "The native read-only analysis policy is unavailable or does not match the configured CLI." }
    $arguments = @($policy.isolationArguments)
    $approved = @("project_root_markers=[]", "features.multi_agent=false", "features.apps=false", "features.plugins=false", 'windows.sandbox="mxc"')
    if ($arguments.Count -eq 0 -or $arguments.Count % 2 -ne 0) { throw "Invalid read-only isolation arguments." }
    for ($index = 0; $index -lt $arguments.Count; $index += 2) {
        if ($arguments[$index] -cne "-c" -or $arguments[$index + 1] -cnotin $approved) { throw "Unapproved read-only isolation override." }
    }
    if ("project_root_markers=[]" -cnotin $arguments) { throw "Read-only root-discovery isolation is missing." }
    if ($policy.fixture -eq $true) {
        if (-not (Test-Path -LiteralPath (Join-Path (Split-Path -Parent $Executable) ".d9-test-fake-codex") -PathType Leaf)) { throw "A trusted analysis fixture requires a marked fake CLI." }
    } elseif ("features.multi_agent=false" -cnotin $arguments) { throw "Read-only delegation isolation is missing." }
    return $policy
}

<#
.SYNOPSIS
Runs a fixed native CLI with literal arguments, UTF-8 stdin and independently bounded output streams.
.PARAMETER Arguments
Only arguments built by the constrained standard-analysis runner.
.PARAMETER Prompt
Captured role instructions and supplied task context, sent as data through stdin.
.PARAMETER StandardOutputPath
Owned bounded event log.
.PARAMETER StandardErrorPath
Owned bounded diagnostic log.
.OUTPUTS
The actual native CLI exit code; nonzero exits cannot reuse an artifact.
#>
function Invoke-ReadOnlyCodexProcess {
    param([string[]]$Arguments, [string]$Prompt, [string]$StandardOutputPath, [string]$StandardErrorPath)
    $maximumLogBytes = 1048576
    $bufferBytes = 8192
    $script:ReadOnlyInvocationCount++
    if ($script:ReadOnlyInvocationCount -gt 3 -or -not $script:ReadOnlyPolicy -or $Arguments -contains "--add-dir" -or $Arguments -contains "--approve-for-me" -or $Arguments -contains "--full-auto") { throw "Read-only analysis cannot invoke additional or writable worker stages." }
    $process = [Diagnostics.Process]::new()
    $files = @()
    try {
        $process.StartInfo = [Diagnostics.ProcessStartInfo]::new()
        $process.StartInfo.FileName = $CodexCommand
        $process.StartInfo.WorkingDirectory = $script:RunFolder
        $process.StartInfo.UseShellExecute = $false
        $process.StartInfo.CreateNoWindow = $true
        $process.StartInfo.RedirectStandardInput = $true
        $process.StartInfo.RedirectStandardOutput = $true
        $process.StartInfo.RedirectStandardError = $true
        foreach ($argument in $Arguments) { $process.StartInfo.ArgumentList.Add($argument) }
        foreach ($log in @($StandardOutputPath, $StandardErrorPath)) { $files += [IO.FileStream]::new($log, [IO.FileMode]::CreateNew, [IO.FileAccess]::Write, [IO.FileShare]::ReadWrite) }
        if (-not $process.Start()) { throw "The native analysis CLI could not start." }
        $streams = @(
            @{ input = $process.StandardOutput.BaseStream; output = $files[0]; buffer = [byte[]]::new($bufferBytes); written = 0; done = $false; task = $null },
            @{ input = $process.StandardError.BaseStream; output = $files[1]; buffer = [byte[]]::new($bufferBytes); written = 0; done = $false; task = $null }
        )
        foreach ($stream in $streams) { $stream.task = $stream.input.ReadAsync($stream.buffer, 0, $stream.buffer.Length) }
        $promptBytes = [Text.UTF8Encoding]::new($false).GetBytes($Prompt + [Environment]::NewLine)
        $inputTask = $process.StandardInput.BaseStream.WriteAsync($promptBytes, 0, $promptBytes.Length)
        $inputClosed = $false
        $inputError = $null
        $truncated = $false
        while (-not $inputClosed -or @($streams | Where-Object { -not $_.done }).Count -gt 0) {
            $tasks = [Collections.Generic.List[Threading.Tasks.Task]]::new()
            if (-not $inputClosed) { $tasks.Add($inputTask) }
            foreach ($stream in $streams) { if (-not $stream.done) { $tasks.Add($stream.task) } }
            $null = [Threading.Tasks.Task]::WhenAny($tasks.ToArray()).GetAwaiter().GetResult()
            if (-not $inputClosed -and $inputTask.IsCompleted) {
                try { $null = $inputTask.GetAwaiter().GetResult() } catch { $inputError = $_ }
                finally { $process.StandardInput.Close(); $inputClosed = $true }
            }
            foreach ($stream in $streams) {
                if ($stream.done -or -not $stream.task.IsCompleted) { continue }
                $count = $stream.task.GetAwaiter().GetResult()
                if ($count -eq 0) { $stream.done = $true; continue }
                $retained = [Math]::Min($count, $maximumLogBytes - $stream.written)
                if ($retained -lt $count) { $truncated = $true }
                if ($retained -gt 0) { $stream.output.Write($stream.buffer, 0, $retained); $stream.written += $retained }
                $stream.task = $stream.input.ReadAsync($stream.buffer, 0, $stream.buffer.Length)
            }
        }
        $process.WaitForExit()
        foreach ($file in $files) { $file.Flush() }
        if ($truncated) { Write-RunLog "Native analysis logs were truncated to one MiB per stream; all output was drained." }
        if ($inputError -and $process.ExitCode -eq 0) { throw $inputError }
        return $process.ExitCode
    }
    finally {
        foreach ($file in $files) { $file.Dispose() }
        $process.Dispose()
    }
}

if (-not [string]::IsNullOrWhiteSpace($EnvironmentWorkspace)) {
    Get-CodexEnvironmentReadiness -Directory $EnvironmentWorkspace -Repository $EnvironmentRepository -Executable $EnvironmentCodex | ConvertTo-Json -Depth 5 -Compress
}
