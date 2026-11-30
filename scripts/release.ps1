<#
.SYNOPSIS
    Single entry point for OpenTaskbar release packaging steps.

.DESCRIPTION
    Every step prints its own progress; the script ends with one consolidated
    summary (status, detail and failure count) and exits non-zero on failure.

    Steps: portable, msi, msix, package, manifests, all.

.EXAMPLE
    ./release.ps1 -Step portable -Runtime win-x64 -SkipTargetInstall
    ./release.ps1 -Step msi -Runtime win-x64 -InstallTool
    ./release.ps1 -Step all -Tag v0.3.5-stable
#>
[CmdletBinding()]
param (
    [ValidateSet('portable', 'msi', 'msix', 'manifests', 'package', 'all')]
    [string[]]$Step = @('all'),
    [ValidateSet('win-x64', 'win-x86')]
    [string]$Runtime = 'win-x64',
    [string]$Tag = '',
    [string]$RepoRoot = '',
    [string]$OutputDir = '',
    [string]$MsiDir = '',
    [string]$MsixDir = '',
    [string]$WixVersion = '5.0.2',
    [string]$Version = '',
    [string]$Commit = '',
    [switch]$SkipTargetInstall,
    [switch]$InstallTool,
    [switch]$SignForLocalTest,
    [switch]$Prerelease
)

$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.IO.Compression -ErrorAction SilentlyContinue

. (Join-Path $PSScriptRoot 'release/Context.ps1')

. (Join-Path $PSScriptRoot 'release/Common.ps1')

. (Join-Path $PSScriptRoot 'release/Steps.ps1')

#region Dispatch

function Get-Operations {
    param([string[]]$Steps, [string]$FallbackRuntime, [bool]$RunAll)
    $names = foreach ($name in $Steps) {
        if ($name -eq 'all') { @('portable', 'msi', 'msix', 'package', 'manifests') } else { $name }
    }
    $requested = @($names | Select-Object -Unique)
    $names = @('portable', 'msi', 'msix', 'package', 'manifests' | Where-Object { $_ -in $requested })
    $runtimes = if ($RunAll) { @('win-x64', 'win-x86') } else { @($FallbackRuntime) }
    $operations = @()
    foreach ($name in $names) {
        if ($name -in @('portable', 'msi', 'msix')) {
            foreach ($runtime in $runtimes) {
                $operations += [pscustomobject]@{
                    Step = $name; Runtime = $runtime; Name = '{0}:{1}' -f $name, ($runtime -split '-')[-1]
                }
            }
        } else {
            $operations += [pscustomobject]@{ Step = $name; Runtime = $null; Name = $name }
        }
    }
    return $operations
}

$context = New-ReleaseContext
$operations = Get-Operations -Steps $Step -FallbackRuntime $Runtime -RunAll ($Step -contains 'all')
$handlers = @{
    portable  = { param($op) Invoke-PortableStep -Context $context -TargetRuntime $op.Runtime }
    msi       = { param($op) Invoke-MsiStep -Context $context -TargetRuntime $op.Runtime }
    msix      = { param($op) Invoke-MsixStep -Context $context -TargetRuntime $op.Runtime }
    package   = { param($op) Invoke-PackageStep -Context $context }
    manifests = { param($op) Invoke-ManifestsStep -Context $context }
}

foreach ($operation in $operations) {
    $blocked = @($script:StepResults | Where-Object {
        $_.Status -ne 'OK' -and (
            ($operation.Step -in @('msi', 'msix') -and $_.Step -eq ('portable:' + (Get-ReleaseArchitecture $operation.Runtime).Name)) -or
            ($operation.Step -eq 'package') -or
            ($operation.Step -eq 'manifests' -and $_.Step -eq 'package')
        )
    })
    if ($blocked.Count -gt 0) {
        Add-StepResult -Name $operation.Name -Status 'SKIPPED' -Detail 'A prerequisite failed.'
        continue
    }
    try {
        $detail = & $handlers[$operation.Step] $operation
        Add-StepResult -Name $operation.Name -Status 'OK' -Detail ([string]$detail)
    } catch {
        Add-StepResult -Name $operation.Name -Status 'FAIL' -Detail $_.Exception.Message
        Write-Host ('  ERROR in {0}: {1}' -f $operation.Name, $_.Exception.Message) -ForegroundColor Red
    }
}

$failed = Show-StepSummary
if ($failed -gt 0) { throw "$failed release step(s) failed." }
#endregion
