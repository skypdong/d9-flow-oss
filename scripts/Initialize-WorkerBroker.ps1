#requires -Version 7.0
<#
.SYNOPSIS
Creates a fresh d9 Flow-only pairing capability without starting Docker or changing an app.
.PARAMETER ImageId
Exact reviewed local simulation worker image ID. Image tags are refused.
.PARAMETER PairingDirectory
Private owner-only directory outside the source/build context; defaults to LocalAppData.
.PARAMETER AnalysisFixture
Creates a separate v2 model-free pairing, leaving the v1 default unchanged.
.PARAMETER FixtureScenario
Selects only a compiled deterministic fixture outcome; requires AnalysisFixture.
.OUTPUTS
Sanitized setup paths and next-step instructions. The capability is never printed.
#>
[CmdletBinding()]
param([Parameter(Mandatory)][string]$ImageId, [string]$PairingDirectory = '', [switch]$AnalysisFixture, [ValidateSet('ready','needs-user-input','blocked','no-action-needed','failed')][string]$FixtureScenario = 'ready')
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'lib/WorkerDocker.ps1')
if ($AnalysisFixture) { if (-not $PairingDirectory) { throw 'Supply an explicit separate pairing directory for fixture-only validation.' }; Use-WorkerAnalysisFixture } elseif ($PSBoundParameters.ContainsKey('FixtureScenario')) { throw 'FixtureScenario requires AnalysisFixture.' }
$repositoryRoot = Split-Path -Parent $PSScriptRoot
if ($ImageId -cnotmatch '^sha256:[a-f0-9]{64}$') { throw 'ImageId must be the exact reviewed sha256 worker image ID.' }
$PairingDirectory = Resolve-WorkerPairingDirectory $PairingDirectory $repositoryRoot
New-WorkerPrivateDirectory $PairingDirectory
$pairingPath = Join-Path $PairingDirectory $workerPolicy.PairingFile
if (Test-Path -LiteralPath $pairingPath) { throw 'd9 Flow pairing already exists. This initializer never replaces keys or unlocks broker state.' }
$capabilityBytes = [Security.Cryptography.RandomNumberGenerator]::GetBytes(32)
try {
    $pairing = [ordered]@{ protocolVersion = $workerPolicy.ProtocolVersion; capability = [Convert]::ToHexString($capabilityBytes).ToLowerInvariant(); imageId = $ImageId; profileHash = $workerPolicy.ProfileHash }
    if ($AnalysisFixture) { $pairing.fixtureScenario = $FixtureScenario }
    Write-WorkerJson $pairingPath $pairing $workerPolicy.IdentityLimit -CreateOnly
    [void](Read-WorkerPairing $PairingDirectory)
} finally {
    [Security.Cryptography.CryptographicOperations]::ZeroMemory($capabilityBytes)
    $pairing = $null
}
Write-Output ('Created the private d9 Flow pairing file: ' + $pairingPath)
if ($AnalysisFixture) { Write-Output 'No app or worker was started. Set D9_ANALYSIS_FIXTURE_PAIRING_FILE and the exact D9_ANALYSIS_FIXTURE_APP_IMAGE before explicitly starting compose.analysis-fixture.yaml. Start the broker with -AnalysisFixture and the same separate pairing directory.' } else { Write-Output 'No app or worker was started. Set D9_WORKER_BROKER_PAIRING_FILE to that file path before explicitly starting the separate compose.worker-broker.yaml project.' }
if ($AnalysisFixture) { Write-Output 'The fixture app uses a separate catalog at http://127.0.0.1:5196. Run scripts/Start-WorkerBroker.ps1 -AnalysisFixture -PairingDirectory with the same explicit directory.' } else { Write-Output 'The opt-in app uses a separate catalog at http://127.0.0.1:5196. Start-WorkerBroker.cmd then runs the foreground broker; the current app remains unchanged.' }
