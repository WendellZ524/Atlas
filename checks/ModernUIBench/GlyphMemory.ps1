#Requires -Version 7.2
# Identical Chinese file names, details view, fresh process for every run.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Baseline,
    [Parameter(Mandatory)][string]$Candidate,
    [ValidateRange(1,20)][int]$Rounds = 3
)
. "$PSScriptRoot/Input.ps1" -Gpui $Candidate
. "$PSScriptRoot/TreeMemory.ps1"
$versions = [ordered]@{baseline=$Baseline; candidate=$Candidate}
$listing = New-ProbeFolder 'glyph-memory'
$root = Split-Path -Parent $listing
$topics = '家庭装修 旅行计划 客户回访 课程笔记 健康体检 合同审查 银行贷款 校园招聘 数据迁移 电脑配置 设计评审 设备维修 读书分享 市场推广 快递收货 水电缴费 房屋租赁 会议安排 保险理赔 摄影比赛 新品发布 培训报名 节日采购 交通出行' -split ' '
$subjects = '春季预算清单 项目进度记录 费用报销凭证 时间地点确认 联系人员名单 参考资料汇总 阶段成果展示 问题跟踪反馈 操作说明草稿 年度总结归档' -split ' '
$cities = '北京 上海 广州 深圳 杭州 南京 天津 重庆 成都 武汉 厦门 苏州 合肥 长沙 青岛 昆明 沈阳 石家庄 郑州 西安 哈尔滨 宁波 乌鲁木齐 呼和浩特 贵阳 南昌 济南 兰州 太原 大连 福州 桂林 温州 无锡 珠海 香格里拉' -split ' '
$count = $topics.Length * $subjects.Length
for ($i=0; $i -lt $count; $i++) {
    $name = '{0:D3}-{1}-{2}-{3}.txt' -f $i, $cities[$i % $cities.Length], $topics[[Math]::Floor($i/$subjects.Length)], $subjects[$i % $subjects.Length]
    [IO.File]::WriteAllText((Join-Path $listing $name), '')
}
$rows = [Collections.Generic.List[object]]::new()
$report = [ordered]@{
    method='Details, fresh process, alternating order, warmup round 0 excluded. Paged to bottom and back. Key to next-frame top row title, not physical presentation. Memory after 750 ms, main process only.'
    files=$count; distinctHan=@((($cities + $topics + $subjects) -join '').ToCharArray() | Sort-Object -Unique).Count
    rounds=$Rounds; hashes=@{}; results=@{}; samples=$rows; passed=$false
}
$expected = "^Atlas GPUI \| $count/$count \|  \| thumbs=0 \| top=(\d+) \| decoded=0 \| failed=0"
$reference = $null
try {
    foreach ($label in $versions.Keys) { $report.hashes[$label] = (Get-FileHash -LiteralPath $versions[$label]).Hash }
    foreach ($round in 0..$Rounds) {
        $order = @($versions.Keys)
        if ($round % 2 -eq 0) { [array]::Reverse($order) }
        foreach ($label in $order) {
            $run = (New-Item -ItemType Directory "$root/$round-$label/fixture").FullName
            Invoke-GpuiProbe $versions[$label] $run @{source=$listing;grid=$false;find=$false} {
                param($app, $hwnd, $clock, $steps)
                $row = [ordered]@{version=$label; round=$round}
                $top = -1
                $stride = 0
                $direction = 'open'
                while ($true) {
                    $before = $clock.Elapsed.TotalMilliseconds
                    if ($direction -eq 'down') { [AtlasGpuiProbe]::Key($hwnd, $app.Id, 0x22, 0x151) }
                    if ($direction -eq 'up') { [AtlasGpuiProbe]::Key($hwnd, $app.Id, 0x21, 0x149) }
                    do {
                        $title = [AtlasGpuiProbe]::Caption($hwnd, $app.Id)
                        $elapsed = $clock.Elapsed.TotalMilliseconds - $before
                        if ($app.HasExited -or $elapsed -gt 8000) { throw "No $direction response from row $top. Last title '$title'" }
                        if ($title -match $expected -and [int]$Matches[1] -ne $top) { break }
                        [Threading.Thread]::Sleep(2)
                    } while ($true)
                    $next = [int]$Matches[1]
                    if (($direction -eq 'open' -and $next -ne 0) -or $next -ge $count -or
                        ($direction -eq 'down' -and $next -le $top) -or ($direction -eq 'up' -and $next -ge $top)) {
                        throw "Unexpected $direction movement from $top to $next"
                    }
                    if ($direction -eq 'down' -and !$stride) { $stride = $next }
                    $top = $next
                    $steps.Add([pscustomobject]@{direction=$direction;top=$top;elapsedMs=[Math]::Round($elapsed,3)})
                    if ($direction -eq 'down' -and $top + $stride + 1 -lt $count) { continue }
                    if ($direction -eq 'up' -and $top -gt 0) { continue }
                    $stage = @{open='start';down='end';up='return'}[$direction]
                    Start-Sleep -Milliseconds 750
                    if ([AtlasGpuiProbe]::Caption($hwnd, $app.Id) -notmatch $expected -or [int]$Matches[1] -ne $top) {
                        throw "Unstable $stage sample at $top"
                    }
                    $app.Refresh()
                    $row[$stage+'PrivateMiB'] = $app.PrivateMemorySize64 / 1MB
                    $row[$stage+'WorkingMiB'] = $app.WorkingSet64 / 1MB
                    if ($direction -eq 'up') { break }
                    $direction = if ($direction -eq 'open') { 'down' } else { 'up' }
                }
                [AtlasGpuiProbe]::Post($hwnd, $app.Id, 0x10, 0, 0)
                if (!$app.WaitForExit(8000) -or $app.ExitCode -ne 0) { throw "$label failed to close." }
                $row.path = $steps.top -join ','
                foreach ($way in 'down','up') {
                    $times = @($steps | Where-Object direction -eq $way | Select-Object -ExpandProperty elapsedMs | Sort-Object)
                    $row[$way+'MedianMs'] = Get-AtlasMedian $times
                    $row[$way+'P95Ms'] = $times[[Math]::Ceiling($times.Count * 0.95)-1]
                }
                $rows.Add([pscustomobject]$row)
            }
            if (!$reference) { $reference = $rows[-1].path }
            if ($reference -ne $rows[-1].path) { throw 'Different page positions across runs. Check DPI and window size.' }
        }
    }
    foreach ($label in $versions.Keys) {
        if ((Get-FileHash -LiteralPath $versions[$label]).Hash -ne $report.hashes[$label]) { throw "$label changed." }
        $group = @($rows | Where-Object { $_.version -eq $label -and $_.round -gt 0 })
        $report.results[$label] = [ordered]@{}
        foreach ($metric in $group[0].PSObject.Properties.Name -match '(MiB|Ms)$') {
            $report.results[$label][$metric] = Get-AtlasMedian $group.$metric
        }
    }
    $report.passed = $true
    $report.results | ConvertTo-Json -Depth 3
} catch {
    $report.failure = $_.Exception.Message
    throw
} finally {
    $report | ConvertTo-Json -Depth 6 | Set-Content -LiteralPath "$root/summary.json" -Encoding utf8
    Write-Host "Summary $root/summary.json"
}
