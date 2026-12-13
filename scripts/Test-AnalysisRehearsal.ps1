#requires -Version 7.0
<#
.SYNOPSIS
Runs the fixed fake-provider integration test in one disposable Docker worker.
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidatePattern('^sha256:[a-f0-9]{64}$')][string]$ImageId,
    [Parameter(Mandatory)][string]$EvidenceDirectory
)

$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'lib/WorkerDocker.ps1')
$script:workerPolicy.EntryPoint = @('/usr/bin/timeout','--signal=TERM','--kill-after=2s','28s','/worker/d9-flow-analysis-rehearsal','--exact','one_worker_fake_provider_rehearses_both_gates','--nocapture','--test-threads=1')
$entrypointBytes = [Text.Encoding]::UTF8.GetBytes($workerPolicy.EntryPoint -join [char]10)
$script:workerPolicy.ProfileHash = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($entrypointBytes)).ToLowerInvariant()

$evidence = [IO.Path]::GetFullPath($EvidenceDirectory)
Assert-WorkerUnlinkedPath (Split-Path -Parent $evidence)
if (Test-Path -LiteralPath $evidence) { throw 'Use a fresh evidence directory for each rehearsal.' }
New-WorkerPrivateDirectory $evidence
Initialize-WorkerDocker $evidence

$ledger = @{
    containerId = $null
    imageId = $ImageId
    jobId = 'analysis-rehearsal-' + [guid]::NewGuid().ToString('N')
    ownerId = [guid]::NewGuid().ToString('N')
    profileHash = $workerPolicy.ProfileHash
}
$receiptPath = Join-Path $evidence 'identity.json'
$cidFile = Join-Path $evidence 'worker.cid'
Write-WorkerJson $receiptPath $ledger
$filters = @('container','ls','--all','--quiet','--no-trunc',
    '--filter', ('label=' + $workerPolicy.JobLabel + '=' + $ledger.jobId),
    '--filter', ('label=' + $workerPolicy.OwnerLabel + '=' + $ledger.ownerId),
    '--filter', ('label=' + $workerPolicy.PolicyLabel + '=' + $ledger.profileHash))
$receipt = $null
try {
    $arguments = Get-WorkerCreateArguments $ImageId $ledger.jobId $ledger.ownerId $cidFile
    $create = Invoke-WorkerDocker $arguments $workerPolicy.CleanupMilliseconds
    $ledger.containerId = $create.Stdout.Trim()
    if ($ledger.containerId -cnotmatch '^[a-f0-9]{64}$' -or $ledger.containerId -cne ([IO.File]::ReadAllText($cidFile)).Trim()) {
        throw 'The rehearsal container identity does not agree with its CID file.'
    }
    Write-WorkerJson $receiptPath $ledger
    $profile = Assert-WorkerContainerProfile $ledger
    $result = Invoke-WorkerDocker @('start','--attach',$ledger.containerId) $workerPolicy.WorkerMilliseconds -AllowFailure
    if ($result.ExitCode -ne 0 -or $result.TimedOut -or $result.StdoutTruncated -or $result.StderrTruncated) {
        [IO.File]::WriteAllText((Join-Path $evidence 'failure.stdout.txt'), $result.Stdout)
        [IO.File]::WriteAllText((Join-Path $evidence 'failure.stderr.txt'), $result.Stderr)
        throw "The bounded rehearsal failed (exit $($result.ExitCode)). See the evidence directory."
    }
    $measured = @([regex]::Matches($result.Stdout, '(?m)^(?:test one_worker_fake_provider_rehearses_both_gates \.\.\. )?REHEARSAL_PROFILE ([^\r\n]+)\r?$') | ForEach-Object { $_.Groups[1].Value })
    $marker = 'REHEARSAL workers=1 stages=intake,analysis,assignment fakeCalls=3 unauthorizedCalls=0 artifactApproval=artifacts-only realExecution=disabled'
    if ($measured.Count -ne 1 -or @($result.Stdout -split '\r?\n' | Where-Object { $_ -ceq $marker }).Count -ne 1) {
        [IO.File]::WriteAllText((Join-Path $evidence 'failure.stdout.txt'), $result.Stdout)
        [IO.File]::WriteAllText((Join-Path $evidence 'failure.stderr.txt'), $result.Stderr)
        throw 'The worker did not emit one test receipt and one measured containment frame.'
    }
    $canary = Assert-WorkerCanary $measured[0]
    $terminal = Assert-WorkerContainer $ledger
    if ($terminal.State.Running -or $terminal.State.Status -cne 'exited' -or $terminal.State.ExitCode -ne 0 -or $terminal.State.OOMKilled) {
        throw 'The rehearsal did not exit successfully under the reviewed limits.'
    }
    $receipt = [ordered]@{ identity=$ledger; daemonProfile=$profile.HostConfig; measured=$canary; marker=$marker; exitCode=$terminal.State.ExitCode; oomKilled=$terminal.State.OOMKilled; stdout=$result.Stdout; stderr=$result.Stderr }
} finally {
    # Reconcile only this invocation's exact ownership labels, including an ambiguous create response.
    $owned = (Invoke-WorkerDocker $filters $workerPolicy.CleanupMilliseconds).Stdout.Trim()
    if ($owned) {
        if ($owned -cnotmatch '^[a-f0-9]{64}$' -or ($ledger.containerId -cmatch '^[a-f0-9]{64}$' -and $owned -cne $ledger.containerId)) {
            throw 'Rehearsal container discovery failed exact identity reconciliation.'
        }
        $ledger.containerId = $owned
        $container = Assert-WorkerContainer $ledger
        Write-WorkerJson $receiptPath $ledger
        if ($container.State.Running) {
            $null = Invoke-WorkerDocker @('stop','--time','2',$owned) $workerPolicy.CleanupMilliseconds
            $container = Assert-WorkerContainer $ledger
        }
        if ($container.State.Running) { throw 'The owned rehearsal worker has not stopped.' }
        $null = Invoke-WorkerDocker @('rm',$owned) $workerPolicy.CleanupMilliseconds
    }
    if ((Invoke-WorkerDocker $filters $workerPolicy.CleanupMilliseconds).Stdout.Trim()) {
        throw 'Rehearsal container cleanup did not complete.'
    }
}
$receipt['remainingOwnedContainers'] = 0
$receipt | ConvertTo-Json -Depth 12 | Set-Content -LiteralPath (Join-Path $evidence 'receipt.json') -Encoding utf8
$receipt.stdout.Trim()
'Remaining owned containers: 0'
