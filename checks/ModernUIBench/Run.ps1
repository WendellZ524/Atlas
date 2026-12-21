# Requires .NET 10 SDK, x64 MSVC and a Windows SDK with C++/WinRT headers.
[CmdletBinding()]
param(
    [string] $Directory = '.scratch/modern-ui/bench',
    [string] $Report = ('run-{0:yyyyMMdd-HHmmss}.json' -f (Get-Date)),
    [ValidateRange(1,100)] [int] $Rounds = 4,
    [string] $Wpf = 'dist/Atlas-win-x64/Atlas.exe',
    [string] $Gpui = '.scratch/modern-ui/target/release/atlas-gpui.exe',
    [int] $WpfX = 248,
    [int] $WpfY = 281,
    [int] $GpuiX = 257,
    [int] $GpuiY = 207,
    [switch] $SkipPaging,
    [switch] $BuildOnly
)
$ErrorActionPreference = 'Stop'
$project = Join-Path $PSScriptRoot 'ModernUIBench.csproj'
$bin = Join-Path $PSScriptRoot 'bin/Release/net10.0-windows'
$vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio/Installer/vswhere.exe'
$vs = & $vswhere -latest -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
if (!$vs) { throw 'MSVC x64 build tools unavailable' }
dotnet build $project -c Release
if ($LASTEXITCODE) { throw 'Build failed' }

Push-Location $bin
try {
    $vcvars = Join-Path $vs 'VC/Auxiliary/Build/vcvars64.bat'
    $cpp = Join-Path $PSScriptRoot 'capture.cpp'
    cmd.exe /d /c "call `"$vcvars`" && cl /nologo /O2 /std:c++20 /EHsc /LD `"$cpp`" /link d3d11.lib WindowsApp.lib"
    if ($LASTEXITCODE) { throw 'Capture bridge build failed' }
} finally {
    Pop-Location
}

if ($BuildOnly) { return }
$wpfMode = if ($SkipPaging) { 'none' } else { 'uia' }
$gpuiMode = if ($SkipPaging) { 'none' } else { 'keys' }
& (Join-Path $bin 'ModernUIBench.exe') run $Directory $Rounds $Report WPF $Wpf $WpfX $WpfY $wpfMode GPUI $Gpui $GpuiX $GpuiY $gpuiMode
if ($LASTEXITCODE) { throw "Incomplete run. Inspect $Directory/$Report" }

& (Join-Path $PSScriptRoot 'Summarize.ps1') (Join-Path $Directory $Report) | Format-Table -AutoSize
