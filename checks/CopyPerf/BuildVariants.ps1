#requires -Version 7
param([switch]$Offline)
$ErrorActionPreference='Stop'
$root=(Resolve-Path (Join-Path $PSScriptRoot '../..')).Path
$out=[IO.Directory]::CreateDirectory((Join-Path $root ('.scratch/copy-variants-'+[guid]::NewGuid().ToString('N')))).FullName
$revision='79ee7ff757c02f45975c57ecad39c6b128676ee5'
$variants=[ordered]@{original=''; profile='profile-original.patch'; handle='variants/rename-handle.patch'; sibling='variants/sibling-benchmark-only.patch'; shared='variants/shared-directory.patch'}
$argsCargo=@('build','--locked','--release','--bin','atlas-bench')
if ($Offline) { $argsCargo+='--offline' }
foreach ($name in $variants.Keys) {
    $work=Join-Path $out $name
    git clone --local --quiet --no-checkout $root $work
    if ($LASTEXITCODE) { throw 'Local clone failed' }
    git -C $work -c advice.detachedHead=false checkout --quiet --detach $revision
    if ($LASTEXITCODE) { throw "Missing original revision $revision" }
    if ($variants[$name]) {
        $patchPath=Join-Path $PSScriptRoot $variants[$name]
        git -C $work apply --unidiff-zero -- $patchPath
        if ($LASTEXITCODE) { throw "Patch failed for $name" }
    }
    cargo @argsCargo --manifest-path (Join-Path $work 'rust/Cargo.toml') --target-dir (Join-Path $work 'target')
    if ($LASTEXITCODE) { throw "Build failed for $name" }
    $exe=Join-Path $out "$name.exe"
    Copy-Item -LiteralPath (Join-Path $work 'target/release/atlas-bench.exe') -Destination $exe
}
$out
