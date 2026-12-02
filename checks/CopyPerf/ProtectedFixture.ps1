# Extra checks for the protected resident comparison. All file operations target the generated mixed fixture.
if (-not ('AtlasMetadataProbe' -as [type])) { Add-Type -Path (Join-Path $PSScriptRoot 'NtfsBasicInfo.cs') }

function Add-StreamFixture([string]$Source) {
    $binary = [byte[]]::new(32768)
    [Random]::new(739).NextBytes($binary)
    $files = @()
    foreach ($group in 0..7) {
        $relative = '资料-{0:D2}\资料 00.dat' -f $group
        $file = Join-Path $Source $relative
        [IO.File]::WriteAllBytes("${file}:索引", $binary)
        [IO.File]::WriteAllBytes("${file}:Empty", [byte[]]::new(0))
        [IO.File]::WriteAllBytes("${file}:Zone.Identifier", [Text.Encoding]::ASCII.GetBytes("[ZoneTransfer]`r`nZoneId=3`r`n"))
        [IO.File]::SetAttributes($file, [IO.FileAttributes]'Archive,Hidden')
        $time = [datetime]::new(2020,5,4,3,2,1,[DateTimeKind]::Utc).AddTicks(1234567 + $group)
        [IO.File]::SetCreationTimeUtc($file, $time)
        [IO.File]::SetLastWriteTimeUtc($file, $time.AddDays(1))
        [IO.File]::SetLastAccessTimeUtc($file, $time.AddDays(2))
        $files += $relative
    }
    $files
}

function Get-StreamFixture([string]$Root,[string[]]$RelativeFiles,$Basic) {
    if ($null -eq $Basic) { $Basic=[AtlasMetadataProbe]::ReadAll($Root,$RelativeFiles) }
    for ($i=0; $i -lt $RelativeFiles.Count; $i++) {
        $relative=$RelativeFiles[$i]
        $file = Join-Path $Root $relative
        $info = $Basic[$i]
        $row = [ordered]@{
            path=$relative; attributes=$info.FileAttributes; created=$info.CreationTime
            written=$info.LastWriteTime; accessed=$info.LastAccessTime
        }
        $row.streams = @(foreach ($stream in @(Get-Item -LiteralPath $file -Force -Stream * | Sort-Object Stream)) {
            if ($stream.Stream -ceq ':$DATA') { continue }
            $data = [IO.File]::ReadAllBytes("${file}:$($stream.Stream)")
            [ordered]@{name=$stream.Stream; bytes=$data.Length; sha256=[Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($data))}
        })
        $row
    }
}

function Test-StreamFixture([string]$Root,$Expected,[string]$Engine,$Sample) {
    $actual = @(Get-StreamFixture $Root @($Expected | ForEach-Object { $_.path }) $Sample.destinationReturned)
    $deltas = @()
    for ($i=0; $i -lt $Expected.Count; $i++) {
        $before = $Expected[$i]
        $after = $actual[$i]
        if ((ConvertTo-Json -InputObject $before.streams -Compress) -cne (ConvertTo-Json -InputObject $after.streams -Compress)) {
            throw "$Engine named stream differs at $($before.path)"
        }
        foreach ($field in 'attributes','created','written','accessed') {
            $rawField=@{attributes='FileAttributes';created='CreationTime';written='LastWriteTime';accessed='LastAccessTime'}[$field]
            $launched=$Sample.sourceAtLaunch[$i].$rawField
            if ($launched -ne $after[$field]) {
                $deltas += [ordered]@{
                    path=$before.path; field=$field; expected=$launched; actual=$after[$field]
                    fixture=$before[$field]; sourceAfter=$Sample.sourceReturned[$i].$rawField
                }
            }
        }
    }
    [ordered]@{filesChecked=$actual.Count; namedStreamsChecked=($actual.streams | Measure-Object).Count; metadataDifferences=$deltas}
}

function Get-BenchmarkVolume([string]$Drive) {
    $v = Get-Volume -DriveLetter $Drive
    if ($v.FileSystem -ne 'NTFS') { throw "$Drive requires NTFS" }
    $disk = Get-Partition -DriveLetter $Drive | Get-Disk
    $physical = if ($disk.BusType -eq 'Spaces') {
        Get-VirtualDisk | Where-Object { ($_ | Get-Disk).Number -contains $disk.Number } | Get-PhysicalDisk
    } else { Get-PhysicalDisk | Where-Object DeviceId -eq $disk.Number }
    [ordered]@{
        fs=$v.FileSystem; freeBytes=$v.SizeRemaining; allocationUnitBytes=$v.AllocationUnitSize
        disk=$disk.FriendlyName; bus=$disk.BusType.ToString()
        members=@($physical | ForEach-Object { [ordered]@{model=$_.FriendlyName; bus=$_.BusType.ToString(); media=$_.MediaType.ToString()} })
    }
}

function Reset-StreamAccess([string]$Source,$Expected) {
    foreach ($file in $Expected) {
        [IO.File]::SetLastAccessTimeUtc((Join-Path $Source $file.path), [datetime]::FromFileTimeUtc($file.accessed))
    }
}

function Test-ProtectedSample([string]$Destination,$Expected,[string]$Engine,$Sample) {
    $Copy=$Sample.output
    if ($Copy.files -ne 513 -or $Copy.bytes -ne 138412032 -or $Copy.errors -or $Copy.skipped -or $Copy.canceled -or
        $Copy.siblingFiles + $Copy.nativeFiles -ne 513 -or ($Engine -eq 'Sibling' -and $Copy.siblingFiles -ne 513) -or
        ($Engine -eq 'Native' -and $Copy.siblingFiles)) {
        throw "$Engine job failed route or copy checks: $($Copy | ConvertTo-Json -Compress)"
    }
    Test-StreamFixture (Join-Path $Destination 'mixed') $Expected $Engine $Sample
}
