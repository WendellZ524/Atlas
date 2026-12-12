#requires -Version 7
param([string]$Archive = "$PSScriptRoot/../dist/Atlas-win-x64.zip")
$ErrorActionPreference = 'Stop'
$zip = [IO.Compression.ZipFile]::OpenRead((Resolve-Path -LiteralPath $Archive))
$temp = [IO.Directory]::CreateTempSubdirectory("Atlas-PackagedShell-")
try {
    foreach ($name in 'Terminal/xterm-LICENSE.txt','Terminal/addon-fit-LICENSE.txt',
                     'Terminal/WebView2-LICENSE.txt','Terminal/WebView2-NOTICE.txt','Agent/Atlas.ShellHost.exe') {
        $entry = $zip.GetEntry("Atlas-win-x64/$name")
        if (!$entry -or !$entry.Length) { throw "Package incomplete: $name" }
    }
    $hostExe = Join-Path $temp.FullName 'Atlas.ShellHost.exe'
    [IO.Compression.ZipFileExtensions]::ExtractToFile($entry,$hostExe)
    $data = & $hostExe run --engine powershell --cwd $temp.FullName --command 'Write-Output "Atlas 中文"; exit 7'
    $code = $LASTEXITCODE
    $result = $data | ConvertFrom-Json
    if ($code -ne 7 -or $result.exitCode -ne 7 -or $result.engine -ne 'powershell' -or
        $result.stdout.Trim() -cne 'Atlas 中文' -or $result.finalCwd -ne $temp.FullName) {
        throw "Packaged CLI returned $code and $data"
    }
    foreach ($engine in 'powershell','pwsh') {
        $data = & $hostExe run --engine $engine --cwd $temp.FullName --command 'throw "example"' --maxBytes 4
        $code = $LASTEXITCODE
        $result = $data | ConvertFrom-Json
        if ($code -ne 1 -or $result.exitCode -ne 1 -or $result.finalCwd -ne $temp.FullName -or
            !$result.truncated -or !$result.stderr -or $result.stderr.Length -gt 4) {
            throw "Incorrect error boundary for $engine"
        }
    }
    Write-Output 'PASS packaged ShellHost, directory, exit code, output and terminal notices'
} finally {
    $zip.Dispose()
    if (Test-Path -LiteralPath "$($temp.FullName)/Atlas.ShellHost.exe") {
        Remove-Item -LiteralPath "$($temp.FullName)/Atlas.ShellHost.exe"
    }
    $temp.Delete()
}
