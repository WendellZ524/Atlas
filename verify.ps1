#requires -Version 7
[CmdletBinding()]
param([switch]$Full, [switch]$Package)

$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $false
$report = Join-Path $PSScriptRoot 'artifacts/verification.json'
$results = [Collections.Generic.List[object]]::new()

. "$PSScriptRoot/checks/Verification.ps1"

Push-Location $PSScriptRoot
try {
    [void][IO.Directory]::CreateDirectory((Split-Path $report))
    Invoke-AtlasCheck 'Verification runner' { ./checks/Test-Verification.ps1 }
    Invoke-AtlasCheck 'Markdown links' { ./checks/Test-Markdown.ps1 }
    Invoke-AtlasCheck 'Performance reports' {
        Invoke-AtlasTool node @('--test','checks/CopyPerf/performance.test.mjs')
    }
    Invoke-AtlasCheck 'WPF build' {
        Invoke-AtlasTool dotnet @('build','src/Atlas/Atlas.csproj','-c','Release')
    }
    foreach ($suite in 'Browser','Transfer','Robocopy','Scan','MftTree','MftReader','MftPipe') {
        Invoke-AtlasCheck $suite {
            Invoke-AtlasTool dotnet @('run','--project',"checks/$suite/$($suite)Checks.csproj",'-c','Release')
        }
    }
    foreach ($mode in 'case','queue') {
        Invoke-AtlasCheck "RoboUI $mode" {
            Invoke-AtlasTool dotnet @('run','--project','checks/RoboUI/RoboUIChecks.csproj','-c','Release','--',"--$mode-only")
        }
    }
    Invoke-AtlasCheck 'Directory link' {
        Invoke-AtlasTool dotnet @('run','--project','checks/Workspace','-c','Release')
    }
    Invoke-AtlasCheck 'Shell sessions' {
        Invoke-AtlasTool dotnet @('run','--project','checks/Shell','-c','Release')
    }
    Invoke-AtlasCheck 'Agent shell' {
        Invoke-AtlasTool dotnet @('run','--project','checks/ShellHost','-c','Release','--','--required')
    }
    foreach ($engine in 'sill','wsl') {
        Invoke-AtlasCheck "Agent $engine" {
            Invoke-AtlasTool dotnet @('run','--project','checks/ShellHost','-c','Release','--no-build','--','--optional',$engine)
        }
    }
    $skipSurface = if (!$Full) { 'Use -Full on Windows with WebView2 and an interactive desktop' }
    Invoke-AtlasCheck 'Terminal renderer' {
        Invoke-AtlasTool dotnet @('run','--project','checks/Terminal','-c','Release')
    } -Skip $skipSurface
    Invoke-AtlasCheck 'Terminal workspace' {
        Invoke-AtlasTool dotnet @('run','--project','checks/Workspace','-c','Release','--','--desktop')
    } -Skip $skipSurface
    $cargo = (Get-Command cargo -ErrorAction SilentlyContinue | Select-Object -First 1).Source
    if (!$cargo) { $cargo = Join-Path $env:USERPROFILE '.cargo/bin/cargo.exe' }
    $rustTests = @('test','--release','--locked','--manifest-path','rust/Cargo.toml')
    Invoke-AtlasCheck 'Rust default' {
        Invoke-AtlasTool $cargo ($rustTests + @('--','--test-threads=1'))
    }
    Invoke-AtlasCheck 'Rust sibling' {
        Invoke-AtlasTool $cargo ($rustTests + @('--features','sibling-copy-lab','--','--test-threads=1'))
    }
    $skipPackage = if (!$Full -and !$Package) { 'Use -Package or -Full' }
    Invoke-AtlasCheck 'WPF package' {
        ./build.ps1
        $zip = [IO.Compression.ZipFile]::OpenRead((Join-Path $PWD 'dist/Atlas-win-x64.zip'))
        try {
            $entry = $zip.GetEntry('Atlas-win-x64/Atlas.exe')
            if (!$entry) { throw 'Missing Atlas.exe in WPF package' }
            $stream = $entry.Open()
            try { $hash = (Get-FileHash -InputStream $stream).Hash } finally { $stream.Dispose() }
            if ($hash -ne (Get-FileHash 'dist/Atlas-win-x64/Atlas.exe').Hash) { throw 'Packaged Atlas.exe differs' }
        } finally { $zip.Dispose() }
        Invoke-AtlasTool pwsh @('-NoProfile','-File','checks/Test-ShellPackage.ps1')
    } -Skip $skipPackage
    Invoke-AtlasCheck 'Rust packages' {
        Invoke-AtlasTool pwsh @('-NoProfile','-File','checks/Test-RustPackages.ps1')
    } -Skip $skipPackage
    Invoke-AtlasCheck 'Live storage' {
        Invoke-AtlasTool dotnet @('run','--project','checks/Storage/StorageChecks.csproj','-c','Release')
    } -Skip $(if (!$Full) { 'Use -Full on a local Windows host' })
    Invoke-AtlasCheck 'Desktop' -Skip 'Interactive desktop required, see docs/verification.md'
    Invoke-AtlasCheck 'Volume benchmarks' -Skip 'Manual real disks and consent required'
} finally {
    Pop-Location
}
Complete-AtlasVerification
