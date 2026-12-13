#requires -Version 7.0
$ErrorActionPreference = 'Stop'
$parseErrors = $null
$tokens = $null
$ast = [Management.Automation.Language.Parser]::ParseFile(
    (Join-Path $PSScriptRoot 'Start-AgentsTeam.ps1'), [ref]$tokens, [ref]$parseErrors)
if ($parseErrors.Count) { throw 'Runner script contains PowerShell syntax errors.' }
foreach ($name in @('Get-JsonPropertyValue', 'Test-JsonPropertyExists', 'Get-JsonPropertyNames',
        'Resolve-JsonSchemaRef', 'Test-JsonValueType', 'Test-JsonEnumValue', 'Test-JsonSchemaValue')) {
    $definition = $ast.Find({
        param($node)
        $node -is [Management.Automation.Language.FunctionDefinitionAst] -and $node.Name -eq $name
    }, $true)
    if (-not $definition) { throw "Missing validation function $name." }
    Invoke-Expression $definition.Extent.Text
}

$schema = '{"type":"object","additionalProperties":false,"required":["rounds","items"],"properties":{"rounds":{"type":"integer","minimum":2,"maximum":5},"items":{"type":"array","minItems":1,"maxItems":3,"items":{"type":"string"}}}}' | ConvertFrom-Json
foreach ($case in @(
    @{ json = '{"rounds":2,"items":["a"]}'; valid = $true },
    @{ json = '{"rounds":5,"items":["a","b","c"]}'; valid = $true },
    @{ json = '{"rounds":1,"items":["a"]}'; valid = $false },
    @{ json = '{"rounds":6,"items":["a"]}'; valid = $false },
    @{ json = '{"rounds":3,"items":[] }'; valid = $false },
    @{ json = '{"rounds":3,"items":["a","b","c","d"]}'; valid = $false }
)) {
    $value = $case.json | ConvertFrom-Json
    $issues = [Collections.Generic.List[string]]::new()
    Test-JsonSchemaValue -RootSchema $schema -Schema $schema -Value $value -Path '$' -Errors $issues
    if (($issues.Count -eq 0) -ne $case.valid) { throw "Unexpected validation result for $($case.json): $($issues -join ', ')" }
}
Write-Output 'Artifact numeric and array bounds are enforced.'
