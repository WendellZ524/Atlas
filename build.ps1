# Build the portable Windows x64 package from the directory containing this script.
[CmdletBinding()]
param()
$ErrorActionPreference = 'Stop'
$project = Join-Path $PSScriptRoot 'src/Atlas/Atlas.csproj'
$output = Join-Path $PSScriptRoot 'dist/Atlas-win-x64'
& dotnet publish $project -c Release -r win-x64 --self-contained true -o $output `
    -p:PublishSingleFile=true -p:IncludeNativeLibrariesForSelfExtract=true `
    -p:EnableCompressionInSingleFile=true -p:DebugType=None -p:DebugSymbols=false `
    -p:RestoreSources=https://api.nuget.org/v3/index.json -p:NuGetAudit=false
if ($LASTEXITCODE -ne 0) { throw 'Publish failed.' }

# The opt-in stdio agent runs separately and needs no installed .NET SDK.
$agent = Join-Path $PSScriptRoot 'src/Atlas.ShellHost/Atlas.ShellHost.csproj'
& dotnet publish $agent -c Release -r win-x64 --self-contained true -o (Join-Path $output 'Agent') `
    -p:PublishSingleFile=true -p:IncludeNativeLibrariesForSelfExtract=true `
    -p:EnableCompressionInSingleFile=true -p:DebugType=None -p:DebugSymbols=false `
    -p:RestoreSources=https://api.nuget.org/v3/index.json -p:NuGetAudit=false
if ($LASTEXITCODE -ne 0) { throw 'Agent publish failed.' }

# Distribute the notices from the exact runtime packs selected by the installed SDK.
$assets = Get-Content -LiteralPath (Join-Path $PSScriptRoot 'src/Atlas/obj/project.assets.json') -Raw | ConvertFrom-Json
$notices = Join-Path $output 'licenses'
New-Item -ItemType Directory -Force -Path $notices | Out-Null
$packages = $assets.project.frameworks.PSObject.Properties.Value.downloadDependencies | Where-Object {
    $_.name -match '^Microsoft\.(NETCore|WindowsDesktop)\.App\.Runtime\.win-x64$'
}
if (@($packages).Count -ne 2) { throw 'Could not identify both runtime license packages.' }
foreach ($package in $packages) {
    $version = $package.version.Trim('[]').Split(',')[0].Trim()
    $relative = Join-Path $package.name.ToLowerInvariant() $version
    $base = $assets.packageFolders.PSObject.Properties.Name | ForEach-Object { Join-Path $_ $relative } |
        Where-Object { Test-Path -LiteralPath $_ } | Select-Object -First 1
    if (!$base) { throw "Runtime pack missing: $relative" }
    $prefix = "$($package.name)-$version"
    Get-ChildItem -LiteralPath $base -File | Where-Object { $_.Name -match '^(LICENSE(\.TXT)?|THIRD-PARTY-NOTICES\.TXT)$' } |
        ForEach-Object { Copy-Item -LiteralPath $_.FullName -Destination (Join-Path $notices "$prefix-$($_.Name)") -Force }
}
Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'LICENSE') -Destination (Join-Path $output 'LICENSE') -Force
$archive = Join-Path $PSScriptRoot 'dist/Atlas-win-x64.zip'
Compress-Archive -LiteralPath $output -DestinationPath $archive -CompressionLevel Fastest -Force
Write-Output $archive
