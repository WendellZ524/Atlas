#requires -Version 7
[CmdletBinding()]
param(
    [ValidateSet('Directory','MFT')][string]$VolumeEngine = 'Directory',
    [ValidateSet('Fixture','Volume')][string]$Suite = 'Fixture',
    [ValidateSet('Observed','Purge')][string]$CacheMode = 'Observed',
    [ValidateSet('browse','scan','copy','copy-verify')][string[]]$FixtureCases = @('browse','scan','copy','copy-verify'),
    [string[]]$Drives = @('Q','D'),
    [ValidateRange(1,12)][int]$Rounds = 6,
    [Parameter(Mandatory)][string]$RustExe,
    [Parameter(Mandatory)][string]$Report,
    [string]$ReleaseArchive,
    [string]$RAMMap
)
$ErrorActionPreference = 'Stop'
$Drives = @($Drives | ForEach-Object { $_ -split ',' } | ForEach-Object { $_.ToUpperInvariant() })
if (($Drives | Where-Object { $_ -notmatch '^[A-Z]$' }) -or ($Drives | Select-Object -Unique).Count -ne $Drives.Count) {
    throw 'Specify unique drive letters.'
}
$identity = [Security.Principal.WindowsIdentity]::GetCurrent()
if (([Security.Principal.WindowsPrincipal]::new($identity)).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
    throw 'Start the controller with an ordinary (non-elevated) token.'
}
if ($VolumeEngine -eq 'MFT' -and $Suite -ne 'Volume') { throw 'MFT runs on mounted NTFS volumes only.' }
$scanCommand = if ($VolumeEngine -eq 'MFT') { 'mft' } else { 'scan' }
$baselineRelative = if ($VolumeEngine -eq 'MFT') { '../RustMftBench/bin/Release/net10.0-windows/MftBaseline.exe' } else { 'bin/Release/net10.0-windows/Baseline.exe' }
$baseline = (Get-Item -LiteralPath (Join-Path $PSScriptRoot $baselineRelative)).FullName
$reference = (Get-Item -LiteralPath (Join-Path $PSScriptRoot '../ScanPerf/bin/Release/net10.0-windows/ScanPerf.exe')).FullName
$rust = (Get-Item -LiteralPath $RustExe).FullName
$reportPath = [IO.Path]::GetFullPath($Report)
if (Test-Path -LiteralPath $reportPath) { throw 'Choose an unused report name.' }
$rows = [Collections.Generic.List[object]]::new()
$data = [ordered]@{
    started = [DateTimeOffset]::Now.ToString('o')
    complete = $false; suite = $Suite; cacheMode = $CacheMode; rounds = $Rounds; volumeEngine = $VolumeEngine
    order = 'Odd pairs CSharp then Rust; even pairs Rust then CSharp, independently launched processes.'
    environment = [ordered]@{
        cpu = (Get-CimInstance Win32_Processor | Select-Object -ExpandProperty Name -First 1)
        processors = [Environment]::ProcessorCount; ram = (Get-CimInstance Win32_ComputerSystem).TotalPhysicalMemory
        os = [Environment]::OSVersion.Version.ToString(); elevated = $false
        csharpDllSha256 = (Get-FileHash -LiteralPath ([IO.Path]::ChangeExtension($baseline,'dll'))).Hash
        rustExeSha256 = (Get-FileHash -LiteralPath $rust).Hash
    }
    devices = [ordered]@{}; checks = [ordered]@{}; observations = $rows
}
if ($ReleaseArchive) {
    $archiveFile = (Get-Item -LiteralPath $ReleaseArchive).FullName
    $archive = [IO.Compression.ZipFile]::OpenRead($archiveFile)
    try {
        $entry = $archive.GetEntry('Atlas-rust-win-x64/atlas-bench.exe')
        if (!$entry) { throw 'Benchmark executable missing from release archive.' }
        $image = $entry.Open()
        try { $packagedHash = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($image)) }
        finally { $image.Dispose() }
        if ($packagedHash -ne $data.environment.rustExeSha256) { throw 'Selected runner differs from packaged runner.' }
        $data.environment.releaseArchiveSha256 = (Get-FileHash -LiteralPath $archiveFile).Hash
    } finally { $archive.Dispose() }
}
function Save-Report {
    [IO.File]::WriteAllText($reportPath, ($data | ConvertTo-Json -Depth 8))
}
function Invoke-Binary([string]$Exe,[string[]]$Arguments) {
    $info = [Diagnostics.ProcessStartInfo]::new($Exe)
    $info.UseShellExecute = $false
    $info.CreateNoWindow = $true
    $info.RedirectStandardOutput = $true
    $info.RedirectStandardError = $true
    foreach ($argument in $Arguments) { $info.ArgumentList.Add($argument) }
    $watch = [Diagnostics.Stopwatch]::StartNew()
    $process = [Diagnostics.Process]::Start($info)
    try {
        $stdout = $process.StandardOutput.ReadToEndAsync()
        $stderr = $process.StandardError.ReadToEndAsync()
        if (-not $process.WaitForExit(600000)) { $process.Kill($true); throw 'Measurement timed out.' }
        $watch.Stop()
        $outText = $stdout.GetAwaiter().GetResult()
        $errText = $stderr.GetAwaiter().GetResult()
        if ($process.ExitCode -ne 0) { throw "Runner failed (exit $($process.ExitCode)): $errText" }
        [pscustomobject]@{wallMs=$watch.Elapsed.TotalMilliseconds; output=if($outText.Trim()){ $outText | ConvertFrom-Json }}
    } finally { $process.Dispose() }
}
function Check-Fields($Actual,$Expected,[string[]]$Fields) {
    foreach ($key in $Fields) {
        if ($null -eq $Actual.$key -or $null -eq $Expected.$key -or $Actual.$key -ne $Expected.$key) {
            throw "Results differ for $key. Actual $($Actual.$key), expected $($Expected.$key)."
        }
    }
}
function Measure-Engine([string]$Engine,[string]$Case,[string]$Condition,[int]$Round,[string[]]$Arguments,$Expected,$Cache=$null) {
    $exe = if ($Engine -eq 'CSharp') { $baseline } else { $rust }
    $ioBefore = if ($Case -eq 'volume-scan') { Read-VolumeIO $letter }
    $sample = Invoke-Binary $exe $Arguments
    $ioAfter = if ($Case -eq 'volume-scan') { Read-VolumeIO $letter }
    if ($null -eq $sample.output.ms -or $sample.output.peak -le 0) { throw 'Missing timing or peak working set.' }
    if ($Expected) { Check-Fields $sample.output $Expected @($Expected.Keys) }
    $row = [ordered]@{ drive=$letter; case=$Case; engine=$Engine; condition=$Condition; round=$Round
        at=[DateTimeOffset]::Now.ToString('o'); wallMs=$sample.wallMs; metrics=$sample.output }
    if ($Cache) { $row.standby=$Cache }
    if ($null -ne $ioBefore -and $null -ne $ioAfter -and $ioAfter.DiskReadBytesPerSec -ge $ioBefore.DiskReadBytesPerSec -and
        $ioAfter.DiskReadsPerSec -ge $ioBefore.DiskReadsPerSec) {
        $row.volumeReadBytes = [long]$ioAfter.DiskReadBytesPerSec - [long]$ioBefore.DiskReadBytesPerSec
        $row.volumeReadRequests = [long]$ioAfter.DiskReadsPerSec - [long]$ioBefore.DiskReadsPerSec
    }
    $rows.Add($row)
    Save-Report
    Write-Host ('{0} {1} {2} {3} {4} core {5:N1} ms' -f $letter,$Case,$Engine,$Round,$Condition,$sample.output.ms)
}
function Get-Order([int]$Round) {
    if ($Round % 2) { 'CSharp','Rust' } else { 'Rust','CSharp' }
}
function Remove-Fixture([string]$Path,[string]$AllowedParent,[string]$Leaf) {
    $verified = Get-Item -Force -LiteralPath $Path
    if (-not $verified.PSIsContainer -or ($verified.Attributes -band [IO.FileAttributes]::ReparsePoint) -or
        $verified.Parent.FullName -ne $AllowedParent -or $verified.Name -cne $Leaf -or
        $verified.FullName -ne [IO.Path]::GetFullPath((Join-Path $AllowedParent $Leaf))) { throw 'Unsafe cleanup path.' }
    Remove-Item -LiteralPath $verified.FullName -Recurse -Force
}
function Invoke-Fixture([string]$Drive) {
    $volume = $Drive + ':\'
    $leaf = 'AtlasRustBench-' + [guid]::NewGuid().ToString('N')
    $owned = Join-Path $volume $leaf
    $null = New-Item -ItemType Directory -Path $owned
    try {
        $tree = Join-Path $owned 'AtlasScanFixture-static'
        $source = Join-Path $owned 'mixed'
        $null = Invoke-Binary $reference @('fixture',$tree)
        $null = Invoke-Binary $baseline @('fixture-copy',$source)
        $manifest = (Invoke-Binary $baseline @('manifest',$source)).output
        $oracle = (Invoke-Binary $reference @('oracle',$tree)).output
        $rankOracle = (Invoke-Binary $baseline @('rank-oracle',$tree)).output
        foreach ($engineExe in $baseline,$rust) {
            $scan = (Invoke-Binary $engineExe @('scan',$tree,'--digest')).output
            Check-Fields $scan $oracle @('files','directories','bytes','errors','skipped','digest')
            Check-Fields $scan $rankOracle @('rankingDigest','topEntries')
            if ($scan.topEntries -ne 100) { throw 'Incomplete ranking.' }
        }
        $wide = Join-Path $tree 'wide'
        $wideFiles = Get-ChildItem -LiteralPath $wide -File -Force
        $browse = @{files=$wideFiles.Count;directories=0;bytes=($wideFiles | Measure-Object Length -Sum).Sum}
        $copy = @{files=513;bytes=128MB + 8*64*8192}
        $summary = @{files=$oracle.Files;directories=$oracle.Directories;bytes=$oracle.Bytes;errors=0;skipped=0;topEntries=100}
        $data.checks[$Drive] = @{tree=$oracle;ranking=$rankOracle;listing=$browse;sourceManifest=$manifest;copy=$copy}
        foreach ($case in $FixtureCases) {
            for ($round=1; $round -le $Rounds; $round++) {
                foreach ($engine in (Get-Order $round)) {
                    switch ($case) {
                        'browse' { Measure-Engine $engine $case 'prepared fixture' $round @('browse',$wide) $browse }
                        'scan' { Measure-Engine $engine $case 'prepared fixture' $round @('scan',$tree) $summary }
                        default {
                            $destination = Join-Path $owned 'destination'
                            $null = New-Item -ItemType Directory -Path $destination
                            $argv = @('copy',$source,$destination)
                            if ($case -eq 'copy-verify') { $argv += '--verify' }
                            Measure-Engine $engine $case 'prepared source, empty destination' $round $argv $copy
                            $outManifest = (Invoke-Binary $baseline @('manifest',(Join-Path $destination 'mixed'))).output
                            Check-Fields $outManifest $manifest @('entries','digest')
                            Remove-Fixture $destination $owned 'destination'
                        }
                    }
                }
            }
        }
    } finally { Remove-Fixture $owned $volume $leaf }
}
function Read-VolumeIO([string]$Drive) {
    Get-CimInstance Win32_PerfRawData_PerfDisk_LogicalDisk -Filter ("Name='{0}:'" -f $Drive) -ErrorAction SilentlyContinue
}
function Standby-Bytes {
    $memory = Get-CimInstance Win32_PerfRawData_PerfOS_Memory
    [long]$memory.StandbyCacheCoreBytes + [long]$memory.StandbyCacheNormalPriorityBytes + [long]$memory.StandbyCacheReserveBytes
}
function Invoke-Volume([string]$Drive) {
    $volume = $Drive + ':\'
    for ($round=1; $round -le $Rounds; $round++) {
        foreach ($engine in (Get-Order $round)) {
            $cache = $null
            $condition = 'uncontrolled first pass'
            if ($CacheMode -eq 'Purge') {
                $before = Standby-Bytes
                $writer.WriteLine('purge')
                $reply = $reader.ReadLineAsync()
                if (-not $reply.Wait(45000) -or $reply.GetAwaiter().GetResult() -cne 'purged') { throw 'Standby purge failed.' }
                $after = Standby-Bytes
                if ($after -gt 512MB -and $after -gt $before * 0.5) { throw "Standby reduction unconfirmed, $before -> $after." }
                $condition = 'after verified standby purge'
                $cache = @{before=$before;after=$after}
            }
            Measure-Engine $engine 'volume-scan' $condition $round @($scanCommand,$volume) $null $cache
            Measure-Engine $engine 'volume-scan' 'immediate repeat' $round @($scanCommand,$volume) $null
        }
    }
}
$pipe = $null
$helper = $null
try {
    if ($Suite -eq 'Volume' -and $CacheMode -eq 'Purge') {
        $nonce = [guid]::NewGuid()
        $pipe = [IO.Pipes.NamedPipeServerStream]::new("AtlasBench-$nonce",[IO.Pipes.PipeDirection]::InOut,1,
            [IO.Pipes.PipeTransmissionMode]::Byte,([IO.Pipes.PipeOptions]::CurrentUserOnly -bor [IO.Pipes.PipeOptions]::Asynchronous))
        $accept = $pipe.WaitForConnectionAsync()
        $tool = (Get-Item -LiteralPath $RAMMap).FullName
        $script = (Get-Item -LiteralPath (Join-Path $PSScriptRoot 'ClearStandby.ps1')).FullName
        $limit = 2*$Rounds*$Drives.Count
        $argLine = '-NoProfile -NonInteractive -File "{0}" -Nonce {1} -RAMMap "{2}" -Limit {3}' -f $script,$nonce,$tool,$limit
        $helper = Start-Process -Verb RunAs -FilePath (Get-Process -Id $PID).Path -ArgumentList $argLine -WindowStyle Hidden -PassThru
        if (-not $accept.Wait(45000)) { throw 'Purge helper did not connect.' }
        $reader = [IO.StreamReader]::new($pipe)
        $writer = [IO.StreamWriter]::new($pipe)
        $writer.AutoFlush = $true
        $ready = $reader.ReadLineAsync()
        if (-not $ready.Wait(45000) -or $ready.GetAwaiter().GetResult() -cne 'ready') { throw 'Purge helper failed validation.' }
        $data.ramMapSha256 = (Get-FileHash -LiteralPath $tool).Hash
    }
    if ($Suite -eq 'Fixture') { $data.fixtureCases = $FixtureCases }
    foreach ($letter in $Drives) {
        $disk = Get-Partition -DriveLetter $letter | Get-Disk
        $device = @{disk=$disk.FriendlyName;bus=$disk.BusType.ToString();filesystem=(Get-Volume -DriveLetter $letter).FileSystem}
        if ($disk.BusType -eq 'Spaces') {
            $virtual = Get-VirtualDisk | Where-Object { ($_ | Get-Disk).Number -contains $disk.Number }
            $device.backing = @($virtual | Get-PhysicalDisk | Select-Object -ExpandProperty FriendlyName)
        }
        $data.devices[$letter] = $device
        if ($Suite -eq 'Fixture') { Invoke-Fixture $letter } else { Invoke-Volume $letter }
    }
    $data.complete = $true
} finally {
    if ($pipe) { $pipe.Dispose() }
    if ($helper) { $null = $helper.WaitForExit(5000); $helper.Dispose() }
    Save-Report
}
