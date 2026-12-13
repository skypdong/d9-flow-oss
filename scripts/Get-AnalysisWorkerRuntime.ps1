#requires -Version 7.6
<#
.SYNOPSIS
Verifies the one approved public Linux Codex archive without host extraction or execution.
.PARAMETER RuntimeContextDirectory
Dedicated outside-source directory containing only the canonical archive for the codex_runtime BuildKit context.
.PARAMETER Download
Explicitly permits fetching the pinned public archive when that directory has no archive. Existing bytes are never replaced.
.PARAMETER SelfTest
Exercises generated archives, paths, HTTP policy and limits without network access or runtime execution.
.OUTPUTS
Bounded JSON inventory, or self-test observations. Redirect inventory output outside RuntimeContextDirectory.
#>
[CmdletBinding()]
param([string]$RuntimeContextDirectory = '', [switch]$Download, [switch]$SelfTest)
$ErrorActionPreference = 'Stop'
$runtime = @{
    MinimumDotNetMajor = 10
    Version = '0.162.1'
    Target = 'x86_64-unknown-linux-musl'
    Name = 'codex-package-x86_64-unknown-linux-musl.tar.gz'
    Url = 'https://github.com/openai/codex/releases/download/rust-v0.162.1/codex-package-x86_64-unknown-linux-musl.tar.gz'
    Sha256 = 'a676f5722aae0d86cbe3764332f08eab1fdd89dc0a300b3ad4ffbf48611fa3e3'
    CompressedLimit = 268435456L
    ExtractedLimit = 1073741824L
    EntryLimit = 10000
    MetadataLimit = 65536
    AllMetadataLimit = 1048576L
    ReportLimit = 1048576
    NameLimit = 512
    BlockBytes = 512
    BufferBytes = 65536
    RedirectLimit = 5
    TimeoutSeconds = 300
}
if ([Environment]::Version.Major -lt $runtime.MinimumDotNetMajor) { throw 'The approved archive verifier requires the existing .NET 10 or newer PowerShell runtime; no runtime will be installed.' }
[void][Reflection.Assembly]::Load('System.Formats.Tar')
$script:runtimeDeadline = [DateTimeOffset]::UtcNow.AddSeconds($runtime.TimeoutSeconds)
$metadataFields = @('layoutVersion','version','target','variant','entrypoint','resourcesDir','pathDir')
$expectedEntries = [ordered]@{
    'bin' = @{ kind = 'directory'; bytes = 0L; mode = 493 }
    'bin/codex' = @{ kind = 'file'; bytes = 294415048L; mode = 493 }
    'bin/codex-code-mode-host' = @{ kind = 'file'; bytes = 74036112L; mode = 493 }
    'codex-package.json' = @{ kind = 'file'; bytes = 205L; mode = 420 }
    'codex-path' = @{ kind = 'directory'; bytes = 0L; mode = 493 }
    'codex-path/rg' = @{ kind = 'file'; bytes = 5408904L; mode = 493 }
    'codex-resources' = @{ kind = 'directory'; bytes = 0L; mode = 493 }
    'codex-resources/bwrap' = @{ kind = 'file'; bytes = 529776L; mode = 493 }
    'codex-resources/voice' = @{ kind = 'directory'; bytes = 0L; mode = 493 }
    'codex-resources/voice/NOTICE.md' = @{ kind = 'file'; bytes = 2403L; mode = 420 }
    'codex-resources/voice/bin' = @{ kind = 'directory'; bytes = 0L; mode = 493 }
    'codex-resources/voice/bin/codex-voice-host' = @{ kind = 'file'; bytes = 65039440L; mode = 493 }
    'codex-resources/voice/lib' = @{ kind = 'directory'; bytes = 0L; mode = 493 }
    'codex-resources/voice/lib/gstreamer-1.0' = @{ kind = 'directory'; bytes = 0L; mode = 493 }
    'codex-resources/voice/lib/gstreamer-1.0/libgstapp.so' = @{ kind = 'file'; bytes = 6488L; mode = 365 }
    'codex-resources/voice/lib/gstreamer-1.0/libgstaudioconvert.so' = @{ kind = 'file'; bytes = 40928L; mode = 365 }
    'codex-resources/voice/lib/gstreamer-1.0/libgstaudioresample.so' = @{ kind = 'file'; bytes = 35120L; mode = 365 }
    'codex-resources/voice/lib/gstreamer-1.0/libgstcoreelements.so' = @{ kind = 'file'; bytes = 473176L; mode = 365 }
    'codex-resources/voice/lib/gstreamer-1.0/libgstopus.so' = @{ kind = 'file'; bytes = 71992L; mode = 365 }
    'codex-resources/voice/lib/gstreamer-1.0/libgstrtp.so' = @{ kind = 'file'; bytes = 739744L; mode = 365 }
    'codex-resources/voice/lib/gstreamer-1.0/libgstrtpmanager.so' = @{ kind = 'file'; bytes = 558104L; mode = 365 }
    'codex-resources/voice/lib/libffi.so.8' = @{ kind = 'file'; bytes = 63112L; mode = 365 }
    'codex-resources/voice/lib/libgio-2.0.so.0' = @{ kind = 'file'; bytes = 2307904L; mode = 365 }
    'codex-resources/voice/lib/libglib-2.0.so.0' = @{ kind = 'file'; bytes = 1480224L; mode = 365 }
    'codex-resources/voice/lib/libgmodule-2.0.so.0' = @{ kind = 'file'; bytes = 15656L; mode = 365 }
    'codex-resources/voice/lib/libgobject-2.0.so.0' = @{ kind = 'file'; bytes = 449600L; mode = 365 }
    'codex-resources/voice/lib/libgstallocators-1.0.so.0' = @{ kind = 'file'; bytes = 30128L; mode = 365 }
    'codex-resources/voice/lib/libgstapp-1.0.so.0' = @{ kind = 'file'; bytes = 105200L; mode = 365 }
    'codex-resources/voice/lib/libgstaudio-1.0.so.0' = @{ kind = 'file'; bytes = 597832L; mode = 365 }
    'codex-resources/voice/lib/libgstbase-1.0.so.0' = @{ kind = 'file'; bytes = 564592L; mode = 365 }
    'codex-resources/voice/lib/libgstnet-1.0.so.0' = @{ kind = 'file'; bytes = 73856L; mode = 365 }
    'codex-resources/voice/lib/libgstpbutils-1.0.so.0' = @{ kind = 'file'; bytes = 316576L; mode = 365 }
    'codex-resources/voice/lib/libgstreamer-1.0.so.0' = @{ kind = 'file'; bytes = 1548568L; mode = 365 }
    'codex-resources/voice/lib/libgstrtp-1.0.so.0' = @{ kind = 'file'; bytes = 209200L; mode = 365 }
    'codex-resources/voice/lib/libgsttag-1.0.so.0' = @{ kind = 'file'; bytes = 268280L; mode = 365 }
    'codex-resources/voice/lib/libgstvideo-1.0.so.0' = @{ kind = 'file'; bytes = 975136L; mode = 365 }
    'codex-resources/voice/lib/libintl.so.8' = @{ kind = 'file'; bytes = 6288L; mode = 365 }
    'codex-resources/voice/lib/libopus.so.0' = @{ kind = 'file'; bytes = 565744L; mode = 365 }
    'codex-resources/voice/lib/libpcre2-8.so.0' = @{ kind = 'file'; bytes = 442424L; mode = 365 }
    'codex-resources/voice/lib/libz.so.1' = @{ kind = 'file'; bytes = 109296L; mode = 365 }
    'codex-resources/voice/licenses' = @{ kind = 'directory'; bytes = 0L; mode = 493 }
    'codex-resources/voice/licenses/LGPL-2.1.txt' = @{ kind = 'file'; bytes = 26431L; mode = 420 }
    'codex-resources/voice/licenses/Opus.txt' = @{ kind = 'file'; bytes = 1945L; mode = 420 }
    'codex-resources/voice/licenses/PCRE2.md' = @{ kind = 'file'; bytes = 4011L; mode = 420 }
    'codex-resources/voice/licenses/libffi.txt' = @{ kind = 'file'; bytes = 1132L; mode = 420 }
    'codex-resources/voice/licenses/proxy-libintl.txt' = @{ kind = 'file'; bytes = 25292L; mode = 420 }
    'codex-resources/voice/licenses/sljit.txt' = @{ kind = 'file'; bytes = 1444L; mode = 420 }
    'codex-resources/voice/licenses/zlib.txt' = @{ kind = 'file'; bytes = 1002L; mode = 420 }
    'codex-resources/voice/manifest.json' = @{ kind = 'file'; bytes = 4768L; mode = 420 }
    'codex-resources/voice/runtime.json' = @{ kind = 'file'; bytes = 13941L; mode = 493 }
    'codex-resources/voice/sources.json' = @{ kind = 'file'; bytes = 4911L; mode = 420 }
    'codex-resources/zsh' = @{ kind = 'directory'; bytes = 0L; mode = 493 }
    'codex-resources/zsh/bin' = @{ kind = 'directory'; bytes = 0L; mode = 493 }
    'codex-resources/zsh/bin/zsh' = @{ kind = 'file'; bytes = 898480L; mode = 493 }
}

<#
.SYNOPSIS
Rejects exhausted work before allocating or reading the next bounded archive portion.
#>
function Assert-RuntimeDeadline {
    if ([DateTimeOffset]::UtcNow -ge $runtimeDeadline) { throw 'Runtime verification exceeded its finite deadline.' }
}

<#
.SYNOPSIS
Rejects filesystem links in the supplied generated artifact path and every existing ancestor.
#>
function Assert-RuntimeUnlinked {
    param([string]$Path)
    $current = [IO.Path]::GetFullPath($Path)
    while ($current) {
        if (Test-Path -LiteralPath $current) {
            $item = Get-Item -LiteralPath $current -Force
            if (($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -or $item.LinkType) { throw 'Linked runtime-cache paths are refused.' }
        }
        $parent = Split-Path -Parent $current
        if ($parent -eq $current) { break }
        $current = $parent
    }
}

<#
.SYNOPSIS
Allows a dedicated local artifact directory outside source trees and named personal-configuration locations.
#>
function Resolve-RuntimeContext {
    param([string]$Path)
    if (-not $Path) { $Path = Join-Path ([Environment]::GetFolderPath('LocalApplicationData')) 'D9Flow/runtime-cache/codex-0.162.1/runtime-context' }
    if ($IsWindows -and $Path.StartsWith('\\',[StringComparison]::Ordinal)) { throw 'Network and device cache paths are refused.' }
    $full = [IO.Path]::GetFullPath($Path).TrimEnd([IO.Path]::DirectorySeparatorChar)
    if ($full -ceq [IO.Path]::GetPathRoot([IO.Path]::GetFullPath($Path)).TrimEnd([IO.Path]::DirectorySeparatorChar)) { throw 'A filesystem root cannot be a dedicated runtime context.' }
    Assert-RuntimeUnlinked $full
    $personal = @('.codex','.config','.docker','docker','.npm','.ssh','.aws','.kube')
    if (@($full -split '[\\/]' | Where-Object { $_.ToLowerInvariant() -in $personal }).Count) { throw 'Personal-configuration directories cannot be runtime caches.' }
    $ancestor = Split-Path -Parent $PSScriptRoot
    while ($ancestor) {
        $isBoundary = (Test-Path -LiteralPath (Join-Path $ancestor 'AGENTS.md')) -or (Test-Path -LiteralPath (Join-Path $ancestor '.git')) -or $ancestor -ceq (Split-Path -Parent $PSScriptRoot)
        if ($isBoundary -and ($full.Equals($ancestor,[StringComparison]::OrdinalIgnoreCase) -or $full.StartsWith($ancestor + [IO.Path]::DirectorySeparatorChar,[StringComparison]::OrdinalIgnoreCase))) { throw 'The runtime cache must be outside source/build workspaces.' }
        $parent = Split-Path -Parent $ancestor
        if ($parent -eq $ancestor) { break }
        $ancestor = $parent
    }
    if (Test-Path -LiteralPath $full) {
        if (-not (Test-Path -LiteralPath $full -PathType Container)) { throw 'Runtime context must be a directory.' }
        $entries = @([IO.Directory]::EnumerateFileSystemEntries($full) | Select-Object -First 2)
        if ($entries.Count -gt 1) { throw 'Named runtime context may contain only the approved archive.' }
        foreach ($entry in $entries) {
            Assert-RuntimeUnlinked $entry
            if ([IO.Path]::GetFileName($entry) -cne $runtime.Name -or -not (Test-Path -LiteralPath $entry -PathType Leaf)) { throw 'Named runtime context contains an unexpected file or directory.' }
        }
    }
    return $full
}

<#
.SYNOPSIS
Normalizes only safe package-relative names; no host destination is ever selected or extracted.
#>
function ConvertTo-RuntimeEntryName {
    param([string]$Name)
    if (-not $Name -or $Name.Length -gt $runtime.NameLimit -or $Name.Contains('\') -or $Name.Contains(':') -or $Name.StartsWith('/') -or $Name -match '[\x00-\x1f\x7f]') { throw 'Unsafe archive entry name.' }
    while ($Name.StartsWith('./',[StringComparison]::Ordinal)) { $Name = $Name.Substring(2) }
    $Name = $Name.TrimEnd('/')
    if (-not $Name -or @($Name.Split('/') | Where-Object { $_ -in @('','..','.') }).Count) { throw 'Unsafe archive entry components.' }
    return $Name
}

<#
.SYNOPSIS
Reads one complete tar header without accepting a truncated end marker.
#>
function Read-RuntimeBlock {
    param([IO.Stream]$Stream, [byte[]]$Buffer)
    $position = 0
    while ($position -lt $Buffer.Length) {
        Assert-RuntimeDeadline
        $count = $Stream.Read($Buffer,$position,$Buffer.Length-$position)
        if (-not $count) { if (-not $position) { return $false }; throw 'Truncated tar header.' }
        $position += $count
    }
    return $true
}

<#
.SYNOPSIS
Consumes bounded declared data without allocating from untrusted header sizes.
#>
function Skip-RuntimeData {
    param([IO.Stream]$Stream, [long]$Length, [byte[]]$Buffer)
    while ($Length -gt 0) {
        Assert-RuntimeDeadline
        $count = $Stream.Read($Buffer,0,[int][Math]::Min($Buffer.Length,$Length))
        if (-not $count) { throw 'Truncated archive data.' }
        $Length -= $count
    }
}

<#
.SYNOPSIS
Bounds raw headers and PAX/long-name metadata before TarReader can parse or allocate extension payloads.
#>
function Test-RuntimeRawTar {
    param([IO.Stream]$Stream, [long]$MaximumBytes, [int]$MaximumEntries)
    $header = [byte[]]::new($runtime.BlockBytes)
    $buffer = [byte[]]::new($runtime.BufferBytes)
    $headers = 0
    $declared = 0L
    $metadata = 0L
    $zeroBlocks = 0
    while (Read-RuntimeBlock $Stream $header) {
        $zero = $header[0] -eq 0
        if ($zero) { foreach ($value in $header) { if ($value) { $zero = $false; break } } }
        if ($zero) {
            $zeroBlocks++
            if ($zeroBlocks -eq 2) { break }
            continue
        }
        if ($zeroBlocks) { throw 'Nonzero header follows a tar end marker.' }
        $headers++
        if ($headers -gt $MaximumEntries -or ($header[124] -band 128)) { throw 'Tar header count or size encoding exceeds the fixed contract.' }
        $sizeText = [Text.Encoding]::ASCII.GetString($header,124,12).Trim([char[]]@(0,32))
        if ($sizeText -cnotmatch '^[0-7]{1,11}$') { throw 'Unsupported tar size field.' }
        $length = [Convert]::ToInt64($sizeText,8)
        $type = [char]$header[156]
        if ($type -in @('x','g','L','K')) {
            if ($length -gt $runtime.MetadataLimit) { throw 'Tar extension metadata exceeds its per-entry bound.' }
            $metadata += $length
            if ($metadata -gt $runtime.AllMetadataLimit) { throw 'Tar extension metadata exceeds its aggregate bound.' }
        } elseif ($type -in @([char]0,'0','5')) {
            $declared += $length
            if ($declared -gt $MaximumBytes) { throw 'Declared archive data exceeds its bound.' }
        } else { throw 'Links, devices, sparse or special archive entries are not present in the pinned manifest and are refused.' }
        Skip-RuntimeData $Stream $length $buffer
        $padding = ($runtime.BlockBytes - ($length % $runtime.BlockBytes)) % $runtime.BlockBytes
        Skip-RuntimeData $Stream $padding $buffer
    }
    if ($zeroBlocks -lt 2) { throw 'Archive has no complete tar end marker.' }
    $trailing = 0L
    while (($count = $Stream.Read($buffer,0,$buffer.Length)) -gt 0) {
        Assert-RuntimeDeadline
        $trailing += $count
        if ($trailing -gt $runtime.AllMetadataLimit) { throw 'Archive trailing data exceeds its bound.' }
        for ($index=0; $index -lt $count; $index++) { if ($buffer[$index]) { throw 'Nonzero payload follows the tar end marker.' } }
    }
    return @{ rawHeaders = $headers; declaredBytes = $declared }
}

<#
.SYNOPSIS
Checks the canonical package metadata without loading or executing its entrypoints or resources.
#>
function Read-RuntimeMetadata {
    param([IO.Stream]$Stream, [long]$Length)
    if ($Length -gt $runtime.MetadataLimit) { throw 'Package metadata exceeds its bound.' }
    $bytes = [byte[]]::new([int]$Length)
    if (-not (Read-RuntimeBlock $Stream $bytes)) { throw 'Package metadata is unavailable.' }
    $text = [Text.UTF8Encoding]::new($false,$true).GetString($bytes)
    $document = [Text.Json.JsonDocument]::Parse($text)
    try {
        if ($document.RootElement.ValueKind -ne [Text.Json.JsonValueKind]::Object) { throw 'Package metadata must be an object.' }
        $names = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
        foreach ($property in $document.RootElement.EnumerateObject()) {
            if (-not $names.Add($property.Name) -or $property.Name -cnotin $metadataFields) { throw 'Duplicate or unknown package metadata field.' }
        }
        if ($names.Count -ne $metadataFields.Count -or $document.RootElement.GetProperty('layoutVersion').ValueKind -ne [Text.Json.JsonValueKind]::Number) { throw 'Package metadata fields are incomplete.' }
        $value = ConvertFrom-Json -InputObject $text -AsHashtable
        if ($value.layoutVersion -ne 1 -or $value.version -cne $runtime.Version -or $value.target -cne $runtime.Target -or $value.variant -cne 'codex' -or $value.entrypoint -cne 'bin/codex' -or $value.resourcesDir -cne 'codex-resources' -or $value.pathDir -cne 'codex-path') { throw 'Package metadata does not match the approved Linux runtime.' }
        return $value
    } finally { $document.Dispose() }
}

<#
.SYNOPSIS
Rechecks the entire immutable archive hash and exact measured manifest before a named-context build may use it.
#>
function Test-RuntimeArchive {
    param([string]$Path, [string]$ExpectedHash, $Manifest, [long]$MaximumCompressed = 268435456L, [long]$MaximumBytes = 1073741824L, [int]$MaximumEntries = 10000)
    Assert-RuntimeDeadline
    Assert-RuntimeUnlinked $Path
    $file = [IO.File]::Open($Path,[IO.FileMode]::Open,[IO.FileAccess]::Read,[IO.FileShare]::Read)
    try {
        if (-not $file.Length -or $file.Length -gt $MaximumCompressed) { throw 'Compressed archive exceeds its bound or is empty.' }
        $hash = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($file)).ToLowerInvariant()
        if ($hash -cne $ExpectedHash) { throw 'Runtime archive SHA-256 does not match; existing bytes will not be replaced.' }
        $file.Position = 0
        $gzip = [IO.Compression.GZipStream]::new($file,[IO.Compression.CompressionMode]::Decompress,$true)
        try { $raw = Test-RuntimeRawTar $gzip $MaximumBytes $MaximumEntries } finally { $gzip.Dispose() }
        $file.Position = 0
        $gzip = [IO.Compression.GZipStream]::new($file,[IO.Compression.CompressionMode]::Decompress,$true)
        $reader = [System.Formats.Tar.TarReader]::new($gzip,$true)
        try {
            $seen = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
            $manifestNames = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
            foreach ($manifestName in $Manifest.Keys) { [void]$manifestNames.Add($manifestName) }
            $entries = [Collections.Generic.List[object]]::new()
            $declared = 0L
            $metadata = $null
            while ($null -ne ($entry = $reader.GetNextEntry($false))) {
                Assert-RuntimeDeadline
                $name = ConvertTo-RuntimeEntryName $entry.Name
                if (-not $seen.Add($name) -or $seen.Count -gt $MaximumEntries) { throw 'Duplicate archive path or entry limit exceeded.' }
                $kind = switch ($entry.EntryType) { Directory { 'directory' }; RegularFile { 'file' }; V7RegularFile { 'file' }; default { throw 'Pinned package has no links or special entries.' } }
                if (-not $manifestNames.Contains($name)) { throw 'Archive contains content outside the exact approved package manifest.' }
                $expected = $Manifest[$name]
                $mode = [int]$entry.Mode
                $declared += $entry.Length
                if ($declared -gt $MaximumBytes -or $kind -cne $expected.kind -or $entry.Length -ne $expected.bytes -or $mode -ne $expected.mode) { throw 'Archive type, size or executable permissions differ from the approved manifest.' }
                if ($name -ceq 'codex-package.json') { $metadata = Read-RuntimeMetadata $entry.DataStream $entry.Length }
                $entries.Add([ordered]@{ path = $name; kind = $kind; bytes = $entry.Length; mode = $mode })
            }
            if ($seen.Count -ne $Manifest.Count -or $null -eq $metadata -or $declared -ne $raw.declaredBytes) { throw 'Package manifest is incomplete or inconsistent.' }
            return [ordered]@{ sha256 = $hash; compressedBytes = $file.Length; entries = $seen.Count; declaredExtractedBytes = $declared; rawHeaders = $raw.rawHeaders; metadata = $metadata; inventory = $entries.ToArray(); hostExtractionOrExecution = $false; providerVerified = $false }
        } finally { $reader.Dispose(); $gzip.Dispose() }
    } finally { $file.Dispose() }
}

<#
.SYNOPSIS
Permits only HTTPS public GitHub artifact redirects without userinfo, custom ports or ambient credentials.
#>
function Assert-RuntimeDownloadUri {
    param([Uri]$Uri)
    if (-not $Uri.IsAbsoluteUri -or $Uri.Scheme -cne 'https' -or $Uri.Port -ne 443 -or $Uri.UserInfo -or $Uri.Fragment -or $Uri.Host -cnotin @('github.com','release-assets.githubusercontent.com','objects.githubusercontent.com')) { throw 'Unapproved public artifact redirect.' }
}

<#
.SYNOPSIS
Creates a direct public client that cannot reuse proxy, default-account or cookie credentials.
#>
function New-RuntimeHttpHandler {
    $handler = [Net.Http.HttpClientHandler]::new()
    $handler.UseProxy = $false
    $handler.UseDefaultCredentials = $false
    $handler.Credentials = $null
    $handler.DefaultProxyCredentials = $null
    $handler.UseCookies = $false
    $handler.AllowAutoRedirect = $false
    return $handler
}

<#
.SYNOPSIS
Downloads only the approved archive to a fresh bounded temporary file outside the named context.
#>
function Receive-RuntimeArchive {
    param([string]$Destination, [ref]$Created)
    $handler = New-RuntimeHttpHandler
    $client = [Net.Http.HttpClient]::new($handler)
    $cancellation = [Threading.CancellationTokenSource]::new([TimeSpan]::FromSeconds($runtime.TimeoutSeconds))
    $response = $null
    $file = $null
    try {
        $uri = [Uri]$runtime.Url
        for ($redirect=0; $redirect -le $runtime.RedirectLimit; $redirect++) {
            Assert-RuntimeDownloadUri $uri
            Assert-RuntimeDeadline
            $request = [Net.Http.HttpRequestMessage]::new([Net.Http.HttpMethod]::Get,$uri)
            try { $response = $client.SendAsync($request,[Net.Http.HttpCompletionOption]::ResponseHeadersRead,$cancellation.Token).GetAwaiter().GetResult() } finally { $request.Dispose() }
            if ([int]$response.StatusCode -in @(301,302,303,307,308)) {
                if ($redirect -eq $runtime.RedirectLimit -or $null -eq $response.Headers.Location) { throw 'Public archive redirect limit exceeded.' }
                $uri = [Uri]::new($uri,$response.Headers.Location)
                $response.Dispose(); $response = $null
                continue
            }
            if ([int]$response.StatusCode -ne 200 -or ($response.Content.Headers.ContentLength -and $response.Content.Headers.ContentLength -gt $runtime.CompressedLimit)) { throw 'Public archive response is unavailable or oversized.' }
            $stream = $response.Content.ReadAsStreamAsync($cancellation.Token).GetAwaiter().GetResult()
            Assert-RuntimeUnlinked $Destination
            $file = [IO.File]::Open($Destination,[IO.FileMode]::CreateNew,[IO.FileAccess]::Write,[IO.FileShare]::None)
            $Created.Value = $true
            $buffer = [byte[]]::new($runtime.BufferBytes)
            $received = 0L
            while (($count = $stream.ReadAsync($buffer,0,$buffer.Length,$cancellation.Token).GetAwaiter().GetResult()) -gt 0) {
                Assert-RuntimeDeadline
                $received += $count
                if ($received -gt $runtime.CompressedLimit) { throw 'Compressed download exceeded its fixed bound.' }
                $file.Write($buffer,0,$count)
            }
            $file.Flush($true)
            return
        }
        throw 'The pinned public archive was not received.'
    } catch { throw 'Pinned public runtime download failed; no fallback URL or unverified archive is accepted.' }
    finally { if ($null -ne $file) { $file.Dispose() }; if ($null -ne $response) { $response.Dispose() }; $client.Dispose(); $handler.Dispose(); $cancellation.Dispose() }
}

<#
.SYNOPSIS
Creates a tiny generated gzip/tar fixture without extracting or executing any payload.
#>
function New-RuntimeFixture {
    param([string]$Path, $Specifications)
    $file = [IO.File]::Open($Path,[IO.FileMode]::CreateNew,[IO.FileAccess]::Write,[IO.FileShare]::None)
    $gzip = [IO.Compression.GZipStream]::new($file,[IO.Compression.CompressionLevel]::Fastest,$true)
    $writer = [System.Formats.Tar.TarWriter]::new($gzip,[System.Formats.Tar.TarEntryFormat]::Pax,$true)
    try {
        foreach ($specification in $Specifications) {
            $type = switch ($specification.kind) { directory { [System.Formats.Tar.TarEntryType]::Directory }; symlink { [System.Formats.Tar.TarEntryType]::SymbolicLink }; hardlink { [System.Formats.Tar.TarEntryType]::HardLink }; fifo { [System.Formats.Tar.TarEntryType]::Fifo }; default { [System.Formats.Tar.TarEntryType]::RegularFile } }
            if ($specification.pax) {
                $attributes = [Collections.Generic.List[Collections.Generic.KeyValuePair[string,string]]]::new()
                $attributes.Add([Collections.Generic.KeyValuePair[string,string]]::new('comment',$specification.pax))
                $entry = [System.Formats.Tar.PaxTarEntry]::new($type,$specification.name,$attributes)
            } else { $entry = [System.Formats.Tar.PaxTarEntry]::new($type,$specification.name) }
            $entry.Mode = [IO.UnixFileMode]$specification.mode
            $data = $null
            try {
                if ($specification.kind -ceq 'file') {
                    $data = [IO.MemoryStream]::new([Text.Encoding]::UTF8.GetBytes([string]$specification.content))
                    $entry.DataStream = $data
                }
                if ($specification.kind -in @('symlink','hardlink')) { $entry.LinkName = $specification.target }
                $writer.WriteEntry($entry)
            } finally { if ($null -ne $data) { $data.Dispose() } }
        }
    } finally { $writer.Dispose(); $gzip.Dispose(); $file.Dispose() }
}

<#
.SYNOPSIS
Builds an expected fixture manifest independently from the archive reader under test.
#>
function Get-RuntimeFixtureManifest {
    param($Specifications)
    $manifest = [ordered]@{}
    foreach ($specification in $Specifications) {
        $manifest[$specification.name] = @{ kind = $specification.kind; bytes = [Text.Encoding]::UTF8.GetByteCount([string]$specification.content); mode = $specification.mode }
    }
    return $manifest
}

<#
.SYNOPSIS
Requires an explicit refusal from a generated invalid fixture without exposing payload contents.
#>
function Assert-RuntimeRefusal {
    param([scriptblock]$Action)
    $refused = $false
    try { [void](& $Action) } catch { $refused = $true }
    if (-not $refused) { throw 'A generated invalid runtime fixture was accepted.' }
}

<#
.SYNOPSIS
Exercises artifact guards with generated public-shape data only; no network, personal cache or executable is used.
#>
function Invoke-RuntimeSelfTest {
    $name = 'd9-runtime-selftest-' + [Guid]::NewGuid().ToString('N')
    $root = Join-Path ([IO.Path]::GetTempPath()) $name
    Assert-RuntimeUnlinked $root
    [void][IO.Directory]::CreateDirectory($root)
    $junction = Join-Path $root 'linked'
    $checks = [Collections.Generic.List[string]]::new()
    try {
        $metadata = [ordered]@{ layoutVersion = 1; version = $runtime.Version; target = $runtime.Target; variant = 'codex'; entrypoint = 'bin/codex'; resourcesDir = 'codex-resources'; pathDir = 'codex-path' } | ConvertTo-Json -Compress
        $specs = @(
            @{ name='bin'; kind='directory'; mode=493; content='' },
            @{ name='bin/codex'; kind='file'; mode=493; content='generated fixture, never executed' },
            @{ name='bin/codex-code-mode-host'; kind='file'; mode=493; content='generated fixture' },
            @{ name='codex-path'; kind='directory'; mode=493; content='' },
            @{ name='codex-path/rg'; kind='file'; mode=493; content='generated fixture' },
            @{ name='codex-resources'; kind='directory'; mode=493; content='' },
            @{ name='codex-resources/bwrap'; kind='file'; mode=493; content='generated fixture' },
            @{ name='codex-package.json'; kind='file'; mode=420; content=$metadata }
        )
        $manifest = Get-RuntimeFixtureManifest $specs
        $valid = Join-Path $root 'valid.tar.gz'
        New-RuntimeFixture $valid $specs
        $hash = (Get-FileHash -LiteralPath $valid -Algorithm SHA256).Hash.ToLowerInvariant()
        $proof = Test-RuntimeArchive $valid $hash $manifest
        if ($proof.entries -ne $specs.Count -or $proof.hostExtractionOrExecution) { throw 'The valid generated manifest was not accepted exactly.' }
        $checks.Add('PASS: a generated canonical package is inventoried without extraction or execution.')

        Assert-RuntimeRefusal { Test-RuntimeArchive $valid ('0' * 64) $manifest }
        Assert-RuntimeRefusal { Test-RuntimeArchive $valid $hash $manifest -MaximumCompressed 1 }
        Assert-RuntimeRefusal { Test-RuntimeArchive $valid $hash $manifest -MaximumBytes 1 }
        Assert-RuntimeRefusal { Test-RuntimeArchive $valid $hash $manifest -MaximumEntries 1 }
        $checks.Add('PASS: wrong hashes and compressed, declared-size and entry-count limits fail closed.')

        foreach ($unsafe in @('../outside','/absolute','C:/drive','bin/../codex','bin\codex','bin//codex')) {
            Assert-RuntimeRefusal { ConvertTo-RuntimeEntryName $unsafe }
        }
        $duplicate = Join-Path $root 'duplicate.tar.gz'
        New-RuntimeFixture $duplicate ($specs + @($specs[1]))
        $duplicateHash = (Get-FileHash -LiteralPath $duplicate -Algorithm SHA256).Hash.ToLowerInvariant()
        Assert-RuntimeRefusal { Test-RuntimeArchive $duplicate $duplicateHash $manifest }
        $extra = Join-Path $root 'extra-executable.tar.gz'
        New-RuntimeFixture $extra ($specs + @(@{ name='bin/unexpected'; kind='file'; mode=493; content='never executed' }))
        $extraHash = (Get-FileHash -LiteralPath $extra -Algorithm SHA256).Hash.ToLowerInvariant()
        Assert-RuntimeRefusal { Test-RuntimeArchive $extra $extraHash $manifest }
        $caseSpecs = @($specs | ForEach-Object { $_.Clone() })
        $caseSpecs[1].name = 'bin/Codex'
        $casePath = Join-Path $root 'changed-case.tar.gz'
        New-RuntimeFixture $casePath $caseSpecs
        $caseHash = (Get-FileHash -LiteralPath $casePath -Algorithm SHA256).Hash.ToLowerInvariant()
        Assert-RuntimeRefusal { Test-RuntimeArchive $casePath $caseHash $manifest }
        $checks.Add('PASS: absolute/traversing/ambiguous names, duplicates, changed path case and unexpected executable content are refused.')

        foreach ($kind in @('symlink','hardlink','fifo')) {
            $path = Join-Path $root ($kind + '.tar.gz')
            New-RuntimeFixture $path ($specs + @(@{ name='bin/link'; kind=$kind; mode=493; target='../../outside'; content='' }))
            $linkHash = (Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash.ToLowerInvariant()
            Assert-RuntimeRefusal { Test-RuntimeArchive $path $linkHash $manifest }
        }
        $dangling = Join-Path $root 'dangling.tar.gz'
        New-RuntimeFixture $dangling ($specs + @(@{ name='bin/dangling'; kind='symlink'; mode=493; target='missing'; content='' }))
        $danglingHash = (Get-FileHash -LiteralPath $dangling -Algorithm SHA256).Hash.ToLowerInvariant()
        Assert-RuntimeRefusal { Test-RuntimeArchive $dangling $danglingHash $manifest }
        $checks.Add('PASS: escaping/dangling links, hard links and special devices are rejected for the link-free pinned layout.')

        $pax = Join-Path $root 'oversized-pax.tar.gz'
        $large = @(@{ name='bin/codex'; kind='file'; mode=493; content='fixture'; pax=('x' * ($runtime.MetadataLimit + 1)) })
        New-RuntimeFixture $pax $large
        $paxHash = (Get-FileHash -LiteralPath $pax -Algorithm SHA256).Hash.ToLowerInvariant()
        Assert-RuntimeRefusal { Test-RuntimeArchive $pax $paxHash $manifest }
        $malformed = Join-Path $root 'truncated.tar.gz'
        [IO.File]::WriteAllBytes($malformed,[byte[]]@(31,139,8,0))
        $badHash = (Get-FileHash -LiteralPath $malformed -Algorithm SHA256).Hash.ToLowerInvariant()
        Assert-RuntimeRefusal { Test-RuntimeArchive $malformed $badHash $manifest }
        $checks.Add('PASS: oversized extension metadata is refused before TarReader, and truncated gzip/tar data is rejected.')

        $changed = @($specs | ForEach-Object { $_.Clone() })
        $changed[-1].content = $metadata.Replace('0.162.1','0.0.0')
        $wrongMetadata = Join-Path $root 'wrong-metadata.tar.gz'
        New-RuntimeFixture $wrongMetadata $changed
        $wrongManifest = Get-RuntimeFixtureManifest $changed
        $wrongHash = (Get-FileHash -LiteralPath $wrongMetadata -Algorithm SHA256).Hash.ToLowerInvariant()
        Assert-RuntimeRefusal { Test-RuntimeArchive $wrongMetadata $wrongHash $wrongManifest }
        foreach ($variant in @('unknown','duplicate')) {
            $changed = @($specs | ForEach-Object { $_.Clone() })
            $addition = if ($variant -ceq 'unknown') { ',"unknown":true}' } else { ',"version":"0.162.1"}' }
            $changed[-1].content = $metadata.Substring(0,$metadata.Length-1) + $addition
            $path = Join-Path $root ('metadata-' + $variant + '.tar.gz')
            New-RuntimeFixture $path $changed
            $changedManifest = Get-RuntimeFixtureManifest $changed
            $changedHash = (Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash.ToLowerInvariant()
            Assert-RuntimeRefusal { Test-RuntimeArchive $path $changedHash $changedManifest }
        }
        $checks.Add('PASS: package metadata must retain the exact approved version, target, variant and canonical layout.')

        Assert-RuntimeRefusal { Resolve-RuntimeContext ([IO.Path]::GetPathRoot($root)) }
        Assert-RuntimeRefusal { Resolve-RuntimeContext (Join-Path (Split-Path -Parent $PSScriptRoot) 'runtime-cache') }
        Assert-RuntimeRefusal { Resolve-RuntimeContext (Join-Path $root '.codex/runtime-cache') }
        $context = Join-Path $root 'runtime-context'
        [void][IO.Directory]::CreateDirectory($context)
        [IO.File]::WriteAllText((Join-Path $context 'unrelated.txt'),'generated')
        Assert-RuntimeRefusal { Resolve-RuntimeContext $context }
        if ($IsWindows) {
            [void](New-Item -ItemType Junction -Path $junction -Target $context)
            try { Assert-RuntimeRefusal { Resolve-RuntimeContext $junction } } finally { Remove-Item -LiteralPath $junction -Force }
        }
        $checks.Add('PASS: source/personal configuration caches, unrelated context files and linked cache ancestors are refused.')

        $handler = New-RuntimeHttpHandler
        try {
            if ($handler.UseProxy -or $handler.UseDefaultCredentials -or $null -ne $handler.Credentials -or $null -ne $handler.DefaultProxyCredentials -or $handler.UseCookies -or $handler.AllowAutoRedirect) { throw 'Ambient HTTP credentials or redirects were enabled.' }
        } finally { $handler.Dispose() }
        Assert-RuntimeDownloadUri ([Uri]$runtime.Url)
        foreach ($uri in @('http://github.com/runtime','https://user@github.com/runtime','https://github.com:444/runtime','https://github.com.evil/runtime','https://example.com/runtime')) {
            Assert-RuntimeRefusal { Assert-RuntimeDownloadUri ([Uri]$uri) }
        }
        $checks.Add('PASS: direct public HTTPS transport disables proxy/default credentials/cookies and refuses unapproved redirect authorities.')
        $checks.ToArray() | ForEach-Object { Write-Output $_ }
        Write-Output 'PASS: 8 runtime archive/cache self-test groups; no network, host extraction, executable or credential operation.'
    } finally {
        $full = [IO.Path]::GetFullPath($root)
        if ($full -cne [IO.Path]::GetFullPath((Join-Path ([IO.Path]::GetTempPath()) $name)) -or (Split-Path -Leaf $full) -cnotmatch '^d9-runtime-selftest-[a-f0-9]{32}$') { throw 'Generated runtime fixture cleanup target changed.' }
        if (Test-Path -LiteralPath $junction) { Remove-Item -LiteralPath $junction -Force }
        Assert-RuntimeUnlinked $full
        if (Test-Path -LiteralPath $full) { Remove-Item -LiteralPath $full -Recurse -Force }
    }
}

try {
    if ($SelfTest) { Invoke-RuntimeSelfTest; exit 0 }
    $context = Resolve-RuntimeContext $RuntimeContextDirectory
    $archive = Join-Path $context $runtime.Name
    if (-not (Test-Path -LiteralPath $archive)) {
        if (-not $Download) { throw 'Pinned runtime is not cached. Explicit -Download is required; no network operation was performed.' }
        [void][IO.Directory]::CreateDirectory($context)
        Assert-RuntimeUnlinked $context
        $temporary = Join-Path (Split-Path -Parent $context) ('d9-runtime-' + [Guid]::NewGuid().ToString('N') + '.tmp')
        $temporaryOwned = $false
        try {
            Receive-RuntimeArchive $temporary ([ref]$temporaryOwned)
            [void](Test-RuntimeArchive $temporary $runtime.Sha256 $expectedEntries)
            [IO.File]::Move($temporary,$archive,$false)
            [IO.File]::SetAttributes($archive,([IO.File]::GetAttributes($archive) -bor [IO.FileAttributes]::ReadOnly))
        } finally { if ($temporaryOwned -and (Test-Path -LiteralPath $temporary)) { Assert-RuntimeUnlinked $temporary; Remove-Item -LiteralPath $temporary -Force } }
    }
    [void](Resolve-RuntimeContext $context)
    $inventory = Test-RuntimeArchive $archive $runtime.Sha256 $expectedEntries
    $inventory.contextDirectory = $context
    $inventory.archiveName = $runtime.Name
    $inventory.version = $runtime.Version
    $inventory.contextName = 'codex_runtime'
    $json = $inventory | ConvertTo-Json -Depth 12
    if ([Text.Encoding]::UTF8.GetByteCount($json) -gt $runtime.ReportLimit) { throw 'Runtime inventory report exceeded its bound.' }
    Write-Output $json
} catch {
    if ($SelfTest) { Write-Error ('Generated runtime self-test failed: ' + $_.Exception.Message) -ErrorAction Continue }
    else { Write-Error ('Approved runtime verification failed: ' + $_.Exception.Message) -ErrorAction Continue }
    exit 1
}
