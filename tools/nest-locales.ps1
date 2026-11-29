# One-off migration: flat locale catalogs -> nested by feature category.
# Uses the same prefix rules as tools/xtask/src/locale_groups.rs.
param([switch]$Reference)

$dir = if ($Reference) { 'tests/reference/locales' } else { 'crates/opentaskbar-core/locales' }
$rules = @(
    @('settings', @('Setting','SearchLabel','Dropdown','Section','Startup','Animations','Previews','HardwareAcceleration','Badges','Clock','DateStyle','Language')),
    @('dock', @('Dock','AutoHide','ResizeDock','ScrollDock','Position','Alignment','Fisheye','MiddleClick','Start','Show','Launcher','Pin','Taskbar','Tray')),
    @('themes', @('Theme','Color','Surface','Border','Opacity','Size','Font','Dark','Light')),
    @('widgets', @('Widget','DynamicIsland','Island','AiUsage','Focus','Timer','Countdown','Stopwatch','Agent','Hud','Notification')),
    @('telemetry', @('Stats','Net','SpeedTest','Gpu','Cpu','Wireless','Battery','Radio','Audio','Volume','Storage','Weather')),
    @('common', @('Error','Warning','Info','Prompt','Confirm','Yes','No','Ok','Cancel','Apply','Save','Close','Open','Remove','Delete','Add','Exit','Unpin','Terminate','Activate','Minimize','Maximize','Restore','Copy','Paste','Reset','Back','Next','Previous','Retry','Refresh','Search','Select','Enable','Disable')),
    @('shell', @('OpenTaskbar','Version','GitHub'))
)

function Get-Category([string]$key) {
    foreach ($rule in $rules) {
        foreach ($prefix in $rule[1]) {
            if ($key.StartsWith($prefix)) { return [string]$rule[0] }
        }
    }
    return 'other'
}

function Convert-JsonValue([string]$value) {
    return $value.Replace('\', '\\').Replace('"', '\"').Replace("`n", '\n').Replace("`r", '\r').Replace("`t", '\t')
}

$utf8 = New-Object System.Text.UTF8Encoding($false)
foreach ($file in Get-ChildItem $dir -Filter '*.json') {
    $data = Get-Content $file.FullName -Raw -Encoding UTF8 | ConvertFrom-Json
    $groups = [ordered]@{}
    foreach ($prop in $data.PSObject.Properties) {
        $category = Get-Category $prop.Name
        if (-not $groups.Contains($category)) { $groups[$category] = [ordered]@{} }
        $groups[$category][$prop.Name] = [string]$prop.Value
    }
    $out = New-Object System.Collections.Generic.List[string]
    $out.Add('{')
    $categoryNames = @($groups.Keys)
    for ($c = 0; $c -lt $categoryNames.Count; $c++) {
        $category = $categoryNames[$c]
        $out.Add(('  "{0}": {{' -f $category))
        $keys = @($groups[$category].Keys)
        for ($i = 0; $i -lt $keys.Count; $i++) {
            $key = $keys[$i]
            $value = Convert-JsonValue $groups[$category][$key]
            $comma = if ($i -lt $keys.Count - 1) { ',' } else { '' }
            $out.Add(('    "{0}": "{1}"{2}' -f $key, $value, $comma))
        }
        $comma = if ($c -lt $categoryNames.Count - 1) { ',' } else { '' }
        $out.Add(('  }}{0}' -f $comma))
    }
    $out.Add('}')
    [IO.File]::WriteAllText($file.FullName, ($out -join "`n") + "`n", $utf8)
    "$($file.Name): $($data.PSObject.Properties.Count) keys -> $($categoryNames.Count) categories"
}
