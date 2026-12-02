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
if ($Profile) {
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
function Send-Job($Process,[string]$Source,[string]$Target,[bool]$Verify) {
    $request=@{source=$Source;destination=$Target;verify=$Verify}|ConvertTo-Json -Compress
    $watch=[Diagnostics.Stopwatch]::StartNew()
    $Process.StandardInput.WriteLine($request)
    $line=$Process.StandardOutput.ReadLineAsync()
    if (!$line.Wait(120000) -or !$line.Result) { throw 'Worker response missing' }
    $watch.Stop()
    [pscustomobject]@{wallMs=$watch.Elapsed.TotalMilliseconds; output=$line.Result|ConvertFrom-Json}
}
$workers=@{}
$result.workerReadyMs=@{}
try {
foreach ($name in $order | Where-Object { $_ -like '*Warm' }) { $workers[$name]=Start-Worker $runners[$name] $name }
foreach($drive in $Drives) {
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
        foreach ($verify in $false,$true) {
            foreach ($worker in $workers.Values) {
                $dst=(New-Item -ItemType Directory -Path (Join-Path $owned 'warmup')).FullName
                $warm=Send-Job $worker $src $dst $verify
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
                    $sample=if ($workers.ContainsKey($engine)) { Send-Job $workers[$engine] $src $dst $verify } else { Run $runners[$engine] $argv }
                    $m=$sample.output
                    if ($m.files -ne $filesExpected -or $m.bytes -ne $bytesExpected -or $m.errors -ne 0 -or $m.skipped -ne 0) { throw "Unexpected copy result: $engine" }
                    $check=(Run $baseline @('manifest',(Join-Path $dst 'mixed'))).output
                    if ($check.digest -cne $manifest.digest -or $check.entries -ne $manifest.entries) { throw 'Output manifest mismatch' }
                    $row=[ordered]@{drive=$drive; verify=$verify; round=($round+1); position=($step+1); engine=$engine; coreMs=$m.ms; wallMs=$sample.wallMs; manifest=$check.digest}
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
Save
} finally {
    foreach ($worker in $workers.Values) {
        $worker.StandardInput.Close()
        if (!$worker.WaitForExit(5000)) { $worker.Kill($true) }
        $worker.Dispose()
    }
}
