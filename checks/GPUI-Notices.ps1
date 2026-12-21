#Requires -Version 7.2
[CmdletBinding()]
param([Parameter(Mandatory)][string] $Destination)
$ErrorActionPreference = 'Stop'
if (![IO.Path]::IsPathFullyQualified($Destination)) {throw 'Supply a full destination path'}
$rustc = (Get-Command rustc -CommandType Application).Source
$docs = Join-Path (& $rustc --print sysroot) 'share/doc/rust'
$version = & $rustc --version
$library = Join-Path $docs 'COPYRIGHT-library.html'
if (!(Test-Path -LiteralPath $library -PathType Leaf)){throw "No Rust library copyright notices: $library"}
$encoding = [Text.UTF8Encoding]::new($false,$true)
$meta = cargo metadata --format-version=1 --locked --manifest-path "$PSScriptRoot/../labs/atlas-gpui/Cargo.toml" --filter-platform x86_64-pc-windows-msvc | ConvertFrom-Json -Depth 99
if ($LASTEXITCODE) { throw 'Cargo metadata failed' }
$packages = @{}
$nodes = @{}
foreach($p in $meta.packages){$packages[$p.id]=$p}
foreach($n in $meta.resolve.nodes){$nodes[$n.id]=$n}
if($packages[$meta.resolve.root].name -ne 'atlas-gpui'){throw 'Unexpected Cargo metadata root'}
# Metadata has already been filtered to x86_64-pc-windows-msvc by Cargo.
$seen = [System.Collections.Generic.HashSet[string]]::new()
$q = [System.Collections.Generic.Queue[string]]::new()
$q.Enqueue($meta.resolve.root)
while($q.Count){
    $id=$q.Dequeue()
    if(!$seen.Add($id)){continue}
    foreach($edge in $nodes[$id].deps) {
        if($null -notin $edge.dep_kinds.kind){continue}
        if('proc-macro' -in $packages[$edge.pkg].targets.kind){continue}
        $q.Enqueue($edge.pkg)
    }
}
# The locally patched renderer is still a third-party dependency.
$deps = @($meta.packages | Where-Object { $seen.Contains($_.id) -and ($_.source -or $_.name -eq 'gpui_renderer_d3d11') } | Sort-Object name,version)
if($deps.Count -lt 1){throw 'No Cargo dependency data'}
$doc = [Text.StringBuilder]::new()
$textEntries = [Collections.Generic.List[string]]::new()
$textIds = @{}
$choices = @{}
function Add-LicenseText([string]$body){
    $body = $body.Replace([Environment]::NewLine, [string][char]10).Trim()
    if (!$body) {throw 'Empty license'}
    $digest = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($encoding.GetBytes($body)))
    if (!$textIds.ContainsKey($digest)) {
        $idx = 'L{0:D3}' -f ($textEntries.Count+1)
        $textIds[$digest]=$idx
        $textEntries.Add("----- [$idx] -----" + [Environment]::NewLine + $body)
    }
    return $textIds[$digest]
}
function Read-License([string]$path){
    try {return [IO.File]::ReadAllText($path, $encoding)}
    catch [System.Text.DecoderFallbackException] {
        Write-Verbose ("Windows-1252 license file: "+$path)
        return [IO.File]::ReadAllText($path, [Text.Encoding]::GetEncoding(1252))
    }
}
$apache = Add-LicenseText (Read-License "$docs/licenses/Apache-2.0.txt")
[void]$doc.AppendLine('Atlas GPUI  |  Third-party licensing information')
[void]$doc.AppendLine('')
[void]$doc.AppendLine('Windows x64. This inventory covers the normal target dependencies in the locked')
[void]$doc.AppendLine('Cargo graph. Build-only tools and procedural macros are excluded. Each entry')
[void]$doc.AppendLine('shows the upstream declaration and the license selected for this distribution.')
[void]$doc.AppendLine('References in brackets identify the complete texts below. Some upstream packages')
[void]$doc.AppendLine('also include alternative licenses. The original notices are retained.')
[void]$doc.AppendLine('')
[void]$doc.AppendLine("Rust standard library  |  $version")
[void]$doc.AppendLine("Apache-2.0 [$apache]. See rust-COPYRIGHT-library.html for the standard library")
[void]$doc.AppendLine("authors, source notices, exceptions and dependency notices.")
[void]$doc.AppendLine('')
[void]$doc.AppendLine("Cargo dependencies  |  $($deps.Count)")
foreach ($p in $deps) {
    $crate = "$($p.name)-$($p.version)"
    $dir = Split-Path $p.manifest_path
    if (!(Test-Path -LiteralPath $p.manifest_path -PathType Leaf)){throw "Missing package $crate"}
    $refs = [Collections.Generic.List[string]]::new()
    $choice = switch -Regex ($p.license) {
        'Apache-2.0.+ AND Unicode-3.0' { 'Apache-2.0 AND Unicode-3.0';break }
        'Apache-2.0' { 'Apache-2.0';break }
        '^(Unlicense OR )?MIT$' { 'MIT';break }
        '^(BSD-[23]-Clause|Zlib|Unicode-3.0)$' { $p.license;break }
        default { throw "$crate unexpected declaration $($p.license)" }
    }
    $choices[$choice]++
    if($choice -match 'Apache-2.0') {$refs.Add("Apache-2.0 [$apache]")}
    $files = @(Get-ChildItem -LiteralPath $dir -File | Where-Object Name -Match '^(LICEN[CS]E|NOTICE|COPYRIGHT|PATENTS|COPYING|AUTHORS|UNLICENSE|OFL|THIRD-PARTY)([-_.]|$)' | Sort-Object Name)
    if($p.name -eq 'regex-syntax') {$files+=Get-Item -LiteralPath "$dir/src/unicode_tables/LICENSE-UNICODE"}
    if($crate -eq 'taffy-0.16.1'){
        $tf=Join-Path $PSScriptRoot 'taffy-LICENSE.txt'
        $rev='d0ab9cf7344d702d2d24774d31e5237bde989c14'
        $url="https://raw.githubusercontent.com/DioxusLabs/taffy/$rev/LICENSE"
        if((Read-License $tf) -notmatch 'Copyright \(c\) 2026 Taffy Authors'){throw 'Unexpected taffy license'}
        $refs.Add("LICENSE [$((Add-LicenseText (Read-License $tf)))]  $url")
    }
    if($crate -eq 'seahash-4.1.0' -and !$files.Count) {
        # The published crate declares MIT and supplies authors, but no standalone license file.
        $mit=(Read-License "$docs/licenses/MIT.txt").Replace('Copyright (c) <year> <copyright holders>', 'SeaHash authors listed in Cargo.toml: ticki and Tom Almeida')
        $refs.Add("Cargo.toml authors and standard MIT text [$(Add-LicenseText $mit)]")
    }
    foreach($file in $files) {
        $lid=Add-LicenseText (Read-License $file.FullName)
        if($lid -eq $apache -and $choice -match 'Apache-2.0') {continue}
        $refs.Add("$($file.Name) [$lid]")
    }
    if(!$refs.Count){throw "No license text for $crate"}
    if($choice -match 'Unicode-3.0' -and !(($files.Name -join ' ') -match 'LICENSE(-UNICODE)?\b')){throw "No Unicode texts for $crate"}
    [void]$doc.AppendLine('')
    [void]$doc.AppendLine("$($p.name) $($p.version)  |  https://crates.io/crates/$($p.name)/$($p.version)")
    if ($p.name -eq 'gpui_renderer_d3d11' -and !$p.source) {
        [void]$doc.AppendLine('  Modified by Atlas. Smaller initial glyph texture pages in directx_atlas.rs.')
    }
    [void]$doc.AppendLine("  Declared  $($p.license)  |  Selected  $choice")
    [void]$doc.AppendLine('  '+($refs -join '  |  '))
}
[void]$doc.AppendLine('')
[void]$doc.AppendLine('License and notice texts')
foreach ($entry in $textEntries) {
    [void]$doc.AppendLine('')
    [void]$doc.AppendLine($entry)
}
$result=$doc.ToString()
if($result -match '(?i)([A-Z]:[\\/]+Users[\\/])'){throw 'Unexpected private build path'}
[void][IO.Directory]::CreateDirectory($Destination)
[IO.File]::WriteAllText((Join-Path $Destination 'GPUI-NOTICES.txt'), $result, $encoding)
Copy-Item -LiteralPath $library -Destination (Join-Path $Destination 'rust-COPYRIGHT-library.html') -Force
"$($deps.Count) packages, $($textEntries.Count) distinct text entries, $version"
$choices.GetEnumerator() | Sort-Object Key | ForEach-Object { "$($_.Key)  $($_.Value)" }
