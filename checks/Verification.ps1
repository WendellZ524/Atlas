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

function Complete-AtlasVerification {
    if ($results.status -contains 'FAIL') { throw "Validation failed. See $report" }
}
