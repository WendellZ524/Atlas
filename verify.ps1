#requires -Version 7
[CmdletBinding()]
param([switch]$Full, [switch]$Package)

$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $false
$report = Join-Path $PSScriptRoot 'artifacts/verification.json'
$results = [Collections.Generic.List[object]]::new()

function Invoke-AtlasCheck {
    param([string]$Name, [scriptblock]$Run, [string]$Skip)
    $state = 'PASS'
    $detail = ''
    if ($Skip) {
        $state = 'SKIP'
        $detail = $Skip
    } else {
        Write-Host "Running $Name"
        try {
            & $Run | ForEach-Object {
                if ($_ -is [string] -and $_ -match '^SKIP (.+)$') {
                    $state = 'SKIP'
                    $detail = $Matches[1]
                }
                $_
            } | Out-Host
        } catch {
            $state = 'FAIL'
            $detail = $_.Exception.Message
        }
    }
    $results.Add([pscustomobject]@{ name = $Name; status = $state; reason = $detail })
    Write-Host "[$state] $Name $detail"
    ConvertTo-Json -InputObject $results -Depth 4 | Set-Content -LiteralPath $report -Encoding utf8
}

function Invoke-AtlasTool {
    param([string]$Program, [string[]]$Arguments)
    & $Program @Arguments
    if ($LASTEXITCODE -ne 0) { throw "$Program $Arguments exited with $LASTEXITCODE" }
}

Push-Location $PSScriptRoot
try {
    [void][IO.Directory]::CreateDirectory((Split-Path $report))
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
if ($results.status -contains 'FAIL') { throw "Validation failed. See $report" }
