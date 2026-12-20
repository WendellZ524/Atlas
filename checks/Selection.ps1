function Get-AtlasChangedModules {
    param([string[]]$Paths)
    foreach ($path in $Paths) {
        switch -Regex ($path) {
            '^(docs/.*\.md$|[^/]+\.md$)' { 'Docs'; break }
            '^(src/Atlas/(Shell|Terminal|Workspace)|src/Atlas\.ShellHost|checks/(Shell|Terminal|ShellHost|Workspace))/' { 'Shell'; break }
            '^(src/Atlas|checks)/Browser/' { 'Browser'; break }
            '^(src/Atlas/Transfer|checks/(Transfer|Robocopy|RoboUI|CopyPerf))/' { 'Transfer'; break }
            '^(src/Atlas/(Scan|Storage)|checks/(Storage|Scan|MftTree|MftReader|MftPipe))/' { 'Storage'; break }
            '^(labs/atlas-gpui|checks/ModernUIBench)/' { 'Rust'; break }
            '^rust/' { 'Rust'; break }
            default { 'All' }
        }
    }
}

function Get-AtlasWorktreePaths {
    # Compare both layers independently, including both sides of moves.
    $diff = @('-c','core.quotePath=false','diff','--name-only','--no-renames')
    Invoke-AtlasTool git ($diff + '--cached')
    Invoke-AtlasTool git $diff
    Invoke-AtlasTool git @('-c','core.quotePath=false','ls-files','--others','--exclude-standard')
}

function Get-AtlasChecks {
    param([string[]]$Modules)
    'Verification runner'
    foreach ($item in $Modules) {
        switch ($item) {
            Docs { 'Markdown links' }
            Browser { 'GPUI','Reference library','Browser','Theme','Directory link' }
            Transfer { 'GPUI','Reference library','Transfer','Robocopy','RoboUI case','RoboUI queue','Performance reports' }
            Storage { 'GPUI','Reference library','Scan','MftTree','MftReader','MftPipe','Live storage' }
            Shell { 'GPUI','Reference library','Directory link','Shell sessions','Agent shell','Agent sill','Agent wsl','Terminal renderer','Terminal workspace' }
            Rust { 'GPUI','Rust default','Rust sibling' }
        }
    }
}
