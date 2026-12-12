#requires -Version 7
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
$paths = @(git -C $root -c core.quotePath=false ls-files -- '*.md')
if ($LASTEXITCODE -or !$paths.Count) { throw 'Run in an Atlas Git checkout containing Markdown files.' }
$files = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
foreach ($path in (git -C $root -c core.quotePath=false ls-files)) {
    [void]$files.Add($path)
    $parent = [IO.Path]::GetDirectoryName($path)
    while ($parent) {
        if (!$files.Add($parent.Replace('\','/'))) { break }
        $parent = [IO.Path]::GetDirectoryName($parent)
    }
}
if ($LASTEXITCODE) { throw 'Could not read tracked paths.' }
$broken = foreach ($path in $paths) {
    $file = Join-Path $root $path
    $body = [IO.File]::ReadAllText($file)
    foreach ($link in [regex]::Matches($body, '\]\((?:<([^>]+)>|([^\s)]+))(?:\s+"[^"]*")?\)')) {
        $url = ($link.Groups[1].Value + $link.Groups[2].Value) -replace '[?#].*$',''
        if (!$url -or $url -match '^[a-z][a-z0-9+.-]*:|^//') { continue }
        $full = [IO.Path]::GetFullPath([uri]::UnescapeDataString($url), (Split-Path $file))
        $target = [IO.Path]::GetRelativePath($root, $full).Replace('\','/').TrimEnd('/')
        if (($target -ne '.' -and !$files.Contains($target)) -or !(Test-Path -LiteralPath $full)) {
            "$path -> $url"
        }
    }
}
if ($broken) { throw ("Missing local Markdown targets: " + ($broken -join ', ')) }
Write-Output "Checked local links in $($paths.Count) tracked Markdown files."
