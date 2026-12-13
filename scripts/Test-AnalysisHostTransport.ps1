#requires -Version 7.0
<#
.SYNOPSIS
Exercises the host Responses request and bounded reply contract against a disposable loopback peer.
#>
$ErrorActionPreference = 'Stop'
$project = Split-Path -Parent $PSScriptRoot
$module = Import-Module (Join-Path $PSScriptRoot 'lib/AnalysisHostTransport.psm1') -Force -PassThru
$manifest = Join-Path $project 'backend/Cargo.toml'
$fixtureOutput = @(& cargo test --manifest-path $manifest --locked --offline -j 1 --test approvals host_transport_synthetic_fixture -- --exact --nocapture)
if ($LASTEXITCODE -ne 0) { throw 'Could not construct the canonical synthetic fixture.' }
$prefix = 'HOST_TRANSPORT_FIXTURE '
$fixture = @($fixtureOutput | Where-Object { $_.StartsWith($prefix, [StringComparison]::Ordinal) } | ForEach-Object {
    $_.Substring($prefix.Length) | ConvertFrom-Json -AsHashtable
})
if ($fixture.Count -ne 3) { throw 'The test did not produce three exact synthetic stages.' }

<#
.SYNOPSIS
Reports a failed assertion without logging either request or response body.
#>
function Assert-FixtureCondition {
    param([bool]$Condition, [string]$Message)
    if (-not $Condition) { throw $Message }
}

<#
.SYNOPSIS
Checks a specific local failure and rejects an unexpected successful transfer.
#>
function Assert-FixtureFailure {
    param([scriptblock]$Action, [string]$Message)
    $actual = $null
    try { $null = & $Action } catch { $actual = $_.Exception.Message }
    Assert-FixtureCondition ($null -ne $actual -and $actual.StartsWith($Message, [StringComparison]::Ordinal)) ('Expected offline failure: ' + $Message)
}

<#
.SYNOPSIS
Creates a deterministic fake Responses envelope with synthetic self-reported usage.
#>
function New-FixtureResponse {
    param([string]$Text, [long]$InputTokens = 6000, [long]$OutputTokens = 2048)
    return @{
        object = 'response'
        model = 'gpt-6-luna'
        status = 'completed'
        usage = @{ input_tokens = $InputTokens; output_tokens = $OutputTokens }
        output = @(@{ type = 'message'; role = 'assistant'; status = 'completed'; content = @(@{ type = 'output_text'; text = $Text }) })
    }
}

$firstBody = New-AnalysisHostBody $fixture[0].input
$limits = Get-AnalysisHostLimits $firstBody
Assert-FixtureCondition ($limits.inputTokenLimit -eq 6000 -and $limits.outputTokenLimit -eq 2048 -and
    $limits.maximumEstimatedNanos -eq 5322000 -and $null -eq $limits.verifiedProviderInputTokens -and -not $limits.liveDispatchAvailable) 'The offline token policy differs from the approval packet.'
$plan = & $module { Get-AnalysisHostCurlArguments Live 0 1000 }
Assert-FixtureCondition ($plan[0] -ceq '--disable' -and $plan[-1] -ceq 'https://api.openai.com/v1/responses' -and
    '=https' -cin $plan -and '--insecure' -cnotin $plan -and '--location' -cnotin $plan -and
    '%D9_ITEM2_TEST_OPENAI_API_KEY' -cin $plan -and $plan[([array]::IndexOf($plan,'--retry') + 1)] -ceq '0') 'The proposed HTTPS route or its direct transport policy changed.'
$childInfo = & $module { New-AnalysisHostStartInfo (Get-AnalysisHostCurlArguments Offline 1 1000) }
Assert-FixtureCondition ($childInfo.Environment.Count -eq 1 -and $childInfo.Environment.ContainsKey('SystemRoot') -and
    (Test-Path -LiteralPath $childInfo.FileName -PathType Leaf)) 'The fake-provider process inherited an unexpected environment.'
Assert-FixtureFailure { Invoke-AnalysisHostPost Live 0 $firstBody ([DateTimeOffset]::UtcNow.AddSeconds(5)) } 'Live host dispatch is disabled.'
Assert-FixtureFailure { Invoke-AnalysisHostPost Offline 1 $firstBody ([DateTimeOffset]::UtcNow.AddSeconds(-1)) } 'Host dispatch deadline is outside'
Assert-FixtureFailure { New-AnalysisHostBody ('X' * 61441) } 'Host request exceeded the frame limit.'

$cases = [Collections.Generic.List[object]]::new()
foreach ($entry in $fixture) {
    $cases.Add(@{ request = (New-AnalysisHostBody $entry.input); status = 200; response = ((New-FixtureResponse $entry.expected) | ConvertTo-Json -Depth 10 -Compress) })
}
# Keep the peer's counts and requests exact across every negative case.
$cases.Add(@{ request = $firstBody; status = 302; response = '' })
$cases.Add(@{ request = $firstBody; status = 401; response = '{}' })
$cases.Add(@{ request = $firstBody; status = 429; response = '{}' })
$cases.Add(@{ request = $firstBody; status = 200; response = ('X' * 61441) })
$cases.Add(@{ request = $firstBody; status = 200; response = '{"x":' })
$reply = New-FixtureResponse $fixture[0].expected
$reply.model = 'wrong-model'
$cases.Add(@{ request = $firstBody; status = 200; response = ($reply | ConvertTo-Json -Depth 10 -Compress) })
$reply = New-FixtureResponse $fixture[0].expected
$reply.output[0].content[0].type = 'refusal'
$cases.Add(@{ request = $firstBody; status = 200; response = ($reply | ConvertTo-Json -Depth 10 -Compress) })
$reply = New-FixtureResponse $fixture[0].expected
$reply.status = 'incomplete'
$cases.Add(@{ request = $firstBody; status = 200; response = ($reply | ConvertTo-Json -Depth 10 -Compress) })
$cases.Add(@{ request = $firstBody; status = 200; response = ((New-FixtureResponse $fixture[0].expected 6001 2048) | ConvertTo-Json -Depth 10 -Compress) })
$cases.Add(@{ request = $firstBody; status = 200; response = ((New-FixtureResponse $fixture[0].expected 6000 2049) | ConvertTo-Json -Depth 10 -Compress) })
$reply = New-FixtureResponse $fixture[0].expected
$reply.usage.output_tokens = 0.5
$cases.Add(@{ request = $firstBody; status = 200; response = ($reply | ConvertTo-Json -Depth 10 -Compress) })
$cases.Add(@{ request = $firstBody; status = 200; response = '{"object":"response","usage":{"input_tokens":1,"input_tokens":2}}' })
$cases.Add(@{ request = $firstBody; status = 200; response = ((New-FixtureResponse '{"status":"blocked"}') | ConvertTo-Json -Depth 10 -Compress) })

$probe = [Net.Sockets.TcpListener]::new([Net.IPAddress]::Loopback,0)
$probe.Start()
try { $port = $probe.LocalEndpoint.Port } finally { $probe.Stop() }
$peer = [Net.HttpListener]::new()
$peer.Prefixes.Add("http://127.0.0.1:$port/")
$peer.Start()
$job = $null
try {
    $job = Start-ThreadJob -ArgumentList $peer,$cases -ScriptBlock {
        param($Listener, $Cases)
        $ErrorActionPreference = 'Stop'
        $requests = 0
        foreach ($case in $Cases) {
            $context = $Listener.GetContextAsync().WaitAsync([TimeSpan]::FromSeconds(8)).GetAwaiter().GetResult()
            try {
                $request = $context.Request
                if ($request.HttpMethod -cne 'POST' -or $request.RawUrl -cne '/v1/responses' -or
                    $request.Headers['Authorization'] -cne 'Bearer dummy' -or
                    $request.ContentLength64 -ne [Text.Encoding]::UTF8.GetByteCount($case.request)) {
                    throw 'Unexpected fake-provider request shape.'
                }
                $reader = [IO.StreamReader]::new($request.InputStream, [Text.UTF8Encoding]::new($false,$true))
                try {
                    if ($reader.ReadToEnd() -cne $case.request) { throw 'Wire request does not match its exact generated body.' }
                } finally { $reader.Dispose() }
                $requests++
                $body = [Text.Encoding]::UTF8.GetBytes($case.response)
                $context.Response.StatusCode = $case.status
                if ($case.status -eq 302) { $context.Response.RedirectLocation = '/must-not-follow' }
                $context.Response.ContentType = 'application/json'
                $context.Response.ContentLength64 = $body.Length
                $context.Response.OutputStream.Write($body,0,$body.Length)
            } finally { $context.Response.Close() }
        }
        [pscustomobject]@{ requests = $requests }
    }
    $stages = @(Invoke-AnalysisHostFixture $fixture $port)
    Assert-FixtureCondition (($stages.stage -join ',') -ceq 'intake,analysis,assignment') 'The stage order or count changed.'
    foreach ($stage in $stages) {
        Assert-FixtureCondition ($stage.inputTokens -eq 6000 -and $stage.outputTokens -eq 2048) 'Exact token caps were not accepted by the fake response parser.'
        "HOST_STAGE $($stage.stage) requestBytes=$($stage.requestBytes) fakeInputTokens=$($stage.inputTokens) fakeOutputTokens=$($stage.outputTokens)"
    }
    $single = { Invoke-AnalysisHostPost Offline $port $firstBody ([DateTimeOffset]::UtcNow.AddSeconds(6)) }
    foreach ($expected in @(
        'Host POST failed', 'Host POST failed', 'Host POST failed', 'Host POST failed',
        'Host response is invalid JSON.', 'Host response is incomplete', 'Host response did not contain',
        'Host response is incomplete',
        'Host response reported token usage outside', 'Host response reported token usage outside',
        'Host response reported token usage outside', 'Host response is invalid JSON.'
    )) { Assert-FixtureFailure $single $expected }
    Assert-FixtureFailure { Invoke-AnalysisHostFixture $fixture $port } 'Host output did not match'
    $received = Receive-Job $job -Wait -ErrorAction Stop
    Assert-FixtureCondition ($received.requests -eq $cases.Count) 'Unexpected loopback dispatch count.'
    "HOST_RESULT loopbackRequests=$($received.requests) orderedStages=$($stages.Count) caps=6000/2048 exactProviderInputProof=unavailable liveDispatch=disabled"
} finally {
    $peer.Close()
    if ($null -ne $job) { Remove-Job $job -Force }
}
