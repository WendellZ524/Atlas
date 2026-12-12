#requires -Version 7
# Elevated once. The medium-integrity test process owns a user-only named pipe.
# The helper accepts a fixed, bounded operation and never receives paths or commands over IPC.
param([Parameter(Mandatory)][guid]$Nonce, [Parameter(Mandatory)][string]$RAMMap,
      [Parameter(Mandatory)][ValidateRange(1,200)][int]$Limit)
$ErrorActionPreference = 'Stop'
$hash = 'E970913798481432CD590991577089E68510B861DC669DCAB24FEB06AAE0DF52'
$identity = [Security.Principal.WindowsIdentity]::GetCurrent()
if (-not ([Security.Principal.WindowsPrincipal]::new($identity)).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
    throw 'Purge helper requires administrator consent.'
}
$pipe = [IO.Pipes.NamedPipeClientStream]::new('.', "AtlasBench-$Nonce",[IO.Pipes.PipeDirection]::InOut,
    [IO.Pipes.PipeOptions]::None,[Security.Principal.TokenImpersonationLevel]::Identification)
$stage = $null
$exe = $null
try {
    $pipe.Connect(30000)
    $reader = [IO.StreamReader]::new($pipe)
    $writer = [IO.StreamWriter]::new($pipe)
    $writer.AutoFlush = $true
    # Execute only a verified Microsoft binary from a newly created, admin-writable directory.
    $base = [Environment]::GetFolderPath([Environment+SpecialFolder]::ProgramFiles)
    $stage = Join-Path $base ("AtlasBench-" + [guid]::NewGuid().ToString('N'))
    $null = New-Item -ItemType Directory -Path $stage -ErrorAction Stop
    $exe = Join-Path $stage 'RAMMap64.exe'
    $source = [IO.File]::Open((Get-Item -LiteralPath $RAMMap).FullName,[IO.FileMode]::Open,[IO.FileAccess]::Read,[IO.FileShare]::Read)
    try {
        if ($source.Length -gt 4MB -or [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($source)) -ne $hash) {
            throw 'RAMMap input hash mismatch.'
        }
        $source.Position = 0
        $target = [IO.File]::Open($exe,[IO.FileMode]::CreateNew,[IO.FileAccess]::Write,[IO.FileShare]::None)
        try { $source.CopyTo($target) } finally { $target.Dispose() }
    } finally { $source.Dispose() }
    $sig = Get-AuthenticodeSignature -LiteralPath $exe
    if ((Get-FileHash -LiteralPath $exe).Hash -ne $hash -or $sig.Status -ne 'Valid' -or
        $sig.SignerCertificate.Subject -notmatch '^CN=Microsoft Corporation,') { throw 'RAMMap signature or hash mismatch.' }
    if ((Get-ItemPropertyValue 'HKCU:/Software/Sysinternals/RAMMap' EulaAccepted -ErrorAction SilentlyContinue) -ne 1) {
        throw 'Review and accept the RAMMap license before benchmarking.'
    }
    $writer.WriteLine('ready')
    for ($i=0; $i -lt $Limit; $i++) {
        $read = $reader.ReadLineAsync()
        if (-not $read.Wait(600000)) { break }
        $request = $read.GetAwaiter().GetResult()
        if ($request -cne 'purge') { break }
        $run = Start-Process -FilePath $exe -ArgumentList '-Et' -WorkingDirectory $stage -WindowStyle Hidden -PassThru
        try {
            if (-not $run.WaitForExit(30000)) { $run.Kill(); throw 'RAMMap timeout.' }
            if ($run.ExitCode -ne 0) { throw "RAMMap exited $($run.ExitCode)." }
        } finally { $run.Dispose() }
        $writer.WriteLine('purged')
    }
} catch {
    if ($writer) { try { $writer.WriteLine('failed') } catch {} }
    throw
} finally {
    $pipe.Dispose()
    if ($exe -and [IO.File]::Exists($exe)) { [IO.File]::Delete($exe) }
    if ($stage -and [IO.Directory]::Exists($stage)) { [IO.Directory]::Delete($stage,$false) }
}
