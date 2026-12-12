#requires -Version 7
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Engine,
    [ValidatePattern('^[A-Za-z]$')][string[]]$Drives = @('Q','D'),
    [ValidateRange(1,20)][int]$Rounds = 1,
    [Parameter(Mandatory)][string]$Report
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
$binary = (Get-Item -LiteralPath $Engine).FullName
$reportPath = [IO.Path]::GetFullPath($Report)
if (Test-Path -LiteralPath $reportPath) { throw "Report already exists: $reportPath" }

# Query all four raw 100 ns timestamps before opening any destination stream for hashing.
if (-not ('AtlasMetadataProbe' -as [type])) {
    Add-Type -Path (Join-Path $PSScriptRoot 'NtfsBasicInfo.cs')
}

function Read-Streams([string]$Path) {
    $streams = [ordered]@{}
    foreach ($stream in (Get-Item -LiteralPath $Path -Force -Stream '*' | Sort-Object Stream -CaseSensitive)) {
        $streamPath = if ($stream.Stream -ceq ':$DATA') { $Path } else { $Path + ':' + $stream.Stream }
        $handle = [IO.File]::OpenRead($streamPath)
        try {
            $streams.Add($stream.Stream, [ordered]@{
                length = $handle.Length
                sha256 = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($handle))
            })
        } finally { $handle.Dispose() }
    }
    return $streams
}

function Set-Sample([string]$Source, [string]$Name, [int]$Index, [uint32]$Attributes, [hashtable]$Named) {
    $path = Join-Path $Source $Name
    foreach ($entry in $Named.GetEnumerator()) {
        [IO.File]::WriteAllBytes($path + ':' + $entry.Key, $entry.Value)
    }
    # Read source hashes before stamping access time. Confirm the fixture itself really contains every ADS.
    $streams = Read-Streams $path
    if ($streams.Count -ne 1 + $Named.Count -or -not $streams.Contains(':$DATA')) {
        throw "Incomplete source stream list on $Name"
    }
    foreach ($entry in $Named.GetEnumerator()) {
        $hash = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData([byte[]]$entry.Value))
        if (-not $streams.Contains($entry.Key) -or $streams[$entry.Key].sha256 -cne $hash) {
            throw "Invalid fixture ADS $($entry.Key) on $Name"
        }
    }
    $wanted = [AtlasMetadataProbe+Basic]::new()
    $wanted.CreationTime = 132223104001234567L + $Index
    $wanted.LastAccessTime = 132274944007654321L + $Index
    $wanted.LastWriteTime = 132249024003579135L + $Index
    $wanted.ChangeTime = 132300864009753197L + $Index
    $wanted.FileAttributes = $Attributes
    [AtlasMetadataProbe]::Set($path, $wanted)
    $actual = [AtlasMetadataProbe]::Read($path)
    foreach ($field in $wanted.PSObject.Properties.Name) {
        if ($wanted.$field -ne $actual.$field) { throw "Fixture $Name did not accept $field" }
    }
    return [ordered]@{ basic = $actual; streams = $streams }
}

$observations = [Collections.Generic.List[object]]::new()
$problems = [Collections.Generic.List[string]]::new()
$results = [ordered]@{
    started = [DateTimeOffset]::Now.ToString('o'); complete = $false
    engineSha256 = (Get-FileHash -LiteralPath $binary).Hash
    timestampUnit = 'Windows FILETIME, 100 ns'
    changeTime = 'NTFS metadata-change timestamp, compared after publication and handle close'
    observations = $observations; failures = $problems
}
try {
    foreach ($round in 1..$Rounds) {
        foreach ($letter in $Drives) {
            $drive = [IO.DriveInfo]::new($letter)
            if ($drive.DriveFormat -ne 'NTFS') { throw "$letter is not NTFS." }
            foreach ($verify in @($true, $false)) {
                $leaf = 'Atlas-ntfs-check-' + [guid]::NewGuid().ToString('N')
                $root = [IO.Path]::GetFullPath((Join-Path $drive.RootDirectory.FullName $leaf))
                $null = New-Item -ItemType Directory -Path $root
                try {
                    $source = (New-Item -ItemType Directory -Path (Join-Path $root 'source')).FullName
                    $dest = (New-Item -ItemType Directory -Path (Join-Path $root 'dest')).FullName
                    $repoText = (Get-Item -LiteralPath (Join-Path $PSScriptRoot '../../README.md')).FullName
                    [IO.File]::WriteAllBytes((Join-Path $source 'README.md'), [IO.File]::ReadAllBytes($repoText))
                    $where = Join-Path ([Environment]::SystemDirectory) 'where.exe'
                    [IO.File]::WriteAllBytes((Join-Path $source 'where.exe'), [IO.File]::ReadAllBytes($where))
                    [IO.File]::WriteAllBytes((Join-Path $source 'empty.dat'), [byte[]]@())
                    $large = [byte[]]::new(270337)
                    [Random]::new(173).NextBytes($large)
                    $expected = [ordered]@{
                        'README.md' = Set-Sample $source 'README.md' 1 ([uint32][IO.FileAttributes]'ReadOnly, Hidden, Archive') @{
                            'Zone.Identifier' = [Text.Encoding]::UTF8.GetBytes("[ZoneTransfer]`r`nZoneId=3`r`n")
                            'empty' = [byte[]]@()
                        }
                        'where.exe' = Set-Sample $source 'where.exe' 2 ([uint32][IO.FileAttributes]'System, Archive, Temporary, NotContentIndexed') @{
                            '资料-β' = $large
                            'binary' = [byte[]]@(0,255,1,42,0,128)
                        }
                        'empty.dat' = Set-Sample $source 'empty.dat' 3 ([uint32][IO.FileAttributes]::Normal) @{ 'payload' = [byte[]]@(0,5,0,4) }
                    }
                    $arguments = @('copy', $source, $dest, '--sibling')
                    if ($verify) { $arguments += '--verify' }
                    foreach ($name in $expected.Keys) {
                        $expected[$name].basic = [AtlasMetadataProbe]::Read((Join-Path $source $name))
                    }
                    $published = Join-Path $dest 'source'
                    $destinationPaths = [ordered]@{}
                    foreach ($name in $expected.Keys) { $destinationPaths[$name] = Join-Path $published $name }
                    $launched = [DateTime]::UtcNow.ToFileTimeUtc()
                    $stdout = & $binary @arguments
                    $returned = [DateTime]::UtcNow.ToFileTimeUtc()
                    if ($LASTEXITCODE -ne 0) { throw "Atlas exited $LASTEXITCODE on $letter (verify=$verify): $stdout" }
                    # Capture the entire destination at return. Even a hash of a different stream
                    # can trigger another process to inspect the directory on an access-tracked volume.
                    $destinationBasic = [ordered]@{}
                    $sourceAfter = [ordered]@{}
                    foreach ($name in $expected.Keys) {
                        try { $destinationBasic[$name] = [AtlasMetadataProbe]::Read($destinationPaths[$name]) }
                        catch { $problems.Add("$letter round=$round verify=$verify could not inspect $name : $_") }
                    }
                    $captured = [DateTime]::UtcNow.ToFileTimeUtc()
                    foreach ($name in $expected.Keys) { $sourceAfter[$name] = [AtlasMetadataProbe]::Read((Join-Path $source $name)) }
                    $job = ($stdout -join [Environment]::NewLine) | ConvertFrom-Json
                    $tag = "$letter round=$round verify=$verify"
                    $files = [ordered]@{}
                    $observations.Add([ordered]@{ round=$round; drive=$letter; verify=$verify; job=$job; files=$files
                        launched=$launched; returned=$returned; captured=$captured })
                    if ($job.errors -ne 0 -or $job.skipped -ne 0 -or $job.files -ne $expected.Count -or
                        $job.siblingFiles -ne $expected.Count -or $job.nativeFiles -ne 0) {
                        $problems.Add("$tag unexpected job counters: $($stdout -join ' ')")
                    }
                    foreach ($name in $expected.Keys) {
                        $path = $destinationPaths[$name]
                        if (-not $destinationBasic.Contains($name)) { continue }
                        $before = $expected[$name]
                        $after = $destinationBasic[$name]
                        $streams = Read-Streams $path
                        $files[$name] = [ordered]@{
                            sourceBasic=$before.basic; sourceBasicAfterCopy=$sourceAfter[$name]
                            destinationBasic=$after; changeTimeMatched=($before.basic.ChangeTime -eq $after.ChangeTime)
                            sourceStreams=$before.streams; destinationStreams=$streams
                        }
                        foreach ($field in @('CreationTime','LastAccessTime','LastWriteTime','ChangeTime','FileAttributes')) {
                            if ($before.basic.$field -ne $after.$field) { $problems.Add("$tag $name $field mismatch") }
                        }
                        $keys = @($before.streams.Keys)
                        if (Compare-Object $keys @($streams.Keys) -CaseSensitive) { $problems.Add("$tag $name stream name mismatch") }
                        foreach ($key in $keys) {
                            if (-not $streams.Contains($key) -or $before.streams[$key].length -ne $streams[$key].length -or
                                $before.streams[$key].sha256 -cne $streams[$key].sha256) {
                                $problems.Add("$tag $name stream '$key' length or SHA-256 mismatch")
                            }
                        }
                    }
                    $names = @(Get-ChildItem -LiteralPath $published -Force | ForEach-Object Name)
                    if (Compare-Object @($expected.Keys) $names -CaseSensitive) { $problems.Add("$tag unexpected directory contents") }
                } finally {
                    if ([IO.Path]::GetDirectoryName($root) -ne $drive.RootDirectory.FullName -or
                        [IO.Path]::GetFileName($root) -cne $leaf -or $leaf -cnotmatch '^Atlas-ntfs-check-[a-f0-9]{32}$') {
                        throw "Unsafe cleanup path $root"
                    }
                    Remove-Item -LiteralPath $root -Recurse -Force
                }
            }
        }
    }
    $results.complete = $true
} catch {
    $problems.Add($_.Exception.Message)
    throw
} finally {
    $results | ConvertTo-Json -Depth 12 | Set-Content -LiteralPath $reportPath -Encoding utf8
}
if ($problems.Count) { throw ($problems -join [Environment]::NewLine) }
Write-Output "Passed $($observations.Count) NTFS metadata jobs. Report: $reportPath"
