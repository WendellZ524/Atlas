#requires -Version 7
param([switch]$Fixture, [string]$ReportPath)
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $false
if ($Fixture) {
    . "$PSScriptRoot/Verification.ps1"
    $report = $ReportPath
    $results = [Collections.Generic.List[object]]::new()
    Invoke-AtlasCheck 'ok' { Invoke-AtlasTool pwsh @('-NoProfile','-Command','exit 0') }
    Invoke-AtlasCheck 'unsupported' { Invoke-AtlasTool pwsh @('-NoProfile','-Command',"'SKIP unavailable'") }
    Invoke-AtlasCheck 'error' { Invoke-AtlasTool pwsh @('-NoProfile','-Command','exit 3') }
    Invoke-AtlasCheck 'late error' { Invoke-AtlasTool pwsh @('-NoProfile','-Command',"'SKIP unavailable'; exit 4") }
    Complete-AtlasVerification
    exit 0
}
$file = [IO.Path]::GetTempFileName()
try {
    $log = & pwsh -NoProfile -File $PSCommandPath -Fixture -ReportPath $file 2>&1
    $code = $LASTEXITCODE
    $rows = Get-Content -Raw -LiteralPath $file | ConvertFrom-Json
    if (!$code -or ($rows.status -join ',') -ne 'PASS,SKIP,FAIL,FAIL' -or
        $rows[1].reason -ne 'unavailable' -or $rows[2].reason -notmatch 'exited with 3' -or
        $rows[3].reason -notmatch 'exited with 4' -or "$log" -notmatch 'Validation failed') {
        throw "Unexpected verification output ($code) $log"
    }
    Write-Output 'PASS verification status, skip reason and failure exit'
} finally {
    Remove-Item -LiteralPath $file
}
