#region Configuration and output

function Get-CargoVersion([string]$ManifestPath) {
    $text = Get-Content -Raw -LiteralPath $ManifestPath
    $marker = '[workspace.package]'
    $start = $text.IndexOf($marker, [StringComparison]::Ordinal)
    if ($start -lt 0) { throw "Missing [workspace.package] in $ManifestPath" }
    $next = $text.IndexOf('[', $start + $marker.Length)
    $section = if ($next -gt $start) { $text.Substring($start, $next - $start) } else { $text.Substring($start) }
    $match = [regex]::Match($section, '(?m)^\s*version\s*=\s*"([^"]+)"')
    if (-not $match.Success) { throw "Missing workspace.package version in $ManifestPath" }
    return $match.Groups[1].Value
}

function Get-TagParts([string]$Value) {
    if ($Value -notmatch '^v(?<base>\d+\.\d+\.\d+)-(?<channel>dev(?:\.\d+)?|stable)$') {
        throw "Tag must look like v0.3.5-dev, v0.3.5-dev.2 or v0.3.5-stable (got: $Value)."
    }
    return [pscustomobject]@{ Version = $Matches['base']; Channel = $Matches['channel'] }
}

function New-ReleaseContext {
    $root = if ($RepoRoot) { (Resolve-Path -LiteralPath $RepoRoot).Path }
            else { (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '../..')).Path }
    $directories = [ordered]@{
        Output = if ($OutputDir) { $OutputDir } else { Join-Path $root 'artifacts\release' }
        Msi    = if ($MsiDir) { $MsiDir } else { Join-Path $root 'artifacts\msi-rust' }
        Msix   = if ($MsixDir) { $MsixDir } else { Join-Path $root 'artifacts\msix-rust' }
    }
    foreach ($directory in $directories.Values) {
        if (-not (Test-Path -LiteralPath $directory -PathType Container)) {
            New-Item -ItemType Directory -Path $directory -Force | Out-Null
        }
    }
    $cargoVersion = Get-CargoVersion -ManifestPath (Join-Path $root 'Cargo.toml')
    $releaseTag = if ($Tag) { $Tag }
                  elseif ($env:GITHUB_REF_NAME -and $env:GITHUB_REF_NAME -match '^v\d+\.\d+\.\d+-(dev(?:\.\d+)?|stable)$') { $env:GITHUB_REF_NAME }
                  elseif ($env:RELEASE_TAG) { $env:RELEASE_TAG }
                  elseif ($cargoVersion -match '^\d+\.\d+\.\d+-(dev(?:\.\d+)?|stable)$') { "v$cargoVersion" }
                  else { "v${cargoVersion}-dev" }
    $tagParts = Get-TagParts -Value $releaseTag
    return [pscustomobject]@{
        Root              = $root
        OutputDir         = (Resolve-Path -LiteralPath $directories.Output).Path
        MsiDir            = (Resolve-Path -LiteralPath $directories.Msi).Path
        MsixDir           = (Resolve-Path -LiteralPath $directories.Msix).Path
        Tag               = $releaseTag
        Version           = $tagParts.Version
        Channel           = $tagParts.Channel
        WixVersion        = $WixVersion
        MsixVersion       = $Version
        Commit            = $Commit
        SkipTargetInstall = [bool]$SkipTargetInstall
        InstallWix        = [bool]$InstallTool
        LocalSign         = [bool]$SignForLocalTest
        Prerelease        = [bool]($Prerelease -or $tagParts.Channel -ne 'stable')
        BuiltRuntimes     = [System.Collections.Generic.HashSet[string]]::new()
    }
}

function Write-StepHeader([string]$Message) {
    Write-Host "`n==> $Message" -ForegroundColor Cyan
}

$script:StepResults = [System.Collections.Generic.List[object]]::new()

function Add-StepResult([string]$Name, [string]$Status, [string]$Detail) {
    $script:StepResults.Add([pscustomobject]@{
        Step = $Name; Status = $Status; Detail = $Detail
    })
}

function Show-StepSummary {
    Write-Host "`n=== Release step summary ===" -ForegroundColor Cyan
    foreach ($result in $script:StepResults) {
        $color = if ($result.Status -eq 'OK') { 'Green' } else { 'Red' }
        Write-Host ('  [{0}] {1}: {2}' -f $result.Status, $result.Step, $result.Detail) -ForegroundColor $color
    }
    $ok = @($script:StepResults | Where-Object Status -eq 'OK').Count
    $failed = @($script:StepResults | Where-Object Status -eq 'FAIL').Count
    $skipped = @($script:StepResults | Where-Object Status -eq 'SKIPPED').Count
    Write-Host ('  {0} succeeded, {1} failed, {2} skipped.' -f $ok, $failed, $skipped) -ForegroundColor Cyan
    return $failed
}

#endregion
