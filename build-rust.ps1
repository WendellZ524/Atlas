#requires -Version 7
[CmdletBinding()]
param([switch]$Offline, [switch]$SiblingCopyLab)
$ErrorActionPreference = 'Stop'
$manifest = Join-Path $PSScriptRoot 'rust/Cargo.toml'
$cargo = (Get-Command cargo -ErrorAction SilentlyContinue | Select-Object -First 1).Source
if (!$cargo) { $cargo = Join-Path ([Environment]::GetFolderPath('UserProfile')) '.cargo/bin/cargo.exe' }
if (!(Test-Path -LiteralPath $cargo)){throw 'Install Rust for x86_64-pc-windows-msvc and the Visual C++ build tools with Windows SDK.'}
$common = @('--locked', '--manifest-path', $manifest)
if ($Offline) { $common += '--offline' }
if ($SiblingCopyLab) { $common += @('--features', 'sibling-copy-lab') }
$artifacts = & $cargo build --release --message-format=json-render-diagnostics @common |
    ConvertFrom-Json -AsHashtable |
    Where-Object { $_.reason -eq 'compiler-artifact' -and $_.target.kind -contains 'bin' -and $_.executable }
if ($LASTEXITCODE) { throw 'Rust release build failed' }
$metadata = & $cargo metadata --format-version 1 --filter-platform x86_64-pc-windows-msvc @common | ConvertFrom-Json
if ($LASTEXITCODE -or !$metadata.resolve.root) { throw 'Could not read the locked dependency graph' }
$dist = [IO.Directory]::CreateDirectory((Join-Path $PSScriptRoot 'dist')).FullName
$stage = [IO.Directory]::CreateDirectory((Join-Path $dist ('Rust-stage-'+[guid]::NewGuid().ToString('N')))).FullName
$name = if ($SiblingCopyLab) { 'Atlas-rust-sibling-lab-win-x64' } else { 'Atlas-rust-win-x64' }
$payload = [IO.Directory]::CreateDirectory((Join-Path $stage $name)).FullName
$archive = Join-Path $stage ($name + '.zip')
$destination = Join-Path $dist ($name + '.zip')
try {
    foreach($exe in 'atlas-rust.exe','atlas-bench.exe'){
        $matchesForExe = @($artifacts | Where-Object {
            $_.package_id -eq $metadata.resolve.root -and [IO.Path]::GetFileName($_.executable) -eq $exe
        })
        if ($matchesForExe.Count -ne 1) { throw "Expected one Cargo build artifact for $exe" }
        Copy-Item -LiteralPath $matchesForExe[0].executable -Destination $payload
    }
    foreach($file in 'LICENSE','THIRD-PARTY-NOTICES.txt'){
        Copy-Item -LiteralPath (Join-Path $PSScriptRoot $file) -Destination $payload
    }
    $notices = [IO.Directory]::CreateDirectory((Join-Path $payload 'licenses')).FullName
    foreach ($pkg in $metadata.packages) {
        if ($pkg.id -eq $metadata.resolve.root) { continue }
        $dir = Split-Path $pkg.manifest_path
        $licenses = @(Get-ChildItem -LiteralPath $dir -File | Where-Object Name -Match '^(LICENSE|COPYING|NOTICE|COPYRIGHT|UNLICENSE)([.-].*)?$')
        if (!$licenses) { throw "Missing license files for $($pkg.name) $($pkg.version)" }
        $target = [IO.Directory]::CreateDirectory((Join-Path $notices "$($pkg.name)-$($pkg.version)")).FullName
        foreach ($item in $licenses){ Copy-Item -LiteralPath $item.FullName -Destination $target }
    }
    Compress-Archive -LiteralPath $payload -DestinationPath $archive -CompressionLevel Optimal
    [IO.File]::Move($archive, $destination, $true)
    Get-FileHash -Algorithm SHA256 -LiteralPath $destination
} finally {
    $item = Get-Item -LiteralPath $stage
    if ($item.Parent.FullName -ne $dist -or $item.Name -notmatch '^Rust-stage-[0-9a-f]{32}$' -or $item.Attributes.HasFlag([IO.FileAttributes]::ReparsePoint)) { throw 'Unexpected staging root' }
    Remove-Item -LiteralPath $item.FullName -Force -Recurse
}
