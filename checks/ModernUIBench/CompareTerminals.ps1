#Requires -Version 7.2
# Compare an extracted v1.5 WPF executable to the GPUI package. Both must default to Git Bash.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Wpf,
    [Parameter(Mandatory)][string]$Gpui,
    [string]$Directory = '.scratch/modern-ui/bench',
    [ValidateRange(1,20)][int]$Rounds = 4,
    [string]$Report = ('.scratch/modern-ui/terminal-{0:yyyyMMdd-HHmmss}.json' -f (Get-Date))
)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'Input.ps1') -Gpui $Gpui
. (Join-Path $PSScriptRoot 'TreeMemory.ps1')
Add-Type -AssemblyName UIAutomationClient,UIAutomationTypes
$exe = (Resolve-Path -LiteralPath $Gpui).Path
$Wpf = (Resolve-Path -LiteralPath $Wpf).Path
$TimeoutSeconds = 25
$folder = (Resolve-Path -LiteralPath (Join-Path $Directory 'fixtures/100000')).Path

# Match Fixtures.cs without creating or changing anything in the measured directory.
$count = 0
$markers = '00000-AtlasFirst-首行.txt', '99999-AtlasLast-末行.txt'
foreach ($entry in [IO.DirectoryInfo]::new($folder).EnumerateFileSystemInfos()) {
    if ($entry -isnot [IO.FileInfo] -or $entry.Length -ne 0 -or
        $entry.Attributes.HasFlag([IO.FileAttributes]::ReparsePoint) -or
        ($markers -cnotcontains $entry.Name -and $entry.Name -cnotmatch '^(?!00000|99999)[0-9]{5}-Sample-数据\.txt$')) {
        throw "Unexpected benchmark fixture $($entry.Name)"
    }
    $count++
}
if ($count -ne 100000) { throw 'Run the window benchmark to create the large directory first.' }

function Find-Control($ui,$name) {
 $ui.FindFirst([System.Windows.Automation.TreeScope]::Descendants,[System.Windows.Automation.PropertyCondition]::new([System.Windows.Automation.AutomationElement]::AutomationIdProperty,$name))
}
function Measure-AtlasWpfTree([int]$round) {
 $start=[Diagnostics.ProcessStartInfo]::new($Wpf)
 $start.UseShellExecute=$false
 $start.ArgumentList.Add($folder)
 $tree=@()
 $clock=[diagnostics.stopwatch]::StartNew()
 $app=[diagnostics.process]::Start($start)
 try{
  do {
   Start-Sleep -Milliseconds 60
   $app.Refresh()
   if ($app.HasExited -or $clock.Elapsed.TotalSeconds -gt 20){throw 'Missing WPF window'}
  }until ($app.MainWindowHandle -ne 0)
  # WPF may briefly expose an intermediate HWND. Reacquire the root until
  # the real terminal button exists on the current desktop window.
  do{
   Start-Sleep -Milliseconds 75
   $app.Refresh()
   if($app.HasExited){throw "WPF exited before showing the terminal"}
   $btn=$null
   if($app.MainWindowHandle -ne 0){
     try {
       $ui=[System.Windows.Automation.AutomationElement]::FromHandle($app.MainWindowHandle)
       $btn=Find-Control $ui 'TerminalButton'
     } catch [System.Windows.Automation.ElementNotAvailableException] { $btn=$null }
   }
   if($clock.Elapsed.TotalSeconds -gt 25){throw 'No WPF terminal'}
  } until($btn -and $btn.Current.IsEnabled)
  $btn.GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern).Invoke()
  do{
    Start-Sleep -Milliseconds 90
    $location=Find-Control $ui 'TerminalLocation'
    if ($clock.Elapsed.TotalSeconds -gt 38){throw 'Terminal location missing'}
  } until($location -and $location.Current.Name -eq $folder)
  $readyMs=$clock.ElapsedMilliseconds
  Start-Sleep -Milliseconds 750
  $tree=@(Get-AtlasTree $app.Id)
  $treeNames=$tree.Name -join ', '
  if('bash.exe' -notin $tree.Name -or 'msedgewebview2.exe' -notin $tree.Name){throw "Unexpected: $treeNames"}
  $result=[ordered]@{round=$round;variant='WPF';readyMs=$readyMs;treePrivateMiB=[Math]::Round(($tree | Measure-Object PrivatePageCount -Sum).Sum/1MB,2);treeWorkingSetMiB=[Math]::Round(($tree|Measure-Object WorkingSetSize -Sum).Sum/1MB,2);nodes=@($tree|ForEach-Object {[ordered]@{name=$_.Name;privateBytes=$_.PrivatePageCount;workingSet=$_.WorkingSetSize}})}
 }finally{
  if(!$app.HasExited){ [void]$app.CloseMainWindow();if(!$app.WaitForExit(10000)){throw "Probe did not exit: $($app.Id)"} }
  $app.Dispose()
  if($tree.Count){ Assert-AtlasTreeExited $tree }
 }
 $result
}
$rows=@()
foreach($round in 0..$Rounds){
 $order=if($round%2){'GPUI','WPF'}else{'WPF','GPUI'}
 foreach($name in $order){
   if($name -eq 'WPF'){$r=Measure-AtlasWpfTree $round}else{$r=Measure-AtlasGpuiTree $round 'native'}
   "$round $name $($r.treePrivateMiB) MiB ($($r.nodes.count) processes)"
   $rows+=$r
   [IO.File]::WriteAllText($report,($rows|ConvertTo-Json -Depth 7))
 }
}
foreach($v in 'WPF','native'){$measured=@($rows|Where-Object {$_.variant -eq $v -and $_.round -gt 0});"$v $($measured.Count) median $(Get-AtlasMedian $measured.treePrivateMiB) MiB"}
