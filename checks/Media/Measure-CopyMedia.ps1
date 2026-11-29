#requires -Version 5.1
[CmdletBinding(DefaultParameterSetName='ByVolume')]
param(
    [Parameter(Mandatory,ParameterSetName='ByVolume')][ValidatePattern('^[a-zA-Z]:?$')][string]$Volume,
    [Parameter(Mandatory,ParameterSetName='ByMedium')][ValidateSet('HDD','SSD')][string]$DetectMedium,
    [switch]$ListOnly,
    [string]$FixtureParent,
    [string]$FcpPath,
    [string]$AtlasPath,
    [Parameter(ParameterSetName='ByVolume')][ValidateSet('HDD','SSD')][string]$DeclaredMedium,
    [string]$ReportPath
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

function Get-BenchmarkVolume {
    $disks = @(Get-Disk)
    $physical = @(Get-PhysicalDisk)
    $volumes = @(Get-Volume)
    foreach ($partition in Get-Partition) {
        $drive = [string]$partition.DriveLetter
        if ($drive -notmatch '^[a-z]$' -or $partition.IsReadOnly -or $partition.IsOffline -or $partition.IsHidden) { continue }
        $partDisks = @($disks | Where-Object Number -eq $partition.DiskNumber)
        $partVolumes = @($volumes | Where-Object DriveLetter -eq $drive)
        if ($partDisks.Count -ne 1 -or $partVolumes.Count -ne 1) { continue }
        $disk = $partDisks[0]
        $vol = $partVolumes[0]
        if ($disk.IsReadOnly -or $disk.IsOffline -or $vol.Size -le 0 -or [string]$vol.FileSystemType -in 'Unknown','RAW') { continue }
        if ([string]$disk.BusType -in 'Spaces','Virtual','File Backed Virtual','iSCSI') { continue }

        # USB bridges can expose the same UniqueId and model for several devices.
        # Bind via the OS disk number and independently match reported properties.
        $hardware = @($physical | Where-Object {
            [string]$_.DeviceId -eq [string]$disk.Number -and $_.FriendlyName -eq $disk.FriendlyName -and
            $_.Size -eq $disk.Size -and [string]$_.BusType -eq [string]$disk.BusType
        })
        $medium = if ($hardware.Count -eq 1) { [string]$hardware[0].MediaType } else { 'Unspecified' }
        [pscustomobject]@{
            Letter=$drive; DiskNumber=$disk.Number; Model=$disk.FriendlyName; DeviceModel=$disk.FriendlyName; Bus=[string]$disk.BusType
            OsMedium=$medium; Medium=$medium; MediaSource=$(if ($medium -in 'SSD','HDD') { 'Windows Storage' } else { 'unknown' })
            FreeGiB=[math]::Round($vol.SizeRemaining/1GB,1)
            Disk=$disk; Partition=$partition; Volume=$vol
        }
    }
}

function Read-AtlasInventory([string]$Executable) {
    if (-not $Executable) { $Executable = Join-Path $PSScriptRoot '..\..\dist\Atlas-win-x64\Atlas.exe' }
    if (-not (Test-Path -LiteralPath $Executable -PathType Leaf)) { return }
    $app = Get-Item -LiteralPath $Executable
    if ($app.Name -ne 'Atlas.exe') { throw 'AtlasPath must identify Atlas.exe.' }
    $version = [version]::new($app.VersionInfo.FileMajorPart, $app.VersionInfo.FileMinorPart)
    if ($version -lt [version]'1.1') { return }
    $start = New-Object Diagnostics.ProcessStartInfo
    $start.FileName = $app.FullName
    $start.Arguments = '--disk-info'
    $start.UseShellExecute = $false
    $start.CreateNoWindow = $true
    $start.RedirectStandardOutput = $true
    $start.RedirectStandardError = $true
    $start.StandardOutputEncoding = [Text.UTF8Encoding]::new($false)
    $process = [Diagnostics.Process]::Start($start)
    try {
        $stdout = $process.StandardOutput.ReadToEndAsync()
        $stderr = $process.StandardError.ReadToEndAsync()
        if (-not $process.WaitForExit(30000)) {
            $process.Kill()
            $process.WaitForExit()
            throw 'Atlas inventory timed out.'
        }
        $body = $stdout.GetAwaiter().GetResult()
        $null = $stderr.GetAwaiter().GetResult()
        if ($process.ExitCode -ne 0) { throw "Atlas inventory returned $($process.ExitCode)." }
        $json = ConvertFrom-Json -InputObject $body
        if ($json.SchemaVersion -ne 1) { throw 'Unrecognized Atlas inventory schema.' }
        $json.Volumes
    } finally { $process.Dispose() }
}

function Assert-PlainDirectory([string]$Path) {
    $item = Get-Item -LiteralPath $Path
    if (-not $item.PSIsContainer -or $item.PSProvider.Name -ne 'FileSystem') { throw "Expected a filesystem directory: $Path" }
    while ($null -ne $item) {
        if ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) { throw "Reparse-point ancestor: $($item.FullName)" }
        $item = $item.Parent
    }
}

function Remove-Fixture([string]$root, [string]$parent, [string]$name, [string]$token) {
    $checked = (Get-Item -LiteralPath $root).FullName
    Assert-PlainDirectory $checked
    $expectedPath = [IO.Path]::GetFullPath((Join-Path $parent $name))
    if ($checked -ne $expectedPath -or [IO.File]::ReadAllText((Join-Path $root '.atlas-benchmark-owner')) -ne $token) {
        throw "Temporary directory identity changed: $root"
    }
    # Walk top-down, validating each node before descending or allowing recursive removal.
    $pending = New-Object 'System.Collections.Generic.Stack[string]'
    $pending.Push($checked)
    while ($pending.Count) {
        $current = $pending.Pop()
        foreach ($child in [IO.Directory]::EnumerateFileSystemEntries($current)) {
            $attrs = [IO.File]::GetAttributes($child)
            if ($attrs -band [IO.FileAttributes]::ReparsePoint) { throw "Unexpected reparse point: $child" }
            if ($attrs -band [IO.FileAttributes]::Directory) { $pending.Push($child) }
        }
    }
    Remove-Item -LiteralPath $checked -Recurse
}

$candidates = @(Get-BenchmarkVolume | Sort-Object Letter)
$unknown = @($candidates | Where-Object Medium -notin 'HDD','SSD')
if ($unknown.Count -gt 0) {
    try {
        $inventory = @(Read-AtlasInventory $AtlasPath)
        foreach ($candidate in $unknown) {
            $match = @($inventory | Where-Object {
                $_.Medium -in 'HDD','SSD' -and $_.MediaSource -eq 'ATA IDENTIFY' -and
                ([string]$_.Letter).TrimEnd(':','\') -eq $candidate.Letter -and
                $_.DiskNumber -eq $candidate.DiskNumber -and $_.Partition -eq $candidate.Partition.PartitionNumber -and
                $_.Bus -eq $candidate.Bus -and $_.Model -eq $candidate.Model -and $_.Size -eq $candidate.Volume.Size
            })
            if ($match.Count -eq 1) {
                $candidate.Medium = $match[0].Medium
                $candidate.MediaSource = $match[0].MediaSource
                $candidate.DeviceModel = $match[0].DeviceModel
            }
        }
    } catch { Write-Warning ("Using Windows storage inventory only. " + $_.Exception.Message) }
}
$columns = 'Letter','DiskNumber','DeviceModel','Bus','Medium','MediaSource','FreeGiB'
if ($PSCmdlet.ParameterSetName -eq 'ByMedium') {
    $selected = @($candidates | Where-Object Medium -eq $DetectMedium)
    if ($selected.Count -eq 0) {
        Write-Host "No confirmed mounted writable $DetectMedium volume was found."
        $candidates | Format-Table -Property $columns -AutoSize | Out-Host
        return
    }
    if ($selected.Count -gt 1) {
        Write-Host "Multiple confirmed $DetectMedium volumes. Select one using -Volume."
        $selected | Format-Table -Property $columns -AutoSize | Out-Host
        return
    }
} else {
    $letter = $Volume.Substring(0,1).ToUpperInvariant()
    $selected = @($candidates | Where-Object Letter -eq $letter)
    if ($selected.Count -ne 1) { throw "No directly attached, mounted, writable physical volume mapped unambiguously to $letter." }
}
$target = $selected[0]
$target | Format-Table -Property $columns -AutoSize | Out-Host
if ($ListOnly) { return }
$letter = $target.Letter
$driveRoot = $letter + ':\'
$disk = $target.Disk
$part = $target.Partition
$vol = $target.Volume
$osMedium = $target.OsMedium
$token = [guid]::NewGuid().ToString('N')
if ($target.Medium -notin 'SSD','HDD' -and -not $DeclaredMedium) {
    throw 'The hardware did not identify the medium. Supply -DeclaredMedium HDD or SSD only after checking the physical drive.'
}
if ($DeclaredMedium -and $target.Medium -in 'SSD','HDD' -and $target.Medium -ne $DeclaredMedium) {
    throw "User-declared and detected media disagree: $DeclaredMedium vs $($target.Medium)."
}

if (-not $FixtureParent) { $FixtureParent = $driveRoot }
Assert-PlainDirectory $FixtureParent
$parent = (Get-Item -LiteralPath $FixtureParent).FullName
if ([IO.Path]::GetPathRoot($parent) -ne $driveRoot) { throw "FixtureParent must be on $driveRoot" }
if (-not $FcpPath) {
    $found = Get-Command fcp.exe -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1
    $FcpPath = if ($found) { $found.Source } else { Join-Path $env:USERPROFILE 'FastCopy\fcp.exe' }
}
$installed = Get-Item -LiteralPath $FcpPath
if ($installed.PSIsContainer -or $installed.Name -ne 'fcp.exe') { throw 'FcpPath must identify an installed fcp.exe.' }
$robocopy = Get-Item -LiteralPath (Join-Path ([Environment]::SystemDirectory) 'robocopy.exe')
if (-not $ReportPath) { $ReportPath = Join-Path (Get-Location).Path ("media-$letter-$token.json") }
$ReportPath = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($ReportPath)
Assert-PlainDirectory ([IO.Path]::GetDirectoryName($ReportPath))
if (Test-Path -LiteralPath $ReportPath) { throw "Report already exists: $ReportPath" }

# Hold all destinations until the end, matching the reference NVMe run. Include allocation
# unit rounding (notably exFAT) and a 2 GiB reserve for filesystem overhead and other work.
$cluster = [math]::Max(4096, [double]$vol.AllocationUnitSize)
$smallAllocation = 512 * [math]::Ceiling(8192 / $cluster) * $cluster + 3072 * [math]::Ceiling(4096 / $cluster) * $cluster
$required = 11 * (640MB + $smallAllocation + 64 * $cluster) + 2GB
if ($vol.SizeRemaining -lt $required) { throw "Free space $($vol.SizeRemaining) bytes, required $required bytes." }

# A removable disk can be unplugged between selection and fixture creation.
$currentPart = Get-Partition -DriveLetter $letter
$currentDisk = $currentPart | Get-Disk
$currentVolume = $currentPart | Get-Volume
if ($currentPart.DiskNumber -ne $part.DiskNumber -or $currentPart.PartitionNumber -ne $part.PartitionNumber -or
    $currentDisk.Path -ne $disk.Path -or $currentVolume.UniqueId -ne $vol.UniqueId) {
    throw "The disk or volume mapped to $letter changed after selection."
}
if (-not ('MediaCopyBenchmark' -as [type])) { Add-Type -Path (Join-Path $PSScriptRoot 'MediaCopyBenchmark.cs') }
$rootName = 'AtlasMediaBench-' + $token
$root = Join-Path $parent $rootName
$marker = Join-Path $root '.atlas-benchmark-owner'
if (Test-Path -LiteralPath $root) { throw "Fixture path already exists: $root" }
$report = [ordered]@{
    runId=$token; started=(Get-Date).ToString('o'); os=[Environment]::OSVersion.VersionString
    volume=$driveRoot; partition=$part.PartitionNumber; disk=$disk.Number; model=$disk.FriendlyName
    bus=[string]$disk.BusType; osMedium=$osMedium; declaredMedium=$DeclaredMedium; fileSystem=[string]$vol.FileSystemType
    detectedMedium=$target.Medium; mediaSource=$target.MediaSource; deviceModel=$target.DeviceModel
    allocationUnitBytes=$cluster; freeBytesAtStart=$vol.SizeRemaining; sourceAndDestination='same volume'
    fcpVersion=$installed.VersionInfo.ProductVersion; fcpSha256=(Get-FileHash -LiteralPath $installed.FullName).Hash
    robocopyVersion=$robocopy.VersionInfo.ProductVersion
    fcpArguments='/ini=atlas-bench.ini /cmd=diff /verify=FALSE /no_ui /balloon=FALSE /log=FALSE /filelog=FALSE /postproc=FALSE SOURCE /to=DEST'
    robocopyArguments='SOURCE DEST /E /MT:8 /R:0 /W:0 /NJH /NJS /NFL /NDL /NP'
    seed=1729; timing='Process.Start through process exit. SHA-256 outside timed region.'
    cache='Input generated and SHA-256 read before warm-up. No cache flush. Tool-specific I/O defaults.'
    fixture=$root; cleanupVerified=$false; results=@(); medians=@(); success=$false; error=$null
}
$controlParent = [IO.Path]::GetTempPath()
Assert-PlainDirectory $controlParent
$controlName = 'AtlasMediaControl-' + $token
$bin = Join-Path $controlParent $controlName
$controlOwned = $false
$reportStream = [IO.File]::Open($ReportPath, [IO.FileMode]::CreateNew, [IO.FileAccess]::Write, [IO.FileShare]::Read)
$owned = $false
try {
    [void](New-Item -Path $root -ItemType Directory)
    [IO.File]::WriteAllText($marker, $token)
    $owned = $true
    [void](New-Item -Path $bin -ItemType Directory)
    [IO.File]::WriteAllText((Join-Path $bin '.atlas-benchmark-owner'), $token)
    $controlOwned = $true
    $fcp = Join-Path $bin 'fcp.exe'
    Copy-Item -LiteralPath $installed.FullName -Destination $fcp
    if ((Get-FileHash -LiteralPath $fcp).Hash -ne $report.fcpSha256) { throw 'FastCopy binary copy failed identity check.' }
    foreach ($kind in 'mixed','small','large') {
        $source = Join-Path $root ("source-$kind")
        [MediaCopyBenchmark]::Fixture($source,$kind)
        $manifest = [MediaCopyBenchmark]::Manifest($source)
        $order = if ($kind -eq 'small') { 'RFFRFRRF' } else { 'FRRFRFFR' }
        $warmup = if ($kind -eq 'small') { 'RF' } else { 'FR' }
        $order = $warmup + $order
        for ($i=0; $i -lt $order.Length; $i++) {
            $engine = [string]$order[$i]
            $exe = if ($engine -eq 'F') { $fcp } else { $robocopy.FullName }
            $dest = (New-Item -Path (Join-Path $root ("out-$kind-$i")) -ItemType Directory).FullName
            $reading = [MediaCopyBenchmark]::Copy($bin, $engine, $exe, $source, $dest)
            if (-not [MediaCopyBenchmark]::Verify($dest, $manifest)) { throw "Manifest mismatch: $kind $i $engine." }
            $row = [pscustomobject]@{dataset=$kind; order=$i; warmup=($i -lt 2); engine=$engine;
                ms=[math]::Round($reading[0],3); exit=[int]$reading[1]; manifestEntries=$manifest.Length; verified=$true}
            $report.results += $row
            Write-Host ("{0}: {1} {2} {3} {4:F3} ms / verified" -f $letter,$kind,$i,$engine,$row.ms)
        }
        foreach ($name in 'R','F') {
            $times = @($report.results | Where-Object { $_.dataset -eq $kind -and $_.engine -eq $name -and -not $_.warmup } |
                        Sort-Object -Property ms | ForEach-Object ms)
            $report.medians += [pscustomobject]@{dataset=$kind;engine=$name;ms=(($times[1]+$times[2])/2)}
        }
    }
    $report.success = $true
} catch {
    $report.error = $_.Exception.Message
    throw
} finally {
    try {
        if ($controlOwned) { Remove-Fixture $bin $controlParent $controlName $token }
        if ($owned) {
            Remove-Fixture $root $parent $rootName $token
            $report.cleanupVerified = -not (Test-Path -LiteralPath $root) -and -not (Test-Path -LiteralPath $bin)
        }
    } catch {
        $report.success = $false
        $report.error = "Cleanup: " + $_.Exception.Message
        throw
    } finally {
        $report.finished = (Get-Date).ToString('o')
        try {
            $json = [Text.UTF8Encoding]::new($false).GetBytes(($report | ConvertTo-Json -Depth 6))
            $reportStream.Write($json,0,$json.Length)
        } finally { $reportStream.Dispose() }
        Write-Host "Report: $ReportPath"
    }
}
