#requires -Version 7.2
# Compare the unmodified Windows parser to the UTF-16 adapter on MSVC.
param([switch]$Check, [switch]$Profiles, [switch]$Core, [switch]$Mixed, [string]$Output)
$ErrorActionPreference='Stop'
$root = (Resolve-Path "$PSScriptRoot/../..").Path
$relative = ".scratch/mft-match/$([guid]::NewGuid())"
$work = [IO.Directory]::CreateDirectory("$root/$relative").FullName
$rustc = (Get-Command rustc -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1).Source
if (!$rustc) { $rustc = "$HOME/.cargo/bin/rustc.exe" }
Push-Location $root
try {
    wsl.exe -d Ubuntu-24.04 -- python3 -B labs/rattle-mft/bench.py --windows-inputs $relative
    if ($LASTEXITCODE) { throw 'Fixture generation failed' }
} finally {
    Pop-Location
}
$settings = Get-Content "$work/params.json" -Raw | ConvertFrom-Json
function Invoke-MftSample($mode, $name, $passes) {
    $start = [Diagnostics.ProcessStartInfo]::new("$work/$mode.exe")
    $start.UseShellExecute = $false
    $start.CreateNoWindow = $true
    $start.RedirectStandardInput = $true
    $start.RedirectStandardOutput = $true
    $start.ArgumentList.Add([string]$settings.sizes.$name)
    $start.ArgumentList.Add([string]$passes)
    $inputFile = [IO.File]::OpenRead("$work/$name.bin")
    $p = [Diagnostics.Process]::Start($start)
    try {
        $read = $p.StandardOutput.ReadToEndAsync()
        $inputFile.CopyTo($p.StandardInput.BaseStream)
        $p.StandardInput.Close()
        $p.WaitForExit()
        if ($p.ExitCode) { throw "$name $mode failed" }
        return $read.Result
    } finally {
        $inputFile.Dispose()
        $p.Dispose()
    }
}
# The adapter comparison uses abort as in Linux. The native release
# comparison uses the standard MSVC unwind setting used by Atlas.
if (([int]$Core.IsPresent + [int]$Profiles.IsPresent + [int]$Mixed.IsPresent) -gt 1) { throw 'Choose one release profile experiment.' }
if ($Mixed) {
    $settings.rounds = 6
    $variants = [ordered]@{
        o3 = @('-C','opt-level=3')
        mixed = @('-C','opt-level=z','-C','lto=fat','-C','codegen-units=1')
        z = @('-C','opt-level=z','-C','lto=fat','-C','codegen-units=1')
    }
    $permutations = 'o3 mixed z','mixed z o3','z o3 mixed','z mixed o3','mixed o3 z','o3 z mixed'
    $native = [IO.File]::ReadAllText("$work/native.rs")
    $boundary = $native.IndexOf("`n}`nuse std::os::windows::ffi::OsStrExt;")
    if ($boundary -lt 0) { throw 'Unexpected parser module' }
    $prefix = "mod record {`n"
    $coreSrc = $native.Substring($prefix.Length, $boundary - $prefix.Length).Replace('pub(super)', 'pub')
    [IO.File]::WriteAllText("$work/record.rs", $coreSrc)
    [IO.File]::WriteAllText("$work/driver.rs", $native.Substring($boundary+3))
} elseif ($Core) {
    $settings.rounds = 6
    $variants = [ordered]@{
        o3 = @('-C','opt-level=3')
        fat = @('-C','opt-level=3','-C','lto=fat','-C','codegen-units=1')
        thin = @('-C','opt-level=3','-C','lto=thin','-C','codegen-units=1')
    }
    $permutations = 'o3 fat thin','fat thin o3','thin o3 fat','thin fat o3','fat o3 thin','o3 thin fat'
} elseif ($Profiles) {
    $settings.rounds = 6
    $variants = [ordered]@{
        o3 = @('-C','opt-level=3')
        s = @('-C','opt-level=s','-C','lto=fat','-C','codegen-units=1')
        z = @('-C','opt-level=z','-C','lto=fat','-C','codegen-units=1')
    }
    $permutations = 'o3 s z','s z o3','z o3 s','z s o3','s o3 z','o3 z s'
} else {
    $variants = [ordered]@{
        native = @('-C','opt-level=3','-C','panic=abort')
        main = @('-C','opt-level=3','-C','panic=abort')
    }
}
foreach ($mode in $variants.Keys) {
    $source = if ($Profiles -or $Core -or $Mixed) { 'native' } else { $mode }
    $opts = $variants[$mode]
    if ($Mixed) {
        $source = 'driver'
        $level = if ($mode -eq 'z') { 'z' } else { '3' }
        $coreOpts = @('-C', "opt-level=$level", '-C', 'embed-bitcode=yes')
        if ($mode -ne 'o3') { $coreOpts += @('-C','codegen-units=1') }
        & $rustc --edition=2024 @coreOpts --crate-type=rlib "$work/record.rs" -o "$work/librecord.rlib"
        if ($LASTEXITCODE) { throw "Failed to compile record.rlib" }
        $opts = $opts + @('--extern',"record=$work/librecord.rlib")
    }
    & $rustc --edition=2024 @opts -C strip=symbols "$work/$source.rs" -o "$work/$mode.exe"
    if ($LASTEXITCODE) { throw "rustc failed for $mode" }
    foreach ($name in 'edges','files','fragmented') {
        $actual = Invoke-MftSample $mode $name 0
        if ($actual -cne [IO.File]::ReadAllText("$work/$name.txt")) { throw "Output mismatch on $mode $name" }
    }
    Write-Host "$mode matched all reference rows"
}
if ($Check) { return }
$data = foreach ($round in 0..$settings.rounds) {
    $sets = if ($round % 2) { 'files','fragmented' } else { 'fragmented','files' }
    foreach ($name in $sets) {
        if ($Profiles -or $Core -or $Mixed) {
            $index = ($round + [int]($name -eq 'files')) % 6
            $order = $permutations[$index].Split(' ')
        } else {
            $order = if (($round + [int]($name -eq 'files')) % 2) { 'native','main' } else { 'main','native' }
        }
        foreach ($mode in $order) {
            $line = (Invoke-MftSample $mode $name $settings.passes).Trim()
            $want = [IO.File]::ReadAllText("$work/$name.counters")
            if (!$line.StartsWith("$want ")) { throw "Counter mismatch for $mode $name" }
            $nanos = [long]$line.Split(' ')[4]
            [ordered]@{round=$round; mode=$mode; input=$name; ns=$nanos
                mib_s=$settings.sizes.$name*$settings.passes/1024*1e9/$nanos}
        }
    }
}
$report = [ordered]@{rustc=(& $rustc -V); settings=$settings; options=$variants; trials_including_warmup=$data}
$json = $report | ConvertTo-Json -Depth 5
if ($Output) { [IO.File]::WriteAllText($ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Output),$json) }
else { $json }
