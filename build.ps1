#Requires -Version 7.2
[CmdletBinding()]
param([string]$OutputDirectory = (Join-Path $PSScriptRoot 'dist'))

$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
$dest = [IO.Directory]::CreateDirectory($ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($OutputDirectory)).FullName
$oldFlags = $env:CARGO_ENCODED_RUSTFLAGS
$oldStrip = $env:CARGO_PROFILE_RELEASE_STRIP
Push-Location $PSScriptRoot
try {
    if (!$IsWindows -or [Runtime.InteropServices.RuntimeInformation]::ProcessArchitecture -ne 'X64') {
        throw 'Atlas requires Windows x64 and the Rust MSVC toolchain.'
    }
    $manifest = 'labs/atlas-gpui/Cargo.toml'
    $flags = @("--remap-path-prefix=$HOME=/build", "--remap-path-prefix=$($HOME.Replace('\','/'))=/build")
    if ($oldFlags) { $flags = @($oldFlags) + $flags }
    $env:CARGO_ENCODED_RUSTFLAGS = $flags -join [char]31
    $env:CARGO_PROFILE_RELEASE_STRIP = 'symbols'
    $metadata = cargo metadata --manifest-path $manifest --locked --no-deps --format-version 1 | ConvertFrom-Json
    cargo build --release --manifest-path $manifest --locked --bin atlas-gpui
    $bin = Join-Path $metadata.target_directory 'release/atlas-gpui.exe'
    $version = ($metadata.packages | Where-Object name -eq 'atlas-gpui').version
    if ((Get-Item -LiteralPath $bin).VersionInfo.ProductVersion -ne $version) { throw 'Wrong desktop version' }

    # Always assemble from an empty directory. Old installations and WPF files never enter this ZIP.
    $stage = [IO.Directory]::CreateDirectory((Join-Path $dest ([guid]::NewGuid().ToString('N'))))
    try {
        $app = $stage.CreateSubdirectory('Atlas-win-x64').FullName
        Copy-Item -LiteralPath $bin -Destination (Join-Path $app 'Atlas.exe')
        Copy-Item -LiteralPath 'LICENSE' -Destination $app
        Copy-Item -LiteralPath 'labs/atlas-gpui/使用说明.txt' -Destination $app
        & ./checks/GPUI-Notices.ps1 -Destination $app
        $zip = Join-Path $dest 'Atlas-win-x64.zip'
        $pending = Join-Path $dest "$($stage.Name).zip"
        [IO.Compression.ZipFile]::CreateFromDirectory($stage.FullName,$pending,[IO.Compression.CompressionLevel]::Optimal,$false)
        [IO.File]::Move($pending,$zip,$true)
        $sha = (Get-FileHash -LiteralPath $zip).Hash.ToLowerInvariant()
        "$sha  Atlas-win-x64.zip" | Set-Content -LiteralPath (Join-Path $dest 'SHA256SUMS.txt') -Encoding ascii
        Write-Host "Atlas $version  $zip  $sha"
    } finally {
        if ($stage.Parent.FullName -eq $dest -and $stage.Name -match '^[a-f0-9]{32}$') { $stage.Delete($true) }
    }
} finally {
    Pop-Location
    $env:CARGO_ENCODED_RUSTFLAGS = $oldFlags
    $env:CARGO_PROFILE_RELEASE_STRIP = $oldStrip
}
