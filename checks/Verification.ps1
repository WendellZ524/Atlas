function Invoke-AtlasCheck {
    param([string]$Name, [scriptblock]$Run, [string]$Skip, [switch]$Required)
    if ($selectedChecks -and $Name -notin $selectedChecks) { return }
    $timer = [Diagnostics.Stopwatch]::StartNew()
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
    if ($Required -and $state -eq 'SKIP') {
        $state = 'FAIL'
        $detail = "Required check skipped. $detail"
    }
    $results.Add([pscustomobject]@{ name = $Name; status = $state; reason = $detail; durationMs = $timer.ElapsedMilliseconds })
    Write-Host "[$state] $Name $detail"
    ConvertTo-Json -InputObject $results -Depth 4 | Set-Content -LiteralPath $report -Encoding utf8
}

function Invoke-AtlasTool {
    param([string]$Program, [string[]]$Arguments)
    & $Program @Arguments
    if ($LASTEXITCODE -ne 0) { throw "$Program $Arguments exited with $LASTEXITCODE" }
}

function Complete-AtlasVerification {
    if ($results.status -contains 'FAIL') { throw "Validation failed. See $report" }
}

function Invoke-AtlasDesktopPackage {
    param([string]$Archive, [string]$ExpectedHash, [System.Collections.IDictionary]$Evidence)
    $stream = [IO.File]::OpenRead($Archive)
    try {
        if ((Get-FileHash -InputStream $stream).Hash -ne $ExpectedHash) { throw 'ZIP changed after packaging' }
        $stream.Position = 0
        $temp = [IO.Directory]::CreateTempSubdirectory('Atlas-Candidate-')
        try {
            [IO.Compression.ZipFile]::ExtractToDirectory($stream, $temp.FullName)
            $exe = Join-Path $temp.FullName 'Atlas-win-x64/Atlas.exe'
            $Evidence.executable = $exe
            $Evidence.exeSha256 = (Get-FileHash -LiteralPath $exe).Hash
            foreach ($test in 'Input','Navigation','Workspace','Thumbnails','Icons','Space','FileOps','Cut','Preview','Storage','Transfer','Terminal','Shells') {
                Invoke-AtlasTool pwsh @('-NoProfile','-File',"$PSScriptRoot/ModernUIBench/$test.ps1",'-Gpui',$exe)
            }
        } finally {
            $temp.Delete($true)
        }
    } finally {
        $stream.Dispose()
    }
}

function Test-AtlasDirty {
    return @(Invoke-AtlasTool git @('status','--porcelain','--untracked-files=normal')).Count -gt 0
}

function New-AtlasCandidateReport {
    param([string]$Cargo)
    $commit = Invoke-AtlasTool git @('rev-parse','HEAD')
    $gitBash = @("$env:ProgramFiles/Git/usr/bin/bash.exe", "$env:LOCALAPPDATA/Programs/Git/usr/bin/bash.exe") |
        Where-Object { Test-Path -LiteralPath $_ } | Select-Object -First 1
    $shells = [ordered]@{
        pwsh = $PSVersionTable.PSVersion.ToString()
        windowsPowerShell = (Invoke-AtlasTool powershell.exe @('-NoProfile','-Command','$PSVersionTable.PSVersion.ToString()'))
        gitBash = if ($gitBash) { (& $gitBash --version | Select-Object -First 1) }
        wslBash = if (Test-Path 'HKCU:/Software/Microsoft/Windows/CurrentVersion/Lxss' ) {
            (& wsl.exe --exec bash --version 2>$null | Select-Object -First 1)
        }
        sill = if ($env:ATLAS_SILL_BASH -and (Test-Path -LiteralPath $env:ATLAS_SILL_BASH)) {
            (& $env:ATLAS_SILL_BASH --version | Select-Object -First 1)
        }
    }
    [ordered]@{
        status = 'RUNNING'
        startedUtc = [datetime]::UtcNow.ToString('o')
        commit = $commit
        dirty = Test-AtlasDirty
        windows = [Environment]::OSVersion.VersionString
        dotnet = Invoke-AtlasTool dotnet @('--version')
        rust = Invoke-AtlasTool (Join-Path (Split-Path $cargo) 'rustc.exe') @('--version')
        shells = $shells
        package = [ordered]@{}
    }
}
