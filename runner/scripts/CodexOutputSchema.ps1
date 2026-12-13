function ConvertTo-CodexStrictSchemaValue {
    param(
        [AllowNull()]$Value
    )

    if ($null -eq $Value) {
        return $null
    }

    if ($Value -is [string]) {
        return $Value
    }

    if ($Value -is [System.Collections.IDictionary]) {
        $result = [ordered]@{}
        foreach ($key in $Value.Keys) {
            if ("$key" -eq "default") {
                continue
            }
            $result["$key"] = ConvertTo-CodexStrictSchemaValue $Value[$key]
        }

        if ($result.Contains("properties") -and $null -ne $result["properties"]) {
            $propertyNames = @($result["properties"].PSObject.Properties | ForEach-Object { $_.Name })
            if ($propertyNames.Count -gt 0) {
                $result["required"] = $propertyNames
            }
        }

        return [pscustomobject]$result
    }

    if ($Value -is [pscustomobject]) {
        $result = [ordered]@{}
        foreach ($property in $Value.PSObject.Properties) {
            if ($property.Name -eq "default") {
                continue
            }
            $result[$property.Name] = ConvertTo-CodexStrictSchemaValue $property.Value
        }

        if ($result.Contains("properties") -and $null -ne $result["properties"]) {
            $propertyNames = @($result["properties"].PSObject.Properties | ForEach-Object { $_.Name })
            if ($propertyNames.Count -gt 0) {
                $result["required"] = $propertyNames
            }
        }

        return [pscustomobject]$result
    }

    if ($Value -is [System.Collections.IEnumerable]) {
        return @($Value | ForEach-Object { ConvertTo-CodexStrictSchemaValue $_ })
    }

    return $Value
}

<#
.SYNOPSIS
Checks strict object constraints locally so unsupported response schemas fail before a model request.
.PARAMETER Value
Converted schema value, including nested properties, definitions and alternatives.
.PARAMETER Path
Schema location used in the actionable validation error.
#>
function Assert-CodexStrictSchemaValue {
    param([AllowNull()]$Value, [string]$Path = "$")

    if ($null -eq $Value -or $Value -is [string]) { return }
    if ($Value -is [pscustomobject]) {
        if ($Value.type -eq "object" -or ($Value.type -is [array] -and $Value.type -contains "object")) {
            if ($Value.additionalProperties -isnot [bool] -or $Value.additionalProperties -ne $false) { throw "Unsupported Codex response schema at $Path : object additionalProperties must be false. Give free-form data an explicit transport shape." }
            $properties = @($Value.properties.PSObject.Properties | ForEach-Object { $_.Name })
            if (-not $Value.PSObject.Properties["properties"] -or -not $Value.PSObject.Properties["required"] -or @($Value.required).Count -ne $properties.Count) { throw "Unsupported Codex response schema at $Path : every declared object field must be required." }
            foreach ($name in $properties) { if ($name -cnotin $Value.required) { throw "Unsupported Codex response schema at $Path : required fields do not match declared properties." } }
        }
        foreach ($property in $Value.PSObject.Properties) { Assert-CodexStrictSchemaValue $property.Value ($Path + "." + $property.Name) }
    }
    elseif ($Value -is [Collections.IEnumerable]) {
        $index = 0
        foreach ($item in $Value) { Assert-CodexStrictSchemaValue $item ($Path + "[" + $index + "]"); $index++ }
    }
}

<#
.SYNOPSIS
Builds an isolated strict response schema without changing the persisted artifact contract.
.PARAMETER SchemaPath
Canonical artifact schema to load.
.PARAMETER OutputFolder
Private diagnostic folder receiving the generated Codex schema.
.PARAMETER NamePrefix
Safe role or attempt identifier used in the output filename.
.PARAMETER GraphMetadataTransport
Represents node and edge metadata as key/valueJson entries only in the graph response schema.
.OUTPUTS
The generated schema path after local strict-object validation.
#>
function New-CodexStrictOutputSchema {
    param(
        [Parameter(Mandatory = $true)][string]$SchemaPath,
        [Parameter(Mandatory = $true)][string]$OutputFolder,
        [Parameter(Mandatory = $true)][string]$NamePrefix,
        [switch]$GraphMetadataTransport
    )

    $schema = [IO.File]::ReadAllText($SchemaPath) | ConvertFrom-Json
    if ($GraphMetadataTransport) {
        $metadata = [pscustomobject]@{
            type = "array"
            items = [pscustomobject]@{
                type = "object"; additionalProperties = $false; required = @("key", "valueJson")
                properties = [pscustomobject]@{ key = [pscustomobject]@{ type = "string" }; valueJson = [pscustomobject]@{ type = "string"; minLength = 1 } }
            }
        }
        foreach ($collection in @("nodes", "edges")) {
            if (-not $schema.properties.$collection.items.properties.PSObject.Properties["metadata"]) { throw "Graph metadata transport requires the canonical node and edge metadata definitions." }
            $schema.properties.$collection.items.properties.metadata = $metadata
        }
    }
    $strictSchema = ConvertTo-CodexStrictSchemaValue $schema
    Assert-CodexStrictSchemaValue $strictSchema
    $safeName = $NamePrefix -replace "[^A-Za-z0-9._-]+", "-"
    $outputPath = Join-Path $OutputFolder "$safeName-output-schema.json"

    New-Item -ItemType Directory -Force -Path $OutputFolder | Out-Null
    [System.IO.File]::WriteAllText($outputPath, ($strictSchema | ConvertTo-Json -Depth 64))
    return $outputPath
}
