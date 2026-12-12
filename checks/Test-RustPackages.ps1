#requires -Version 7
param([switch]$Offline)
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $false # Ordinary CLI must exit with an error.
$root = Split-Path $PSScriptRoot
$build = Join-Path $root 'build-rust.ps1'
$triple = 'x86_64-pc-windows-msvc'
$oldTarget = $env:CARGO_BUILD_TARGET
$oldDir = $env:CARGO_TARGET_DIR
$temp = (New-Item -ItemType Directory -Path (Join-Path ([IO.Path]::GetTempPath()) ([guid]::NewGuid()))).FullName
try {
    $env:CARGO_TARGET_DIR = Join-Path $temp 'target'
    $source = Join-Path $temp 'sample.txt'
    Set-Content -LiteralPath $source -Value 'Atlas package check'
    foreach ($lab in $true, $false) {
        # Leave the opposite variant in release/ before building for an explicit target.
        $env:CARGO_BUILD_TARGET = $null
        & $build -Offline:$Offline -SiblingCopyLab:(!$lab)
        $env:CARGO_BUILD_TARGET = $triple
        & $build -Offline:$Offline -SiblingCopyLab:$lab
        $name = if ($lab) { 'Atlas-rust-sibling-lab-win-x64' } else { 'Atlas-rust-win-x64' }
        Expand-Archive -LiteralPath (Join-Path $root "dist/$name.zip") -DestinationPath $temp
        $package = Join-Path $temp $name
        foreach ($exe in 'atlas-rust.exe', 'atlas-bench.exe') {
            $expected = Join-Path $env:CARGO_TARGET_DIR "$triple/release/$exe"
            if ((Get-FileHash -LiteralPath "$package/$exe").Hash -ne (Get-FileHash -LiteralPath $expected).Hash) {
                throw "$name contains stale $exe"
            }
        }
        $dest = (New-Item -ItemType Directory -Path "$temp/$name-copy").FullName
        $output = & "$package/atlas-bench.exe" copy $source $dest --sibling --verify 2>&1
        if ($lab) {
            if ($LASTEXITCODE -ne 0 -or (Get-FileHash "$dest/sample.txt").Hash -ne (Get-FileHash $source).Hash) {
                throw "Lab copy failed: $output"
            }
        } elseif ($LASTEXITCODE -ne 1 -or "$output" -notmatch '--sibling requires' -or (Test-Path "$dest/sample.txt")) {
            throw "Expected ordinary package to reject --sibling: $output"
        }
    }
} finally {
    $env:CARGO_BUILD_TARGET = $oldTarget
    $env:CARGO_TARGET_DIR = $oldDir
    Remove-Item -LiteralPath $temp -Recurse -Force
}
