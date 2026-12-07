# Read-only inventory. All queries run locally under the current Windows account.
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$WarningPreference = 'SilentlyContinue'
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
Import-Module Storage
$volumes = @(Get-Volume | Where-Object { $_.DriveLetter -match '^[A-Z]$' })
$partitions = @(Get-Partition -ErrorAction SilentlyContinue)
$disks = @(Get-Disk -ErrorAction SilentlyContinue)
$physical = @(Get-PhysicalDisk -ErrorAction SilentlyContinue)
$pools = @{}
foreach ($vd in @(Get-VirtualDisk -ErrorAction SilentlyContinue)) {
    foreach ($mapped in @($vd | Get-Disk -ErrorAction SilentlyContinue)) {
        $pools[[int]$mapped.Number] = @($vd | Get-PhysicalDisk -ErrorAction SilentlyContinue)
    }
}
$rows = @(foreach ($volume in $volumes) {
    $parts = @($partitions | Where-Object { $_.DriveLetter -eq $volume.DriveLetter })
    $disk = $null
    $members = @()
    $partNumber = $null
    $diskNumber = $null
    if ($parts.Count -eq 1) {
        $partNumber = [int]$parts[0].PartitionNumber
        $disk = $disks | Where-Object Number -eq $parts[0].DiskNumber | Select-Object -First 1
    }
    if ($null -ne $disk) {
        $diskNumber = [int]$disk.Number
        if ($pools.ContainsKey([int]$disk.Number)) {
            $members = $pools[[int]$disk.Number]
        } elseif ([string]$disk.BusType -notin 'Spaces','RAID','Virtual','File Backed Virtual','iSCSI') {
            # Some USB bridges duplicate UniqueId across different attached disks.
            $matchesById = @($physical | Where-Object { $disk.UniqueId -and $_.UniqueId -eq $disk.UniqueId })
            $matchesByNumber = @($physical | Where-Object {
                $_.DeviceId -eq [string]$disk.Number -and $_.FriendlyName -eq $disk.FriendlyName -and
                [uint64]$_.Size -eq [uint64]$disk.Size
            })
            if ($matchesByNumber.Count -eq 1) { $members = $matchesByNumber }
            elseif ($matchesById.Count -eq 1 -and $matchesById[0].Size -eq $disk.Size) { $members = $matchesById }
        }
    }
    [pscustomobject]@{
        Letter = [string]$volume.DriveLetter
        VolumePath = [string]$volume.Path
        Label = [string]$volume.FileSystemLabel
        FileSystem = [string]$volume.FileSystem
        Size = [long]$volume.Size
        Free = [long]$volume.SizeRemaining
        DiskNumber = $diskNumber
        Partition = $partNumber
        Model = [string]$disk.FriendlyName
        Bus = [string]$disk.BusType
        Members = @(foreach ($member in $members) {
            [pscustomobject]@{ Model = [string]$member.FriendlyName; Bus = [string]$member.BusType
                Media = [string]$member.MediaType; Rpm = [long]$member.SpindleSpeed }
        })
    }
})
ConvertTo-Json -InputObject $rows -Depth 4 -Compress
