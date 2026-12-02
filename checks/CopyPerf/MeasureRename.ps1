#requires -Version 7
param([Parameter(Mandatory)][string]$Report,[ValidatePattern('^[A-Za-z]$')][string[]]$Drives=@('Q','D'))
$ErrorActionPreference='Stop'
if (Test-Path -LiteralPath $Report) { throw 'Use an unused report path.' }
Add-Type -Path (Join-Path $PSScriptRoot 'RenameProbe.cs')
$layouts='sibling','shared','per-file'
$rows=[Collections.Generic.List[object]]::new()
foreach ($drive in $Drives) {
    $volume=$drive+':\'
    $leaf='AtlasRenameProbe-'+[guid]::NewGuid().ToString('N')
    $root=(New-Item -ItemType Directory -Path (Join-Path $volume $leaf)).FullName
    try {
        # Warm the managed harness for every layout before collecting observations.
        foreach ($layout in $layouts) { $null=[RenameProbe]::Run((Join-Path $root "warm-$layout"),$layout) }
        for($round=0;$round -lt 6;$round++) {
            for ($j=0;$j -lt 3;$j++) {
                $index=($round+$j)%3
                if ($round -ge 3) { $index=2-$index }
                $layout=$layouts[$index]
                $ms=[RenameProbe]::Run((Join-Path $root "$round-$layout"),$layout)
                $rows.Add([pscustomobject]@{drive=$drive;round=$round+1;position=$j+1;layout=$layout;wallMs=$ms})
            }
        }
    } finally {
        $i=Get-Item -LiteralPath $root -Force
        if ($i.Parent.FullName -ine $volume -or $i.Name -cne $leaf -or $i.Attributes.HasFlag([IO.FileAttributes]::ReparsePoint)) { throw 'Unexpected cleanup path.' }
        Remove-Item -LiteralPath $i.FullName -Recurse -Force
    }
}
$data=@{complete=$true;operation='MoveFileExW, no overwrite';files=512;bytesPerFile=8192;workers=4;rounds=6;observations=$rows}
[IO.File]::WriteAllText([IO.Path]::GetFullPath($Report),($data|ConvertTo-Json -Depth 4))
