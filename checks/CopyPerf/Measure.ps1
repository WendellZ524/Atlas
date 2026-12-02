#requires -Version 7
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Baseline,
    [string]$Original,
    [string]$Candidate,
    [string]$Alternative,
    [string]$Profile,
    [string]$HybridHost,
    [string]$ResidentRust,
    [string]$ProtectedResident,
    [ValidateSet('mixed','tiny','bulk')][string]$Workload='mixed',
    [ValidatePattern('^[A-Za-z]$')][string[]]$Drives = @('Q','D'),
    [ValidateRange(1,20)][int]$Rounds = 6,
    [Parameter(Mandatory)][string]$Report
)
$ErrorActionPreference = 'Stop'
$reportPath = [IO.Path]::GetFullPath($Report)
if (Test-Path -LiteralPath $reportPath) { throw 'Use a new report name.' }
$baseline = (Get-Item -LiteralPath $Baseline).FullName
$runners = [ordered]@{}
if ($ProtectedResident) {
    if ($Workload -ne 'mixed' -or ($Rounds % 2)) { throw 'Use a mixed workload and an even number of paired rounds.' }
    . (Join-Path $PSScriptRoot 'ProtectedFixture.ps1')
    $runners.Native = (Get-Item -LiteralPath $ProtectedResident).FullName
    $runners.Sibling = $runners.Native
} elseif ($Profile) {
    $runners.Profile = (Get-Item -LiteralPath $Profile).FullName
} elseif ($ResidentRust) {
    $runners.RustWarm = (Get-Item -LiteralPath $ResidentRust).FullName
    $runners.HybridWarm = (Get-Item -LiteralPath $HybridHost).FullName
} else {
    $runners.CSharp = $baseline
    $runners.Original = (Get-Item -LiteralPath $Original).FullName
    $runners.Candidate = (Get-Item -LiteralPath $Candidate).FullName
    if ($Alternative) { $runners.Alternative = (Get-Item -LiteralPath $Alternative).FullName }
    if ($HybridHost) {
        $runners.HybridCold = (Get-Item -LiteralPath $HybridHost).FullName
        $runners.HybridWarm = $runners.HybridCold
    }
}
$order = @($runners.Keys)
$observations = [Collections.Generic.List[object]]::new()
$result = [ordered]@{
    started=[DateTimeOffset]::Now.ToString('o'); complete=$false; rounds=$Rounds; workload=$Workload
    cache='Prepared source, ordinary OS cache, new empty destination. Independent verification after every run.'
    binaries=@{}; sourceManifest=@{}; observations=$observations
}
foreach ($engine in $order) { $result.binaries[$engine]=(Get-FileHash -LiteralPath $runners[$engine]).Hash }
$result.binaries.BaselineDll=(Get-FileHash -LiteralPath ([IO.Path]::ChangeExtension($baseline,'dll'))).Hash
if ($ProtectedResident) {
    $result.os=[Environment]::OSVersion.VersionString
    $result.logicalProcessors=[Environment]::ProcessorCount
    $result.workersPerJob=4
    $result.gitBase=git -C $PSScriptRoot rev-parse HEAD
    $result.engineSources=@{}
    $engineRoot=(Resolve-Path (Join-Path $PSScriptRoot '../../rust/src')).Path
    foreach ($item in Get-ChildItem -LiteralPath $engineRoot -Filter '*.rs' -File -Recurse) {
        $result.engineSources[[IO.Path]::GetRelativePath($engineRoot,$item.FullName)]=(Get-FileHash -LiteralPath $item.FullName).Hash
    }
    $result.volumes=@{}
    $result.streamFixtures=@{}
    $result.warmups=[Collections.Generic.List[object]]::new()
    $result.cache='Resident worker shared by both engines. Warm OS cache; no purge. Source hashed before first run. One discarded warm-up per engine/drive/verification setting; empty output on each run. Independent checks and cleanup outside the timer.'
}
if ($runners.Contains('HybridWarm')) {
    $workerDll=Join-Path (Split-Path $runners.HybridWarm) 'HybridCopyWorker.dll'
    $result.binaries.HybridWorkerDll=(Get-FileHash -LiteralPath $workerDll).Hash
}
function Run([string]$Exe,[string[]]$Argv) {
    $info=[Diagnostics.ProcessStartInfo]::new($Exe)
    $info.UseShellExecute=$false
    $info.CreateNoWindow=$true
    $info.RedirectStandardOutput=$true
    $info.RedirectStandardError=$true
    foreach($arg in $Argv) { $info.ArgumentList.Add($arg) }
    $watch=[Diagnostics.Stopwatch]::StartNew()
    $proc=[Diagnostics.Process]::Start($info)
    try {
        $stdout=$proc.StandardOutput.ReadToEndAsync()
        $stderr=$proc.StandardError.ReadToEndAsync()
        if (!$proc.WaitForExit(120000)) { $proc.Kill($true); throw "Timed out: $Exe" }
        $watch.Stop()
        $err=$stderr.GetAwaiter().GetResult()
        if ($proc.ExitCode) { throw "$Exe exited $($proc.ExitCode): $err" }
        $out=$stdout.GetAwaiter().GetResult()
        [pscustomobject]@{wallMs=$watch.Elapsed.TotalMilliseconds; output=if($out.Trim()){$out | ConvertFrom-Json}; stderr=$err}
    } finally { $proc.Dispose() }
}
function Remove-Owned([string]$Path,[string]$Parent,[string]$Leaf) {
    $i=Get-Item -LiteralPath $Path -Force
    if (!$i.PSIsContainer -or $i.Attributes.HasFlag([IO.FileAttributes]::ReparsePoint) -or
        $i.FullName -cne [IO.Path]::GetFullPath((Join-Path $Parent $Leaf)) -or $i.Parent.FullName -ine $Parent) {
        throw "Unexpected test directory: $Path"
    }
    Remove-Item -LiteralPath $i.FullName -Recurse -Force
}
function Save { [IO.File]::WriteAllText($reportPath,($result|ConvertTo-Json -Depth 8)) }
function Start-Worker([string]$Exe,[string]$Name) {
    $info=[Diagnostics.ProcessStartInfo]::new($Exe)
    $info.ArgumentList.Add('serve')
    $info.UseShellExecute=$false
    $info.CreateNoWindow=$true
    $info.RedirectStandardInput=$true
    $info.RedirectStandardOutput=$true
    $info.StandardInputEncoding=[Text.UTF8Encoding]::new($false)
    $watch=[Diagnostics.Stopwatch]::StartNew()
    $hostProc=[Diagnostics.Process]::Start($info)
    try {
        $line=$hostProc.StandardOutput.ReadLineAsync()
        if (!$line.Wait(30000) -or !(($line.Result|ConvertFrom-Json).ready)) { throw 'Worker start failed' }
        $result.workerReadyMs[$Name]=$watch.Elapsed.TotalMilliseconds
        return $hostProc
    } catch { if (!$hostProc.HasExited) { $hostProc.Kill($true) }; $hostProc.Dispose(); throw }
}
function Send-Job($Process,[string]$Source,[string]$Target,[bool]$Verify,[bool]$Sibling=$false,[string[]]$StreamFiles) {
    $payload=@{source=$Source;destination=$Target;verify=$Verify}
    if ($Sibling) { $payload.sibling=$true }
    $request=$payload|ConvertTo-Json -Compress
    if ($StreamFiles.Count) {
        $destinationRoot=Join-Path $Target 'mixed'
        $sourceAtLaunch=[AtlasMetadataProbe]::ReadAll($Source,$StreamFiles)
    }
    $watch=[Diagnostics.Stopwatch]::StartNew()
    $Process.StandardInput.WriteLine($request)
    $line=$Process.StandardOutput.ReadLineAsync()
    if (!$line.Wait(120000) -or !$line.Result) { throw 'Worker response missing' }
    $watch.Stop()
    if ($StreamFiles.Count) {
        $destinationReturned=[AtlasMetadataProbe]::ReadAll($destinationRoot,$StreamFiles)
        $sourceReturned=[AtlasMetadataProbe]::ReadAll($Source,$StreamFiles)
    }
    [pscustomobject]@{
        wallMs=$watch.Elapsed.TotalMilliseconds; output=$line.Result|ConvertFrom-Json
        destinationReturned=$destinationReturned; sourceAtLaunch=$sourceAtLaunch; sourceReturned=$sourceReturned
    }
}
$workers=@{}
$result.workerReadyMs=@{}
try {
foreach ($name in $order | Where-Object { $_ -like '*Warm' }) { $workers[$name]=Start-Worker $runners[$name] $name }
if ($ProtectedResident) { $workers.Protected=Start-Worker $runners.Native 'Protected' }
foreach($drive in $Drives) {
    if ($ProtectedResident) { $result.volumes[$drive]=Get-BenchmarkVolume $drive }
    $volume=$drive+':\'
    $leaf='AtlasCopyPerf-'+[guid]::NewGuid().ToString('N')
    $owned=(New-Item -ItemType Directory -Path (Join-Path $volume $leaf)).FullName
    try {
        $src=Join-Path $owned 'mixed'
        if ($Workload -eq 'mixed') {
            $null=Run $baseline @('fixture-copy',$src)
        } elseif ($Workload -eq 'tiny') {
            $null=[IO.Directory]::CreateDirectory($src)
            $data=[byte[]]::new(8192)
            [Random]::new(1729).NextBytes($data)
            [IO.File]::WriteAllBytes((Join-Path $src 'one-file.bin'),$data)
        } else {
            $fixture=Join-Path $owned 'seed'
            $null=Run $baseline @('fixture-copy',$fixture)
            $null=[IO.Directory]::CreateDirectory($src)
            $bulk=Get-ChildItem -LiteralPath $fixture -File | Where-Object Length -eq 128MB | Select-Object -First 1
            if (!$bulk) { throw 'Missing large fixture file' }
            [IO.File]::Move($bulk.FullName,(Join-Path $src $bulk.Name))
        }
        $filesExpected=if($Workload -eq 'mixed'){513}else{1}
        $bytesExpected=switch($Workload){ 'mixed' {138412032} 'tiny' {8192} 'bulk' {134217728} }
        $manifest=(Run $baseline @('manifest',$src)).output
        $result.sourceManifest[$drive]=$manifest
        if ($ProtectedResident) {
            $streamFiles=@(Add-StreamFixture $src)
            $streamFixture=@(Get-StreamFixture $src $streamFiles)
            if ($streamFixture.Count -ne 8 -or @($streamFixture | Where-Object { $_.streams.Count -ne 3 }).Count) { throw 'Invalid ADS fixture' }
            $result.streamFixtures[$drive]=$streamFixture
            Save
        }
        foreach ($verify in $false,$true) {
            $warmNames=if ($ProtectedResident) { $order } else { $workers.Keys }
            foreach ($name in $warmNames) {
                $worker=if ($ProtectedResident) { $workers.Protected } else { $workers[$name] }
                $dst=(New-Item -ItemType Directory -Path (Join-Path $owned 'warmup')).FullName
                if ($ProtectedResident) { Reset-StreamAccess $src $streamFixture }
                $warm=Send-Job $worker $src $dst $verify ($name -eq 'Sibling') $streamFiles
                if ($ProtectedResident) {
                    $warmCheck=Test-ProtectedSample $dst $streamFixture $name $warm
                    $result.warmups.Add([ordered]@{drive=$drive; verify=$verify; engine=$name; coreMs=$warm.output.ms; check=$warmCheck})
                }
                if ($warm.output.files -ne $filesExpected -or $warm.output.errors -ne 0 -or
                    (Run $baseline @('manifest',(Join-Path $dst 'mixed'))).output.digest -cne $manifest.digest) { throw 'Warm-up copy differs' }
                Remove-Owned $dst $owned 'warmup'
            }
            for ($round=0;$round -lt $Rounds;$round++) {
                # Rotate first position; reverse every complete cycle to balance order.
                for ($step=0;$step -lt $order.Count;$step++) {
                    $index=($round+$step)%$order.Count
                    if ([Math]::Floor($round/$order.Count)%2) { $index=$order.Count-1-$index }
                    $engine=$order[$index]
                    $dst=(New-Item -ItemType Directory -Path (Join-Path $owned 'output')).FullName
                    $argv=@('copy',$src,$dst)
                    if ($verify) { $argv+='--verify' }
                    $sample=if ($ProtectedResident) {
                        Reset-StreamAccess $src $streamFixture
                        Send-Job $workers.Protected $src $dst $verify ($engine -eq 'Sibling') $streamFiles
                    } elseif ($workers.ContainsKey($engine)) { Send-Job $workers[$engine] $src $dst $verify } else { Run $runners[$engine] $argv }
                    $m=$sample.output
                    if ($ProtectedResident) { $streamCheck=Test-ProtectedSample $dst $streamFixture $engine $sample }
                    if ($m.files -ne $filesExpected -or $m.bytes -ne $bytesExpected -or $m.errors -ne 0 -or $m.skipped -ne 0) { throw "Unexpected copy result: $engine" }
                    $check=(Run $baseline @('manifest',(Join-Path $dst 'mixed'))).output
                    if ($check.digest -cne $manifest.digest -or $check.entries -ne $manifest.entries) { throw 'Output manifest mismatch' }
                    $row=[ordered]@{drive=$drive; verify=$verify; round=($round+1); position=($step+1); engine=$engine; coreMs=$m.ms; wallMs=$sample.wallMs; manifest=$check.digest}
                    if ($ProtectedResident) {
                        $row.siblingFiles=$m.siblingFiles; $row.nativeFiles=$m.nativeFiles
                        $row.files=$m.files; $row.bytes=$m.bytes; $row.check=$streamCheck
                    }
                    if ($engine -eq 'Profile') { $row.phases=$sample.stderr|ConvertFrom-Json }
                    if ($engine -like 'Hybrid*') { $row.hostRequestMs=$m.requestMs }
                    $observations.Add($row)
                    Save
                    Remove-Owned $dst $owned 'output'
                }
            }
        }
    } finally { Remove-Owned $owned $volume $leaf }
}
$result.complete=$true
if ($ProtectedResident) {
    $result.finished=[DateTimeOffset]::Now.ToString('o')
    $result.candidateTimedMetadataDifferences=@($observations | Where-Object { $_.engine -eq 'Sibling' } | ForEach-Object { $_.check.metadataDifferences }).Count
    $result.candidateWarmupMetadataDifferences=@($result.warmups | Where-Object { $_.engine -eq 'Sibling' } | ForEach-Object { $_.check.metadataDifferences }).Count
    $result.candidateMetadataMatched=$result.candidateTimedMetadataDifferences -eq 0 -and $result.candidateWarmupMetadataDifferences -eq 0
}
Save
} catch {
    if ($ProtectedResident) {
        $result.failure=$_.Exception.Message
        $result.failedAt=[DateTimeOffset]::Now.ToString('o')
        Save
    }
    throw
} finally {
    foreach ($worker in $workers.Values) {
        $worker.StandardInput.Close()
        if (!$worker.WaitForExit(5000)) { $worker.Kill($true) }
        $worker.Dispose()
    }
}
