#requires -Version 7
[CmdletBinding(DefaultParameterSetName='Standard')]
param(
    [Parameter(ParameterSetName='Standard')][switch]$Full,
    [Parameter(ParameterSetName='Standard')][switch]$Package,
    [Parameter(ParameterSetName='Standard')][switch]$ReleaseCandidate,
    [Parameter(ParameterSetName='Modules',Mandatory)]
    [ValidateSet('Shell','Browser','Transfer','Storage','Rust','Docs')][string[]]$Module,
    [Parameter(ParameterSetName='Changes',Mandatory)][switch]$Changed
)

$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $false
$report = Join-Path $PSScriptRoot 'artifacts/verification.json'
$results = [Collections.Generic.List[object]]::new()

. "$PSScriptRoot/checks/Verification.ps1"

. "$PSScriptRoot/checks/Selection.ps1"
$selectedChecks = $null
Push-Location $PSScriptRoot
try {
    [void][IO.Directory]::CreateDirectory((Split-Path $report))
    $requested = $Module
    if ($Changed) {
        $requested = @(Get-AtlasChangedModules -Paths @(Get-AtlasWorktreePaths) | Sort-Object -Unique)
        if ($requested -contains 'All') {
            Write-Host 'Shared or unknown change. Running default verification.'
            $requested = $null
        } elseif (!$requested) {
            Write-Host 'No local changes. Checking verification runner only.'
        }
    }
    if ($null -ne $requested) {
        $selectedChecks = @(Get-AtlasChecks $requested | Sort-Object -Unique)
        Write-Host "Selected checks: $($selectedChecks -join ', ')"
    }
    $cargo = (Get-Command cargo -ErrorAction SilentlyContinue | Select-Object -First 1).Source
    if (!$cargo) { $cargo = Join-Path $env:USERPROFILE '.cargo/bin/cargo.exe' }
    if ($ReleaseCandidate) {
        $Full = $true
        $candidatePath = Join-Path $PSScriptRoot 'artifacts/release-candidate.json'
        '{"status":"INITIALIZING"}' | Set-Content -LiteralPath $candidatePath
        try {
            $candidate = New-AtlasCandidateReport $cargo
        } catch {
            @{ status = 'FAIL'; reason = $_.Exception.Message } |
                ConvertTo-Json | Set-Content -LiteralPath $candidatePath
            throw
        }
        $candidate | ConvertTo-Json -Depth 6 | Set-Content -LiteralPath $candidatePath
        $archive = Join-Path $PSScriptRoot 'dist/Atlas-win-x64.zip'
    }
    Invoke-AtlasCheck 'Verification runner' { ./checks/Test-Verification.ps1 }
    Invoke-AtlasCheck 'Markdown links' { ./checks/Test-Markdown.ps1 }
    Invoke-AtlasCheck 'Performance reports' {
        Invoke-AtlasTool node @('--test','checks/CopyPerf/performance.test.mjs')
    }
    $env:Path = "$(Split-Path $cargo);$env:Path"
    Invoke-AtlasCheck 'GPUI' {
        Invoke-AtlasTool $cargo @('test','--release','--locked','--manifest-path','labs/atlas-gpui/Cargo.toml')
    }
    Invoke-AtlasCheck 'Reference library' {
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
    Invoke-AtlasCheck 'Theme' {
        Invoke-AtlasTool dotnet @('run','--project','checks/Theme','-c','Release')
    }
    Invoke-AtlasCheck 'Directory link' {
        Invoke-AtlasTool dotnet @('run','--project','checks/Workspace','-c','Release')
    }
    Invoke-AtlasCheck 'Shell sessions' {
        $matrixPath = Join-Path $PSScriptRoot 'artifacts/shell-matrix.json'
        '[]' | Set-Content -LiteralPath $matrixPath
        try {
            Invoke-AtlasTool dotnet @('run','--project','checks/Shell','-c','Release','--','--matrix',$matrixPath)
        } finally {
            $rows = @(Get-Content -Raw -LiteralPath $matrixPath | ConvertFrom-Json)
            if ($ReleaseCandidate) { $candidate.shellMatrix = $rows }
        }
        if (!$rows.Count -or $rows.status -contains 'FAIL') { throw 'Shell matrix missing or failed' }
    }
    Invoke-AtlasCheck 'Agent shell' {
        Invoke-AtlasTool dotnet @('run','--project','checks/ShellHost','-c','Release','--','--required')
    }
    foreach ($engine in 'sill','wsl') {
        Invoke-AtlasCheck "Agent $engine" {
            Invoke-AtlasTool dotnet @('run','--project','checks/ShellHost','-c','Release','--no-build','--','--optional',$engine)
        }
    }
    $skipSurface = if (!$Full -or $ReleaseCandidate) { 'Historical WPF surface only. Use -Full for comparison.' }
    Invoke-AtlasCheck 'Terminal renderer' {
        Invoke-AtlasTool dotnet @('run','--project','checks/Terminal','-c','Release')
    } -Skip $skipSurface
    Invoke-AtlasCheck 'Terminal workspace' {
        Invoke-AtlasTool dotnet @('run','--project','checks/Workspace','-c','Release','--','--desktop')
    } -Skip $skipSurface

    $rustTests = @('test','--release','--locked','--manifest-path','rust/Cargo.toml')
    Invoke-AtlasCheck 'Rust default' {
        Invoke-AtlasTool $cargo ($rustTests + @('--','--test-threads=1'))
    }
    Invoke-AtlasCheck 'Rust sibling' {
        Invoke-AtlasTool $cargo ($rustTests + @('--features','sibling-copy-lab','--','--test-threads=1'))
    }
    $skipPackage = if (!$Full -and !$Package) { 'Use -Package or -Full' }
    Invoke-AtlasCheck 'GPUI package' {
        $archive = Join-Path $PWD 'dist/Atlas-win-x64.zip'
        if ($env:GITHUB_ACTIONS -eq 'true') { Invoke-AtlasTool rustup @('component','add','rust-docs') }
        ./build.ps1
        $zipHash = (Get-FileHash -LiteralPath $archive).Hash
        if ((Get-Content -LiteralPath 'dist/SHA256SUMS.txt') -ne "$zipHash  Atlas-win-x64.zip") {throw 'ZIP checksum mismatch'}
        $zip = [IO.Compression.ZipFile]::OpenRead($archive)
        try {
            $expected = @('Atlas.exe','使用说明.txt','LICENSE','GPUI-NOTICES.txt','rust-COPYRIGHT-library.html') | ForEach-Object { "Atlas-win-x64/$_" }
            if (Compare-Object $expected $zip.Entries.FullName -CaseSensitive) { throw 'Unexpected package contents' }
            if ($zip.Entries.Length -contains 0) {throw 'Empty file in package'}
            $stream = $zip.GetEntry('Atlas-win-x64/Atlas.exe').Open()
            try { $hash = (Get-FileHash -InputStream $stream).Hash } finally { $stream.Dispose() }
            $meta = Invoke-AtlasTool $cargo @('metadata','--manifest-path','labs/atlas-gpui/Cargo.toml','--locked','--no-deps','--format-version','1') | ConvertFrom-Json
            if ($hash -ne (Get-FileHash (Join-Path $meta.target_directory 'release/atlas-gpui.exe')).Hash) {throw 'Packaged executable differs'}
        } finally { $zip.Dispose() }
        if ($ReleaseCandidate) {
            $candidate.package.archive = $archive
            $candidate.package.zipSha256 = $zipHash
        }
    } -Skip $skipPackage
    Invoke-AtlasCheck 'Live storage' {
        Invoke-AtlasTool dotnet @('run','--project','checks/Storage/StorageChecks.csproj','-c','Release')
    } -Skip $(if (!$Full -and $requested -notcontains 'Storage') { 'Use -Full on a local Windows host' })
    if ($ReleaseCandidate) {
        Invoke-AtlasCheck 'Desktop' {
            if (($results | Where-Object name -eq 'GPUI package').status -ne 'PASS') {
                throw 'Cannot run Desktop without a verified GPUI package'
            }
            Invoke-AtlasDesktopPackage $archive $candidate.package.zipSha256 $candidate.package
        } -Required
    } else {
        Invoke-AtlasCheck 'Desktop' -Skip 'Interactive desktop required, see docs/verification.md'
    }
    Invoke-AtlasCheck 'Volume benchmarks' -Skip 'Manual real disks and consent required'
    if ($ReleaseCandidate) {
        $candidate.checks = $results
        $candidate.finishedUtc = [datetime]::UtcNow.ToString('o')
        $candidate.status = if ($results.status -contains 'FAIL') { 'FAIL' } else { 'PASS' }
        $candidate | ConvertTo-Json -Depth 6 | Set-Content -LiteralPath $candidatePath -Encoding utf8
        Write-Host "Candidate report $candidatePath"
    }
} finally {
    Pop-Location
}
Complete-AtlasVerification
