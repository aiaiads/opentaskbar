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
)) {
        if (-not $Context.InstallWix) {
            throw "WiX v5 is required (found $installed at $tool)."
        }
        $localDir = Join-Path $Context.Root "artifacts\tools\wix-$($Context.WixVersion)"
        if (-not (Test-Path -LiteralPath $localDir -PathType Container)) {
            Write-Host "Installing pinned WiX $($Context.WixVersion) into $localDir..." -ForegroundColor Cyan
            & dotnet tool install --tool-path $localDir wix --version $Context.WixVersion | Out-Host
            if ($LASTEXITCODE -ne 0) { throw "Could not install the pinned WiX tool into $localDir." }
        }
        $tool = Join-Path $localDir 'wix.exe'
    }
    if (-not (Test-Path -LiteralPath $tool -PathType Leaf)) { throw "WiX tool is missing: $tool" }

    $extensions = ((& $tool extension list -g 2>$null) -join "`n")
    if ($extensions -notmatch ('WixToolset\.UI\.wixext\s+' + [regex]::Escape($Context.WixVersion))) {
        if (-not $Context.InstallWix) {
            throw "WiX UI extension $($Context.WixVersion) is missing (pass -InstallTool)."
        }
        & $tool extension add -g "WixToolset.UI.wixext/$($Context.WixVersion)" | Out-Host
        if ($LASTEXITCODE -ne 0) { throw "Could not add the WiX UI extension." }
    }
    return $tool
}

function Get-YamlValues([string[]]$Lines, [string]$Prefix) {
    return @($Lines | Where-Object { $_.StartsWith($Prefix) } |
        ForEach-Object { $_.Substring($Prefix.Length).Trim() })
}

#endregion

#region Steps

function Invoke-PortableStep($Context, [string]$TargetRuntime) {
    $arch = (Get-ReleaseArchitecture $TargetRuntime).Name
    $target = if ($arch -eq 'x64') { 'x86_64-pc-windows-msvc' } else { 'i686-pc-windows-msvc' }
    $manifest = Join-Path $Context.Root 'Cargo.toml'
    if (-not (Test-Path -LiteralPath $manifest -PathType Leaf)) { throw "Missing Cargo manifest: $manifest" }
    Write-StepHeader "Building portable EXE for $TargetRuntime"

    if (-not $Context.SkipTargetInstall) {
        & rustup target add $target
        if ($LASTEXITCODE -ne 0) { throw "Could not install Rust target $target." }
    }
    & cargo build --locked --manifest-path $manifest --release --target $target | Out-Host
    if ($LASTEXITCODE -ne 0) { throw "Rust release build failed for $TargetRuntime." }

    $built = Join-Path $Context.Root "artifacts\cargo\$target\release\OpenTaskBar.exe"
    if (-not (Test-Path -LiteralPath $built -PathType Leaf)) {
        throw "Expected Rust binary not found: $built"
    }
    $finalExe = Join-Path $Context.OutputDir "OpenTaskbar-$arch.exe"
    Copy-Item -LiteralPath $built -Destination $finalExe -Force

    # Compress with UPX --best (lossless, ~70% size reduction).
    $upx = Join-Path $Context.Root 'tools\upx\upx.exe'
    if (Test-Path -LiteralPath $upx -PathType Leaf) {
        Write-Host "Compressing $finalExe with UPX --best..." -ForegroundColor Cyan
        & $upx --best $finalExe
        if ($LASTEXITCODE -ne 0) { throw "UPX compression failed for $finalExe." }
        Write-Host "UPX compression complete: $finalExe" -ForegroundColor Green
    } else {
        Write-Warning "UPX not found at $upx; skipping compression."
    }

    $legacyWatchdog = Join-Path $Context.OutputDir "OpenTaskbarWatchdog-$arch.exe"
    if (Test-Path -LiteralPath $legacyWatchdog -PathType Leaf) {
        Remove-Item -LiteralPath $legacyWatchdog -Force
    }
    Write-Host "Portable EXE ready: $finalExe (watchdog embedded)." -ForegroundColor Green
    Assert-PayloadArchitecture -Path $finalExe -Runtime $TargetRuntime
    [void]$Context.BuiltRuntimes.Add($TargetRuntime)
    return $finalExe
}

function Invoke-MsiStep($Context, [string]$TargetRuntime) {
    $arch = (Get-ReleaseArchitecture $TargetRuntime).Name
    Write-StepHeader "Building MSI installer for $TargetRuntime"
    $wxs = Join-Path $Context.Root 'packaging\msi\OpenTaskbar.wxs'
    $readme = Join-Path $Context.Root 'README.md'
    $license = Join-Path $Context.Root 'LICENSE'
    foreach ($input in @($wxs, $readme, $license)) {
        if (-not (Test-Path -LiteralPath $input -PathType Leaf)) { throw "Missing MSI input: $input" }
    }
    $payload = Join-Path $Context.OutputDir "OpenTaskbar-$arch.exe"
    if (-not (Test-Path -LiteralPath $payload -PathType Leaf)) {
        throw "Missing Rust build output: $payload (run -Step portable first)."
    }
    $expectedMachine = if ($arch -eq 'x86') { 0x014C } else { 0x8664 }
    $actualMachine = Get-PeMachine -Path $payload
    if ($actualMachine -ne $expectedMachine) {
        throw ("Payload for {0} has PE machine 0x{1:X4}, expected 0x{2:X4}." -f $arch, $actualMachine, $expectedMachine)
    }
    $wix = Resolve-WixTool -Context $Context

    # WixUI_InstallDir shows a license agreement; render the MIT text as RTF.
    $escaped = (Get-Content -Raw -LiteralPath $license).
        Replace('\', '\\').Replace('{', '\{').Replace('}', '\}').
        Replace("`r`n", '\par ').Replace("`n", '\par ')
    $rtf = Join-Path $Context.MsiDir 'License.rtf'
    [IO.File]::WriteAllText($rtf, "{\rtf1\ansi\deff0{\fonttbl{\f0 Calibri;}}\f0\fs20 $escaped}", [Text.Encoding]::ASCII)

    $msiName = "OpenTaskbar-$($Context.Tag)-win-$arch.msi"
    $msiPath = Join-Path $Context.MsiDir $msiName
    if (Test-Path -LiteralPath $msiPath) { Remove-Item -LiteralPath $msiPath -Force }
    $channelField = if ($Context.Channel -eq 'stable') { '1' } else { '0' }
    $buildArgs = @(
        'build', '-nologo', '-arch', $arch, '-ext', 'WixToolset.UI.wixext',
        '-d', "Platform=$arch", '-d', "Version=$($Context.Version).$channelField",
        '-d', "Payload=$payload", '-d', "Readme=$readme",
        '-d', "License=$license", '-d', "LicenseRtf=$rtf",
        '-d', 'DowngradeText=A newer version of OpenTaskbar is already installed.',
        '-d', 'LaunchText=Launch OpenTaskbar', '-pdbtype', 'none'
    )
    $catalogs = @(Get-ChildItem -LiteralPath (Join-Path $Context.Root 'crates\opentaskbar-core\locales') -Filter '*.json' -File | Sort-Object Name)
    if ($catalogs.Count -ne 14) { throw "Expected 14 app locale catalogs, found $($catalogs.Count)." }

    # The base MSI is en-US; the other 13 UI languages ship as small transforms.
    & $wix @buildArgs -culture en-US -out $msiPath $wxs
    if ($LASTEXITCODE -ne 0) { throw "wix build failed with exit code $LASTEXITCODE." }
    if (-not (Test-Path -LiteralPath $msiPath -PathType Leaf)) { throw "WiX did not produce $msiPath" }

    $transformTemp = Join-Path $Context.MsiDir "transform-build-$arch"
    if (Test-Path -LiteralPath $transformTemp) { Remove-Item -LiteralPath $transformTemp -Recurse -Force }
    New-Item -ItemType Directory -Path $transformTemp -Force | Out-Null
    try {
        foreach ($catalog in $catalogs | Where-Object BaseName -ne 'en-US') {
            $culture = $catalog.BaseName
            $mst = Join-Path $Context.MsiDir "OpenTaskbar-$($Context.Tag)-win-$arch-$culture.mst"
            if (Test-Path -LiteralPath $mst) { Remove-Item -LiteralPath $mst -Force }
            $cultureMsi = Join-Path $transformTemp "$culture.msi"
            & $wix @buildArgs -culture $culture -out $cultureMsi $wxs
            if ($LASTEXITCODE -ne 0) { throw "wix build failed for culture $culture." }
            & $wix msi transform $msiPath $cultureMsi -out $mst -t language
            if ($LASTEXITCODE -ne 0) { throw "wix transform failed for culture $culture." }
            Write-Host ('  transform {0} ({1} KB)' -f $culture, [math]::Round((Get-Item $mst).Length / 1KB)) -ForegroundColor DarkGray
        }
    } finally {
        Remove-Item -LiteralPath $transformTemp -Recurse -Force -ErrorAction SilentlyContinue
    }

    # ICE91 (per-user folders) and ICE61 (same-version upgrades) are intentional.
    & $wix msi validate $msiPath -sice 61 -sice 91
    if ($LASTEXITCODE -ne 0) { throw "wix msi validate failed with exit code $LASTEXITCODE." }
    Write-Host "MSI ready: $msiPath" -ForegroundColor Green
    return $msiPath
}

function Invoke-MsixStep($Context, [string]$TargetRuntime) {
    $arch = (Get-ReleaseArchitecture $TargetRuntime).Name
    Write-StepHeader "Building MSIX package for $TargetRuntime"
    $manifestTemplate = Join-Path $Context.Root 'packaging\msix\AppxManifest.Rust.xml'
    $assetsDir = Join-Path $Context.Root 'packaging\msix\Assets'
    if (-not (Test-Path -LiteralPath $manifestTemplate -PathType Leaf)) {
        throw "Missing Rust MSIX manifest: $manifestTemplate"
    }
    $exe = Join-Path $Context.OutputDir "OpenTaskbar-$arch.exe"
    if (-not $Context.BuiltRuntimes.Contains($TargetRuntime)) {
        $exe = Invoke-PortableStep -Context $Context -TargetRuntime $TargetRuntime
    }
    Assert-PayloadArchitecture -Path $exe -Runtime $TargetRuntime

    $makeAppx = Get-ChildItem 'C:\Program Files (x86)\Windows Kits\10\bin' -Recurse -Filter 'makeappx.exe' -ErrorAction SilentlyContinue |
        Where-Object FullName -like '*\x64\*' | Sort-Object FullName |
        Select-Object -Last 1 -ExpandProperty FullName
    if (-not $makeAppx) { throw "makeappx.exe not found. Install the Windows 10/11 SDK." }

    $stagingDir = Join-Path $Context.MsixDir "staging-$arch"
    if (Test-Path -LiteralPath $stagingDir) { Remove-Item -LiteralPath $stagingDir -Recurse -Force }
    New-Item -ItemType Directory -Path $stagingDir -Force | Out-Null
    Copy-Item -LiteralPath $exe -Destination (Join-Path $stagingDir 'OpenTaskBar.exe') -Force
    Copy-Item -LiteralPath $assetsDir -Destination (Join-Path $stagingDir 'Assets') -Recurse -Force
    Copy-Item -LiteralPath (Join-Path $Context.Root 'README.md') -Destination (Join-Path $stagingDir 'README.md') -Force

    # MSIX identity requires four numeric components (`X.Y.Z.0`).
    $parts = ($Context.Version -split '[-+]')[0].Split('.')
    while ($parts.Length -lt 4) { $parts += '0' }
    $msixVersion = ($parts[0..3]) -join '.'
    [xml]$manifest = Get-Content -LiteralPath $manifestTemplate -Raw
    $manifest.Package.Identity.Version = $msixVersion
    $manifest.Package.Identity.ProcessorArchitecture = $arch
    [IO.File]::WriteAllText((Join-Path $stagingDir 'AppxManifest.xml'), $manifest.OuterXml, [Text.UTF8Encoding]::new($false))

    $msixPath = Join-Path $Context.MsixDir "OpenTaskbar_${msixVersion}_${arch}.msix"
    & $makeAppx pack /d $stagingDir /p $msixPath /o
    if ($LASTEXITCODE -ne 0) { throw "makeappx pack failed with exit code $LASTEXITCODE" }

    if ($Context.LocalSign) {
        $signTool = Get-ChildItem 'C:\Program Files (x86)\Windows Kits\10\bin' -Recurse -Filter 'signtool.exe' -ErrorAction SilentlyContinue |
            Where-Object FullName -like '*\x64\*' | Sort-Object FullName |
            Select-Object -Last 1 -ExpandProperty FullName
        if (-not $signTool) { throw "signtool.exe not found for local test signing." }
        $publisher = $manifest.Package.Identity.Publisher
        $cert = Get-ChildItem Cert:\CurrentUser\My | Where-Object Subject -eq $publisher | Select-Object -First 1
        if (-not $cert) {
            $cert = New-SelfSignedCertificate -Type Custom -Subject $publisher -KeyUsage DigitalSignature `
                -FriendlyName 'OpenTaskbar Rust Local MSIX Test' -CertStoreLocation 'Cert:\CurrentUser\My' `
                -TextExtension @('2.5.29.37={text}1.3.6.1.5.5.7.3.3', '2.5.29.19={text}')
        }
        & $signTool sign /fd SHA256 /sha1 $cert.Thumbprint $msixPath
        if ($LASTEXITCODE -ne 0) { throw "signtool failed with exit code $LASTEXITCODE" }
    }
    Write-Host "MSIX ready: $msixPath" -ForegroundColor Green
    return $msixPath
}

function Invoke-PackageStep($Context) {
    Write-StepHeader "Packaging release artifacts for $($Context.Tag)"
    $readme = Join-Path $Context.Root 'README.md'
    $license = Join-Path $Context.Root 'LICENSE'
    $changelog = Join-Path $Context.Root 'CHANGELOG.md'
    foreach ($input in @($readme, $license, (Join-Path $Context.Root 'Cargo.toml'))) {
        if (-not (Test-Path -LiteralPath $input -PathType Leaf)) { throw "Missing packaging input: $input" }
    }
    $crateVersion = Get-CargoVersion -ManifestPath (Join-Path $Context.Root 'Cargo.toml')

    # Remove only artifacts owned by this step so repeated runs are reproducible.
    Get-ChildItem -LiteralPath $Context.OutputDir -File -Filter "OpenTaskbar-$($Context.Tag)-*" | Remove-Item -Force
    foreach ($name in @('checksums.txt', 'release-manifest.json', 'release-notes.md')) {
        Remove-Item -LiteralPath (Join-Path $Context.OutputDir $name) -Force -ErrorAction SilentlyContinue
    }
    foreach ($arch in @('x64', 'x86')) {
        Remove-Item -LiteralPath (Join-Path $Context.OutputDir "OpenTaskbarWatchdog-$arch.exe") -Force -ErrorAction SilentlyContinue
    }

    $assets = [System.Collections.Generic.List[object]]::new()
    foreach ($arch in @('x64', 'x86')) {
        $builtExe = Join-Path $Context.OutputDir "OpenTaskbar-$arch.exe"
        if (-not (Test-Path -LiteralPath $builtExe -PathType Leaf)) {
            throw "Missing Rust build output: $builtExe (run -Step portable first)."
        }
        $expectedMachine = if ($arch -eq 'x86') { 0x014C } else { 0x8664 }
        $actualMachine = Get-PeMachine -Path $builtExe
        if ($actualMachine -ne $expectedMachine) {
            throw ("Rust executable for {0} has PE machine 0x{1:X4}, expected 0x{2:X4}." -f $arch, $actualMachine, $expectedMachine)
        }
        $exeName = "OpenTaskbar-$($Context.Tag)-win-$arch.exe"
        $zipName = "OpenTaskbar-$($Context.Tag)-win-$arch.zip"
        $exePath = Join-Path $Context.OutputDir $exeName
        $zipPath = Join-Path $Context.OutputDir $zipName
        Copy-Item -LiteralPath $builtExe -Destination $exePath -Force
        New-DeterministicZip -Destination $zipPath -Entries ([ordered]@{
            'OpenTaskBar.exe' = $builtExe; 'README.md' = $readme; 'LICENSE' = $license
        })
        Assert-ZipEntryHash -ZipPath $zipPath -EntryName 'OpenTaskBar.exe' -ExpectedHash (Get-Sha256 -Path $builtExe)

        foreach ($asset in @(
            @{ Path = $exePath; Name = $exeName; Architecture = $arch; Kind = 'rust-executable' },
            @{ Path = $zipPath; Name = $zipName; Architecture = $arch; Kind = 'rust-archive' }
        )) {
            $assets.Add([ordered]@{
                name         = $asset.Name
                architecture = $asset.Architecture
                kind         = $asset.Kind
                size         = (Get-Item -LiteralPath $asset.Path).Length
                sha256       = Get-Sha256 -Path $asset.Path
                port         = 'rust'
            })
        }
    }

    # Tagged MSI copies and .mst transforms join checksums and SLSA subjects.
    if (Test-Path -LiteralPath $Context.MsiDir -PathType Container) {
        foreach ($arch in @('x64', 'x86')) {
            $msiName = "OpenTaskbar-$($Context.Tag)-win-$arch.msi"
            $source = Join-Path $Context.MsiDir $msiName
            if (-not (Test-Path -LiteralPath $source -PathType Leaf)) { continue }
            $destination = Join-Path $Context.OutputDir $msiName
            Copy-Item -LiteralPath $source -Destination $destination -Force
            $assets.Add([ordered]@{
                name         = $msiName; architecture = $arch; kind = 'rust-installer'
                size         = (Get-Item -LiteralPath $destination).Length
                sha256       = Get-Sha256 -Path $destination; port = 'rust'
            })
        }
        Get-ChildItem -LiteralPath $Context.MsiDir -File -Filter "OpenTaskbar-$($Context.Tag)-win-*.mst" |
            Sort-Object Name | ForEach-Object {
                if ($_.Name -notmatch '-win-(x64|x86)-') {
                    throw "Cannot infer architecture from transform name: $($_.Name)"
                }
                $destination = Join-Path $Context.OutputDir $_.Name
                Copy-Item -LiteralPath $_.FullName -Destination $destination -Force
                $assets.Add([ordered]@{
                    name         = $_.Name; architecture = $Matches[1]; kind = 'rust-installer-transform'
                    size         = (Get-Item -LiteralPath $destination).Length
                    sha256       = Get-Sha256 -Path $destination; port = 'rust'
                })
            }
    }

    $checksumLines = @($assets | Sort-Object name | ForEach-Object { "$($_.sha256) *$($_.name)" })
    Write-Utf8NoBom -Path (Join-Path $Context.OutputDir 'checksums.txt') -Text ($checksumLines -join "`n")
    # Verify every row on disk before those hashes become attestation subjects.
    foreach ($line in $checksumLines) {
        if ($line -match '^([0-9a-f]{64}) \*(.+)$') {
            $path = Join-Path $Context.OutputDir $Matches[2]
            if (-not (Test-Path -LiteralPath $path -PathType Leaf)) {
                throw "checksums.txt references a missing artifact: $($Matches[2])"
            }
            $actual = Get-Sha256 -Path $path
            if ($actual -ne $Matches[1]) {
                throw "Checksum mismatch for $($Matches[2]): $actual != $($Matches[1])"
            }
        }
    }

    $manifest = [ordered]@{
        schemaVersion = 3; tag = $Context.Tag; version = $Context.Version; channel = $Context.Channel
        prerelease = [bool]$Context.Prerelease; commit = $Context.Commit
        checksumsFile = 'checksums.txt'; assets = @($assets)
        rustPort = [ordered]@{
            manifest = 'Cargo.toml'; crateVersion = $crateVersion; locales = 14; keyParity = $true
            watchdog = [ordered]@{
                embedded = $true; architectureValidatedBy = 'crates/opentaskbar-shell/build.rs'
                runtimeExtraction = 'shared app-data directory for crash recovery'
            }
        }
        verification = [ordered]@{
            checksums = 'checksums.txt (verified before attestation)'
            slsa = 'actions/attest@v4 Sigstore provenance; subjects from checksums.txt'
            virusTotal = 'optional report-only scan of release ZIPs (VIRUSTOTAL_API_KEY)'
        }
    }
    if (@($assets | Where-Object kind -eq 'rust-installer').Count -gt 0) {
        $manifest.rustInstaller = [ordered]@{
            format = 'msi'; authoring = 'packaging/msi/OpenTaskbar.wxs (WiX v5 .NET tool)'
            scope = 'per-user; no elevation required'
            folderSelection = 'WixUI_InstallDir Destination Folder with Browse'
            defaultDirectory = '%LOCALAPPDATA%\Programs\OpenTaskbar'
            startMenu = 'Start Menu and desktop shortcuts; removable from Settings > Apps'
            localization = 'en-US MSI plus 13 language transforms (.mst), one per remaining app locale'
            upgrade = 'AllowSameVersionUpgrades: newer dev/stable builds replace older ones'
        }
        $manifest.verification.msi = 'wix msi validate ICEs plus cargo xtask gate msi dialog/payload check'
    }
    Write-Utf8NoBom -Path (Join-Path $Context.OutputDir 'release-manifest.json') -Text ($manifest | ConvertTo-Json -Depth 8)
    Write-Utf8NoBom -Path (Join-Path $Context.OutputDir 'release-notes.md') -Text (
        Get-ReleaseNotes -ChangelogPath $changelog -Version $Context.Version -TagName $Context.Tag
    )
    foreach ($asset in $assets) {
        Write-Host ('  {0} [{1}, sha256 {2}]' -f $asset.name, $asset.architecture, $asset.sha256)
    }
    return "$($assets.Count) assets for $($Context.Tag)"
}

function Invoke-ManifestsStep($Context) {
    Write-StepHeader "Verifying package-manager manifests for $($Context.Tag)"
    $checksumsPath = Join-Path $Context.OutputDir 'checksums.txt'
    if (-not (Test-Path -LiteralPath $checksumsPath -PathType Leaf)) {
        throw "Missing $checksumsPath (run -Step package first)."
    }
    $hashes = @{}
    foreach ($line in Get-Content -LiteralPath $checksumsPath) {
        if ($line -match '^([0-9a-f]{64}) \*(.+)$') { $hashes[$Matches[2]] = $Matches[1] }
    }
    $winget = Join-Path $Context.OutputDir "OpenTaskbar-$($Context.Tag)-winget-installer.yaml"
    $default = Join-Path $Context.OutputDir "OpenTaskbar-$($Context.Tag)-winget-default.yaml"
    $locale = Join-Path $Context.OutputDir "OpenTaskbar-$($Context.Tag)-winget-locale-en-US.yaml"
    $scoopPath = Join-Path $Context.OutputDir "OpenTaskbar-$($Context.Tag)-scoop.json"
    foreach ($path in @($winget, $default, $locale, $scoopPath)) {
        if (-not (Test-Path -LiteralPath $path -PathType Leaf)) { throw "Manifest is missing: $path" }
    }

    $installerLines = @(Get-Content -LiteralPath $winget)
    $defaultLines = @(Get-Content -LiteralPath $default)
    $localeLines = @(Get-Content -LiteralPath $locale)
    $scoop = Get-Content -Raw -LiteralPath $scoopPath | ConvertFrom-Json
    $problems = [System.Collections.Generic.List[string]]::new()
    $single = {
        param([string]$Prefix, [string]$Expected, [string]$Message)
        $values = @(Get-YamlValues -Lines $installerLines -Prefix $Prefix)
        if ($values.Count -ne 1 -or $values[0] -ne $Expected) { $problems.Add($Message) }
    }

    & $single 'PackageIdentifier:' 'OpenTaskbar.OpenTaskbar' 'winget PackageIdentifier must be OpenTaskbar.OpenTaskbar.'
    & $single 'PackageVersion:' $Context.Version "winget PackageVersion must be $($Context.Version)."
    & $single 'ManifestVersion:' '1.10.0' 'winget ManifestVersion must be 1.10.0.'
    if ($defaultLines -notcontains 'ManifestType: defaultLocale') {
        $problems.Add('winget default manifest must declare ManifestType defaultLocale.')
    }
    foreach ($required in @('ManifestType: locale', "PackageVersion: $($Context.Version)", 'Publisher: alztrk')) {
        if ($localeLines -notcontains $required) { $problems.Add("winget locale manifest must declare $required.") }
    }
    if ((@(Get-YamlValues -Lines $installerLines -Prefix '- Architecture:')) -join ',' -ne 'x64,x86') {
        $problems.Add('winget must declare x64 and x86 installers.')
    }
    $urls = @(Get-YamlValues -Lines $installerLines -Prefix '  InstallerUrl:')
    $shaLines = @(Get-YamlValues -Lines $installerLines -Prefix '  InstallerSha256:')
    if ($urls.Count -ne 2 -or $shaLines.Count -ne 2) {
        $problems.Add('winget must have one URL and hash per architecture.')
    }
    for ($i = 0; $i -lt [math]::Min($urls.Count, $shaLines.Count); $i++) {
        $asset = $urls[$i].Split('/')[-1]
        if ($urls[$i] -notlike "*/$($Context.Tag)/*") {
            $problems.Add("winget installer URL must point at the $($Context.Tag) release: $asset")
        }
        if (-not $hashes.ContainsKey($asset) -or $hashes[$asset] -ne $shaLines[$i]) {
            $problems.Add("winget hash mismatch for $asset.")
        }
    }
    if ($scoop.version -ne $Context.Version) { $problems.Add("Scoop version must be $($Context.Version).") }
    if ($scoop.bin -ne 'OpenTaskBar.exe') { $problems.Add('Scoop bin must be OpenTaskBar.exe.') }
    if (($scoop.shortcuts | ForEach-Object { $_[0] }) -notcontains 'OpenTaskBar.exe') {
        $problems.Add('Scoop must create an OpenTaskbar shortcut.')
    }
    foreach ($key in @('64bit', '32bit')) {
        $block = $scoop.architecture.$key
        if ($null -eq $block) { $problems.Add("Scoop is missing the $key architecture."); continue }
        $asset = $block.url.Split('/')[-1]
        if ($block.url -notlike "*/$($Context.Tag)/*") {
            $problems.Add("Scoop URL must point at the $($Context.Tag) release: $asset")
        }
        if (-not $hashes.ContainsKey($asset) -or $hashes[$asset] -ne $block.hash) {
            $problems.Add("Scoop hash mismatch for $asset.")
        }
    }
    if ($problems.Count -gt 0) {
        foreach ($problem in $problems) { throw $problem }
    }
    Write-Host "Package-manager manifests OK for $($Context.Tag)." -ForegroundColor Green
    return "$($Context.Tag) manifests"
}

#endregion

#region Dispatch

function Get-Operations {
    param([string[]]$Steps, [string]$FallbackRuntime, [bool]$RunAll)
    $names = foreach ($name in $Steps) {
        if ($name -eq 'all') { @('portable', 'msi', 'msix', 'package', 'manifests') } else { $name }
    }
    $names = @($names | Select-Object -Unique)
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
)) {
        throw "Expected WiX $($Context.WixVersion), found $installed."
    }
    $extensions = ((& $tool extension list -g 2>$null) -join "`n")
    if ($extensions -notmatch ('WixToolset\.UI\.wixext\s+' + [regex]::Escape($Context.WixVersion))) {
        if (-not $Context.InstallWix) {
            throw "WiX UI extension $($Context.WixVersion) is missing (pass -InstallTool)."
        }
        & $tool extension add -g "WixToolset.UI.wixext/$($Context.WixVersion)" | Out-Host
        if ($LASTEXITCODE -ne 0) { throw "Could not add the WiX UI extension." }
    }
    return $tool
}

function Get-YamlValues([string[]]$Lines, [string]$Prefix) {
    return @($Lines | Where-Object { $_.StartsWith($Prefix) } |
        ForEach-Object { $_.Substring($Prefix.Length).Trim() })
}

#endregion

#region Steps

function Invoke-PortableStep($Context, [string]$TargetRuntime) {
    $arch = (Get-ReleaseArchitecture $TargetRuntime).Name
    $target = if ($arch -eq 'x64') { 'x86_64-pc-windows-msvc' } else { 'i686-pc-windows-msvc' }
    $manifest = Join-Path $Context.Root 'Cargo.toml'
    if (-not (Test-Path -LiteralPath $manifest -PathType Leaf)) { throw "Missing Cargo manifest: $manifest" }
    Write-StepHeader "Building portable EXE for $TargetRuntime"

    if (-not $Context.SkipTargetInstall) {
        & rustup target add $target
        if ($LASTEXITCODE -ne 0) { throw "Could not install Rust target $target." }
    }
    & cargo build --locked --manifest-path $manifest --release --target $target | Out-Host
    if ($LASTEXITCODE -ne 0) { throw "Rust release build failed for $TargetRuntime." }

    $built = Join-Path $Context.Root "artifacts\cargo\$target\release\OpenTaskBar.exe"
    if (-not (Test-Path -LiteralPath $built -PathType Leaf)) {
        throw "Expected Rust binary not found: $built"
    }
    $finalExe = Join-Path $Context.OutputDir "OpenTaskbar-$arch.exe"
    Copy-Item -LiteralPath $built -Destination $finalExe -Force

    # Compress with UPX --best (lossless, ~70% size reduction).
    $upx = Join-Path $Context.Root 'tools\upx\upx.exe'
    if (Test-Path -LiteralPath $upx -PathType Leaf) {
        Write-Host "Compressing $finalExe with UPX --best..." -ForegroundColor Cyan
        & $upx --best $finalExe
        if ($LASTEXITCODE -ne 0) { throw "UPX compression failed for $finalExe." }
        Write-Host "UPX compression complete: $finalExe" -ForegroundColor Green
    } else {
        Write-Warning "UPX not found at $upx; skipping compression."
    }

    $legacyWatchdog = Join-Path $Context.OutputDir "OpenTaskbarWatchdog-$arch.exe"
    if (Test-Path -LiteralPath $legacyWatchdog -PathType Leaf) {
        Remove-Item -LiteralPath $legacyWatchdog -Force
    }
    Write-Host "Portable EXE ready: $finalExe (watchdog embedded)." -ForegroundColor Green
    Assert-PayloadArchitecture -Path $finalExe -Runtime $TargetRuntime
    [void]$Context.BuiltRuntimes.Add($TargetRuntime)
    return $finalExe
}

function Invoke-MsiStep($Context, [string]$TargetRuntime) {
    $arch = (Get-ReleaseArchitecture $TargetRuntime).Name
    Write-StepHeader "Building MSI installer for $TargetRuntime"
    $wxs = Join-Path $Context.Root 'packaging\msi\OpenTaskbar.wxs'
    $readme = Join-Path $Context.Root 'README.md'
    $license = Join-Path $Context.Root 'LICENSE'
    foreach ($input in @($wxs, $readme, $license)) {
        if (-not (Test-Path -LiteralPath $input -PathType Leaf)) { throw "Missing MSI input: $input" }
    }
    $payload = Join-Path $Context.OutputDir "OpenTaskbar-$arch.exe"
    if (-not (Test-Path -LiteralPath $payload -PathType Leaf)) {
        throw "Missing Rust build output: $payload (run -Step portable first)."
    }
    $expectedMachine = if ($arch -eq 'x86') { 0x014C } else { 0x8664 }
    $actualMachine = Get-PeMachine -Path $payload
    if ($actualMachine -ne $expectedMachine) {
        throw ("Payload for {0} has PE machine 0x{1:X4}, expected 0x{2:X4}." -f $arch, $actualMachine, $expectedMachine)
    }
    $wix = Resolve-WixTool -Context $Context

    # WixUI_InstallDir shows a license agreement; render the MIT text as RTF.
    $escaped = (Get-Content -Raw -LiteralPath $license).
        Replace('\', '\\').Replace('{', '\{').Replace('}', '\}').
        Replace("`r`n", '\par ').Replace("`n", '\par ')
    $rtf = Join-Path $Context.MsiDir 'License.rtf'
    [IO.File]::WriteAllText($rtf, "{\rtf1\ansi\deff0{\fonttbl{\f0 Calibri;}}\f0\fs20 $escaped}", [Text.Encoding]::ASCII)

    $msiName = "OpenTaskbar-$($Context.Tag)-win-$arch.msi"
    $msiPath = Join-Path $Context.MsiDir $msiName
    if (Test-Path -LiteralPath $msiPath) { Remove-Item -LiteralPath $msiPath -Force }
    $channelField = if ($Context.Channel -eq 'stable') { '1' } else { '0' }
    $buildArgs = @(
        'build', '-nologo', '-arch', $arch, '-ext', 'WixToolset.UI.wixext',
        '-d', "Platform=$arch", '-d', "Version=$($Context.Version).$channelField",
        '-d', "Payload=$payload", '-d', "Readme=$readme",
        '-d', "License=$license", '-d', "LicenseRtf=$rtf",
        '-d', 'DowngradeText=A newer version of OpenTaskbar is already installed.',
        '-d', 'LaunchText=Launch OpenTaskbar', '-pdbtype', 'none'
    )
    $catalogs = @(Get-ChildItem -LiteralPath (Join-Path $Context.Root 'crates\opentaskbar-core\locales') -Filter '*.json' -File | Sort-Object Name)
    if ($catalogs.Count -ne 14) { throw "Expected 14 app locale catalogs, found $($catalogs.Count)." }

    # The base MSI is en-US; the other 13 UI languages ship as small transforms.
    & $wix @buildArgs -culture en-US -out $msiPath $wxs
    if ($LASTEXITCODE -ne 0) { throw "wix build failed with exit code $LASTEXITCODE." }
    if (-not (Test-Path -LiteralPath $msiPath -PathType Leaf)) { throw "WiX did not produce $msiPath" }

    $transformTemp = Join-Path $Context.MsiDir "transform-build-$arch"
    if (Test-Path -LiteralPath $transformTemp) { Remove-Item -LiteralPath $transformTemp -Recurse -Force }
    New-Item -ItemType Directory -Path $transformTemp -Force | Out-Null
    try {
        foreach ($catalog in $catalogs | Where-Object BaseName -ne 'en-US') {
            $culture = $catalog.BaseName
            $mst = Join-Path $Context.MsiDir "OpenTaskbar-$($Context.Tag)-win-$arch-$culture.mst"
            if (Test-Path -LiteralPath $mst) { Remove-Item -LiteralPath $mst -Force }
            $cultureMsi = Join-Path $transformTemp "$culture.msi"
            & $wix @buildArgs -culture $culture -out $cultureMsi $wxs
            if ($LASTEXITCODE -ne 0) { throw "wix build failed for culture $culture." }
            & $wix msi transform $msiPath $cultureMsi -out $mst -t language
            if ($LASTEXITCODE -ne 0) { throw "wix transform failed for culture $culture." }
            Write-Host ('  transform {0} ({1} KB)' -f $culture, [math]::Round((Get-Item $mst).Length / 1KB)) -ForegroundColor DarkGray
        }
    } finally {
        Remove-Item -LiteralPath $transformTemp -Recurse -Force -ErrorAction SilentlyContinue
    }

    # ICE91 (per-user folders) and ICE61 (same-version upgrades) are intentional.
    & $wix msi validate $msiPath -sice 61 -sice 91
    if ($LASTEXITCODE -ne 0) { throw "wix msi validate failed with exit code $LASTEXITCODE." }
    Write-Host "MSI ready: $msiPath" -ForegroundColor Green
    return $msiPath
}

function Invoke-MsixStep($Context, [string]$TargetRuntime) {
    $arch = (Get-ReleaseArchitecture $TargetRuntime).Name
    Write-StepHeader "Building MSIX package for $TargetRuntime"
    $manifestTemplate = Join-Path $Context.Root 'packaging\msix\AppxManifest.Rust.xml'
    $assetsDir = Join-Path $Context.Root 'packaging\msix\Assets'
    if (-not (Test-Path -LiteralPath $manifestTemplate -PathType Leaf)) {
        throw "Missing Rust MSIX manifest: $manifestTemplate"
    }
    $exe = Join-Path $Context.OutputDir "OpenTaskbar-$arch.exe"
    if (-not $Context.BuiltRuntimes.Contains($TargetRuntime)) {
        $exe = Invoke-PortableStep -Context $Context -TargetRuntime $TargetRuntime
    }
    Assert-PayloadArchitecture -Path $exe -Runtime $TargetRuntime

    $makeAppx = Get-ChildItem 'C:\Program Files (x86)\Windows Kits\10\bin' -Recurse -Filter 'makeappx.exe' -ErrorAction SilentlyContinue |
        Where-Object FullName -like '*\x64\*' | Sort-Object FullName |
        Select-Object -Last 1 -ExpandProperty FullName
    if (-not $makeAppx) { throw "makeappx.exe not found. Install the Windows 10/11 SDK." }

    $stagingDir = Join-Path $Context.MsixDir "staging-$arch"
    if (Test-Path -LiteralPath $stagingDir) { Remove-Item -LiteralPath $stagingDir -Recurse -Force }
    New-Item -ItemType Directory -Path $stagingDir -Force | Out-Null
    Copy-Item -LiteralPath $exe -Destination (Join-Path $stagingDir 'OpenTaskBar.exe') -Force
    Copy-Item -LiteralPath $assetsDir -Destination (Join-Path $stagingDir 'Assets') -Recurse -Force
    Copy-Item -LiteralPath (Join-Path $Context.Root 'README.md') -Destination (Join-Path $stagingDir 'README.md') -Force

    # MSIX identity requires four numeric components (`X.Y.Z.0`).
    $parts = ($Context.Version -split '[-+]')[0].Split('.')
    while ($parts.Length -lt 4) { $parts += '0' }
    $msixVersion = ($parts[0..3]) -join '.'
    [xml]$manifest = Get-Content -LiteralPath $manifestTemplate -Raw
    $manifest.Package.Identity.Version = $msixVersion
    $manifest.Package.Identity.ProcessorArchitecture = $arch
    [IO.File]::WriteAllText((Join-Path $stagingDir 'AppxManifest.xml'), $manifest.OuterXml, [Text.UTF8Encoding]::new($false))

    $msixPath = Join-Path $Context.MsixDir "OpenTaskbar_${msixVersion}_${arch}.msix"
    & $makeAppx pack /d $stagingDir /p $msixPath /o
    if ($LASTEXITCODE -ne 0) { throw "makeappx pack failed with exit code $LASTEXITCODE" }

    if ($Context.LocalSign) {
        $signTool = Get-ChildItem 'C:\Program Files (x86)\Windows Kits\10\bin' -Recurse -Filter 'signtool.exe' -ErrorAction SilentlyContinue |
            Where-Object FullName -like '*\x64\*' | Sort-Object FullName |
            Select-Object -Last 1 -ExpandProperty FullName
        if (-not $signTool) { throw "signtool.exe not found for local test signing." }
        $publisher = $manifest.Package.Identity.Publisher
        $cert = Get-ChildItem Cert:\CurrentUser\My | Where-Object Subject -eq $publisher | Select-Object -First 1
        if (-not $cert) {
            $cert = New-SelfSignedCertificate -Type Custom -Subject $publisher -KeyUsage DigitalSignature `
                -FriendlyName 'OpenTaskbar Rust Local MSIX Test' -CertStoreLocation 'Cert:\CurrentUser\My' `
                -TextExtension @('2.5.29.37={text}1.3.6.1.5.5.7.3.3', '2.5.29.19={text}')
        }
        & $signTool sign /fd SHA256 /sha1 $cert.Thumbprint $msixPath
        if ($LASTEXITCODE -ne 0) { throw "signtool failed with exit code $LASTEXITCODE" }
    }
    Write-Host "MSIX ready: $msixPath" -ForegroundColor Green
    return $msixPath
}

function Invoke-PackageStep($Context) {
    Write-StepHeader "Packaging release artifacts for $($Context.Tag)"
    $readme = Join-Path $Context.Root 'README.md'
    $license = Join-Path $Context.Root 'LICENSE'
    $changelog = Join-Path $Context.Root 'CHANGELOG.md'
    foreach ($input in @($readme, $license, (Join-Path $Context.Root 'Cargo.toml'))) {
        if (-not (Test-Path -LiteralPath $input -PathType Leaf)) { throw "Missing packaging input: $input" }
    }
    $crateVersion = Get-CargoVersion -ManifestPath (Join-Path $Context.Root 'Cargo.toml')

    # Remove only artifacts owned by this step so repeated runs are reproducible.
    Get-ChildItem -LiteralPath $Context.OutputDir -File -Filter "OpenTaskbar-$($Context.Tag)-*" | Remove-Item -Force
    foreach ($name in @('checksums.txt', 'release-manifest.json', 'release-notes.md')) {
        Remove-Item -LiteralPath (Join-Path $Context.OutputDir $name) -Force -ErrorAction SilentlyContinue
    }
    foreach ($arch in @('x64', 'x86')) {
        Remove-Item -LiteralPath (Join-Path $Context.OutputDir "OpenTaskbarWatchdog-$arch.exe") -Force -ErrorAction SilentlyContinue
    }

    $assets = [System.Collections.Generic.List[object]]::new()
    foreach ($arch in @('x64', 'x86')) {
        $builtExe = Join-Path $Context.OutputDir "OpenTaskbar-$arch.exe"
        if (-not (Test-Path -LiteralPath $builtExe -PathType Leaf)) {
            throw "Missing Rust build output: $builtExe (run -Step portable first)."
        }
        $expectedMachine = if ($arch -eq 'x86') { 0x014C } else { 0x8664 }
        $actualMachine = Get-PeMachine -Path $builtExe
        if ($actualMachine -ne $expectedMachine) {
            throw ("Rust executable for {0} has PE machine 0x{1:X4}, expected 0x{2:X4}." -f $arch, $actualMachine, $expectedMachine)
        }
        $exeName = "OpenTaskbar-$($Context.Tag)-win-$arch.exe"
        $zipName = "OpenTaskbar-$($Context.Tag)-win-$arch.zip"
        $exePath = Join-Path $Context.OutputDir $exeName
        $zipPath = Join-Path $Context.OutputDir $zipName
        Copy-Item -LiteralPath $builtExe -Destination $exePath -Force
        New-DeterministicZip -Destination $zipPath -Entries ([ordered]@{
            'OpenTaskBar.exe' = $builtExe; 'README.md' = $readme; 'LICENSE' = $license
        })
        Assert-ZipEntryHash -ZipPath $zipPath -EntryName 'OpenTaskBar.exe' -ExpectedHash (Get-Sha256 -Path $builtExe)

        foreach ($asset in @(
            @{ Path = $exePath; Name = $exeName; Architecture = $arch; Kind = 'rust-executable' },
            @{ Path = $zipPath; Name = $zipName; Architecture = $arch; Kind = 'rust-archive' }
        )) {
            $assets.Add([ordered]@{
                name         = $asset.Name
                architecture = $asset.Architecture
                kind         = $asset.Kind
                size         = (Get-Item -LiteralPath $asset.Path).Length
                sha256       = Get-Sha256 -Path $asset.Path
                port         = 'rust'
            })
        }
    }

    # Tagged MSI copies and .mst transforms join checksums and SLSA subjects.
    if (Test-Path -LiteralPath $Context.MsiDir -PathType Container) {
        foreach ($arch in @('x64', 'x86')) {
            $msiName = "OpenTaskbar-$($Context.Tag)-win-$arch.msi"
            $source = Join-Path $Context.MsiDir $msiName
            if (-not (Test-Path -LiteralPath $source -PathType Leaf)) { continue }
            $destination = Join-Path $Context.OutputDir $msiName
            Copy-Item -LiteralPath $source -Destination $destination -Force
            $assets.Add([ordered]@{
                name         = $msiName; architecture = $arch; kind = 'rust-installer'
                size         = (Get-Item -LiteralPath $destination).Length
                sha256       = Get-Sha256 -Path $destination; port = 'rust'
            })
        }
        Get-ChildItem -LiteralPath $Context.MsiDir -File -Filter "OpenTaskbar-$($Context.Tag)-win-*.mst" |
            Sort-Object Name | ForEach-Object {
                if ($_.Name -notmatch '-win-(x64|x86)-') {
                    throw "Cannot infer architecture from transform name: $($_.Name)"
                }
                $destination = Join-Path $Context.OutputDir $_.Name
                Copy-Item -LiteralPath $_.FullName -Destination $destination -Force
                $assets.Add([ordered]@{
                    name         = $_.Name; architecture = $Matches[1]; kind = 'rust-installer-transform'
                    size         = (Get-Item -LiteralPath $destination).Length
                    sha256       = Get-Sha256 -Path $destination; port = 'rust'
                })
            }
    }

    $checksumLines = @($assets | Sort-Object name | ForEach-Object { "$($_.sha256) *$($_.name)" })
    Write-Utf8NoBom -Path (Join-Path $Context.OutputDir 'checksums.txt') -Text ($checksumLines -join "`n")
    # Verify every row on disk before those hashes become attestation subjects.
    foreach ($line in $checksumLines) {
        if ($line -match '^([0-9a-f]{64}) \*(.+)$') {
            $path = Join-Path $Context.OutputDir $Matches[2]
            if (-not (Test-Path -LiteralPath $path -PathType Leaf)) {
                throw "checksums.txt references a missing artifact: $($Matches[2])"
            }
            $actual = Get-Sha256 -Path $path
            if ($actual -ne $Matches[1]) {
                throw "Checksum mismatch for $($Matches[2]): $actual != $($Matches[1])"
            }
        }
    }

    $manifest = [ordered]@{
        schemaVersion = 3; tag = $Context.Tag; version = $Context.Version; channel = $Context.Channel
        prerelease = [bool]$Context.Prerelease; commit = $Context.Commit
        checksumsFile = 'checksums.txt'; assets = @($assets)
        rustPort = [ordered]@{
            manifest = 'Cargo.toml'; crateVersion = $crateVersion; locales = 14; keyParity = $true
            watchdog = [ordered]@{
                embedded = $true; architectureValidatedBy = 'crates/opentaskbar-shell/build.rs'
                runtimeExtraction = 'shared app-data directory for crash recovery'
            }
        }
        verification = [ordered]@{
            checksums = 'checksums.txt (verified before attestation)'
            slsa = 'actions/attest@v4 Sigstore provenance; subjects from checksums.txt'
            virusTotal = 'optional report-only scan of release ZIPs (VIRUSTOTAL_API_KEY)'
        }
    }
    if (@($assets | Where-Object kind -eq 'rust-installer').Count -gt 0) {
        $manifest.rustInstaller = [ordered]@{
            format = 'msi'; authoring = 'packaging/msi/OpenTaskbar.wxs (WiX v5 .NET tool)'
            scope = 'per-user; no elevation required'
            folderSelection = 'WixUI_InstallDir Destination Folder with Browse'
            defaultDirectory = '%LOCALAPPDATA%\Programs\OpenTaskbar'
            startMenu = 'Start Menu and desktop shortcuts; removable from Settings > Apps'
            localization = 'en-US MSI plus 13 language transforms (.mst), one per remaining app locale'
            upgrade = 'AllowSameVersionUpgrades: newer dev/stable builds replace older ones'
        }
        $manifest.verification.msi = 'wix msi validate ICEs plus cargo xtask gate msi dialog/payload check'
    }
    Write-Utf8NoBom -Path (Join-Path $Context.OutputDir 'release-manifest.json') -Text ($manifest | ConvertTo-Json -Depth 8)
    Write-Utf8NoBom -Path (Join-Path $Context.OutputDir 'release-notes.md') -Text (
        Get-ReleaseNotes -ChangelogPath $changelog -Version $Context.Version -TagName $Context.Tag
    )
    foreach ($asset in $assets) {
        Write-Host ('  {0} [{1}, sha256 {2}]' -f $asset.name, $asset.architecture, $asset.sha256)
    }
    return "$($assets.Count) assets for $($Context.Tag)"
}

function Invoke-ManifestsStep($Context) {
    Write-StepHeader "Verifying package-manager manifests for $($Context.Tag)"
    $checksumsPath = Join-Path $Context.OutputDir 'checksums.txt'
    if (-not (Test-Path -LiteralPath $checksumsPath -PathType Leaf)) {
        throw "Missing $checksumsPath (run -Step package first)."
    }
    $hashes = @{}
    foreach ($line in Get-Content -LiteralPath $checksumsPath) {
        if ($line -match '^([0-9a-f]{64}) \*(.+)$') { $hashes[$Matches[2]] = $Matches[1] }
    }
    $winget = Join-Path $Context.OutputDir "OpenTaskbar-$($Context.Tag)-winget-installer.yaml"
    $default = Join-Path $Context.OutputDir "OpenTaskbar-$($Context.Tag)-winget-default.yaml"
    $locale = Join-Path $Context.OutputDir "OpenTaskbar-$($Context.Tag)-winget-locale-en-US.yaml"
    $scoopPath = Join-Path $Context.OutputDir "OpenTaskbar-$($Context.Tag)-scoop.json"
    foreach ($path in @($winget, $default, $locale, $scoopPath)) {
        if (-not (Test-Path -LiteralPath $path -PathType Leaf)) { throw "Manifest is missing: $path" }
    }

    $installerLines = @(Get-Content -LiteralPath $winget)
    $defaultLines = @(Get-Content -LiteralPath $default)
    $localeLines = @(Get-Content -LiteralPath $locale)
    $scoop = Get-Content -Raw -LiteralPath $scoopPath | ConvertFrom-Json
    $problems = [System.Collections.Generic.List[string]]::new()
    $single = {
        param([string]$Prefix, [string]$Expected, [string]$Message)
        $values = @(Get-YamlValues -Lines $installerLines -Prefix $Prefix)
        if ($values.Count -ne 1 -or $values[0] -ne $Expected) { $problems.Add($Message) }
    }

    & $single 'PackageIdentifier:' 'OpenTaskbar.OpenTaskbar' 'winget PackageIdentifier must be OpenTaskbar.OpenTaskbar.'
    & $single 'PackageVersion:' $Context.Version "winget PackageVersion must be $($Context.Version)."
    & $single 'ManifestVersion:' '1.10.0' 'winget ManifestVersion must be 1.10.0.'
    if ($defaultLines -notcontains 'ManifestType: defaultLocale') {
        $problems.Add('winget default manifest must declare ManifestType defaultLocale.')
    }
    foreach ($required in @('ManifestType: locale', "PackageVersion: $($Context.Version)", 'Publisher: alztrk')) {
        if ($localeLines -notcontains $required) { $problems.Add("winget locale manifest must declare $required.") }
    }
    if ((@(Get-YamlValues -Lines $installerLines -Prefix '- Architecture:')) -join ',' -ne 'x64,x86') {
        $problems.Add('winget must declare x64 and x86 installers.')
    }
    $urls = @(Get-YamlValues -Lines $installerLines -Prefix '  InstallerUrl:')
    $shaLines = @(Get-YamlValues -Lines $installerLines -Prefix '  InstallerSha256:')
    if ($urls.Count -ne 2 -or $shaLines.Count -ne 2) {
        $problems.Add('winget must have one URL and hash per architecture.')
    }
    for ($i = 0; $i -lt [math]::Min($urls.Count, $shaLines.Count); $i++) {
        $asset = $urls[$i].Split('/')[-1]
        if ($urls[$i] -notlike "*/$($Context.Tag)/*") {
            $problems.Add("winget installer URL must point at the $($Context.Tag) release: $asset")
        }
        if (-not $hashes.ContainsKey($asset) -or $hashes[$asset] -ne $shaLines[$i]) {
            $problems.Add("winget hash mismatch for $asset.")
        }
    }
    if ($scoop.version -ne $Context.Version) { $problems.Add("Scoop version must be $($Context.Version).") }
    if ($scoop.bin -ne 'OpenTaskBar.exe') { $problems.Add('Scoop bin must be OpenTaskBar.exe.') }
    if (($scoop.shortcuts | ForEach-Object { $_[0] }) -notcontains 'OpenTaskBar.exe') {
        $problems.Add('Scoop must create an OpenTaskbar shortcut.')
    }
    foreach ($key in @('64bit', '32bit')) {
        $block = $scoop.architecture.$key
        if ($null -eq $block) { $problems.Add("Scoop is missing the $key architecture."); continue }
        $asset = $block.url.Split('/')[-1]
        if ($block.url -notlike "*/$($Context.Tag)/*") {
            $problems.Add("Scoop URL must point at the $($Context.Tag) release: $asset")
        }
        if (-not $hashes.ContainsKey($asset) -or $hashes[$asset] -ne $block.hash) {
            $problems.Add("Scoop hash mismatch for $asset.")
        }
    }
    if ($problems.Count -gt 0) {
        foreach ($problem in $problems) { throw $problem }
    }
    Write-Host "Package-manager manifests OK for $($Context.Tag)." -ForegroundColor Green
    return "$($Context.Tag) manifests"
}

#endregion

#region Dispatch

function Get-Operations {
    param([string[]]$Steps, [string]$FallbackRuntime, [bool]$RunAll)
    $names = foreach ($name in $Steps) {
        if ($name -eq 'all') { @('portable', 'msi', 'msix', 'package', 'manifests') } else { $name }
    }
    $names = @($names | Select-Object -Unique)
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
)) {
        if (-not $Context.InstallWix) {
            throw "WiX v5 is required (found $installed at $tool)."
        }
        $localDir = Join-Path $Context.Root "artifacts\tools\wix-$($Context.WixVersion)"
        if (-not (Test-Path -LiteralPath $localDir -PathType Container)) {
            Write-Host "Installing pinned WiX $($Context.WixVersion) into $localDir..." -ForegroundColor Cyan
            & dotnet tool install --tool-path $localDir wix --version $Context.WixVersion | Out-Host
            if ($LASTEXITCODE -ne 0) { throw "Could not install the pinned WiX tool into $localDir." }
        }
        $tool = Join-Path $localDir 'wix.exe'
    }
    if (-not (Test-Path -LiteralPath $tool -PathType Leaf)) { throw "WiX tool is missing: $tool" }

    $extensions = ((& $tool extension list -g 2>$null) -join "`n")
    if ($extensions -notmatch ('WixToolset\.UI\.wixext\s+' + [regex]::Escape($Context.WixVersion))) {
        if (-not $Context.InstallWix) {
            throw "WiX UI extension $($Context.WixVersion) is missing (pass -InstallTool)."
        }
        & $tool extension add -g "WixToolset.UI.wixext/$($Context.WixVersion)" | Out-Host
        if ($LASTEXITCODE -ne 0) { throw "Could not add the WiX UI extension." }
    }
    return $tool
}

function Get-YamlValues([string[]]$Lines, [string]$Prefix) {
    return @($Lines | Where-Object { $_.StartsWith($Prefix) } |
        ForEach-Object { $_.Substring($Prefix.Length).Trim() })
}

#endregion

#region Steps

function Invoke-PortableStep($Context, [string]$TargetRuntime) {
    $arch = (Get-ReleaseArchitecture $TargetRuntime).Name
    $target = if ($arch -eq 'x64') { 'x86_64-pc-windows-msvc' } else { 'i686-pc-windows-msvc' }
    $manifest = Join-Path $Context.Root 'Cargo.toml'
    if (-not (Test-Path -LiteralPath $manifest -PathType Leaf)) { throw "Missing Cargo manifest: $manifest" }
    Write-StepHeader "Building portable EXE for $TargetRuntime"

    if (-not $Context.SkipTargetInstall) {
        & rustup target add $target
        if ($LASTEXITCODE -ne 0) { throw "Could not install Rust target $target." }
    }
    & cargo build --locked --manifest-path $manifest --release --target $target | Out-Host
    if ($LASTEXITCODE -ne 0) { throw "Rust release build failed for $TargetRuntime." }

    $built = Join-Path $Context.Root "artifacts\cargo\$target\release\OpenTaskBar.exe"
    if (-not (Test-Path -LiteralPath $built -PathType Leaf)) {
        throw "Expected Rust binary not found: $built"
    }
    $finalExe = Join-Path $Context.OutputDir "OpenTaskbar-$arch.exe"
    Copy-Item -LiteralPath $built -Destination $finalExe -Force

    # Compress with UPX --best (lossless, ~70% size reduction).
    $upx = Join-Path $Context.Root 'tools\upx\upx.exe'
    if (Test-Path -LiteralPath $upx -PathType Leaf) {
        Write-Host "Compressing $finalExe with UPX --best..." -ForegroundColor Cyan
        & $upx --best $finalExe
        if ($LASTEXITCODE -ne 0) { throw "UPX compression failed for $finalExe." }
        Write-Host "UPX compression complete: $finalExe" -ForegroundColor Green
    } else {
        Write-Warning "UPX not found at $upx; skipping compression."
    }

    $legacyWatchdog = Join-Path $Context.OutputDir "OpenTaskbarWatchdog-$arch.exe"
    if (Test-Path -LiteralPath $legacyWatchdog -PathType Leaf) {
        Remove-Item -LiteralPath $legacyWatchdog -Force
    }
    Write-Host "Portable EXE ready: $finalExe (watchdog embedded)." -ForegroundColor Green
    Assert-PayloadArchitecture -Path $finalExe -Runtime $TargetRuntime
    [void]$Context.BuiltRuntimes.Add($TargetRuntime)
    return $finalExe
}

function Invoke-MsiStep($Context, [string]$TargetRuntime) {
    $arch = (Get-ReleaseArchitecture $TargetRuntime).Name
    Write-StepHeader "Building MSI installer for $TargetRuntime"
    $wxs = Join-Path $Context.Root 'packaging\msi\OpenTaskbar.wxs'
    $readme = Join-Path $Context.Root 'README.md'
    $license = Join-Path $Context.Root 'LICENSE'
    foreach ($input in @($wxs, $readme, $license)) {
        if (-not (Test-Path -LiteralPath $input -PathType Leaf)) { throw "Missing MSI input: $input" }
    }
    $payload = Join-Path $Context.OutputDir "OpenTaskbar-$arch.exe"
    if (-not (Test-Path -LiteralPath $payload -PathType Leaf)) {
        throw "Missing Rust build output: $payload (run -Step portable first)."
    }
    $expectedMachine = if ($arch -eq 'x86') { 0x014C } else { 0x8664 }
    $actualMachine = Get-PeMachine -Path $payload
    if ($actualMachine -ne $expectedMachine) {
        throw ("Payload for {0} has PE machine 0x{1:X4}, expected 0x{2:X4}." -f $arch, $actualMachine, $expectedMachine)
    }
    $wix = Resolve-WixTool -Context $Context

    # WixUI_InstallDir shows a license agreement; render the MIT text as RTF.
    $escaped = (Get-Content -Raw -LiteralPath $license).
        Replace('\', '\\').Replace('{', '\{').Replace('}', '\}').
        Replace("`r`n", '\par ').Replace("`n", '\par ')
    $rtf = Join-Path $Context.MsiDir 'License.rtf'
    [IO.File]::WriteAllText($rtf, "{\rtf1\ansi\deff0{\fonttbl{\f0 Calibri;}}\f0\fs20 $escaped}", [Text.Encoding]::ASCII)

    $msiName = "OpenTaskbar-$($Context.Tag)-win-$arch.msi"
    $msiPath = Join-Path $Context.MsiDir $msiName
    if (Test-Path -LiteralPath $msiPath) { Remove-Item -LiteralPath $msiPath -Force }
    $channelField = if ($Context.Channel -eq 'stable') { '1' } else { '0' }
    $buildArgs = @(
        'build', '-nologo', '-arch', $arch, '-ext', 'WixToolset.UI.wixext',
        '-d', "Platform=$arch", '-d', "Version=$($Context.Version).$channelField",
        '-d', "Payload=$payload", '-d', "Readme=$readme",
        '-d', "License=$license", '-d', "LicenseRtf=$rtf",
        '-d', 'DowngradeText=A newer version of OpenTaskbar is already installed.',
        '-d', 'LaunchText=Launch OpenTaskbar', '-pdbtype', 'none'
    )
    $catalogs = @(Get-ChildItem -LiteralPath (Join-Path $Context.Root 'crates\opentaskbar-core\locales') -Filter '*.json' -File | Sort-Object Name)
    if ($catalogs.Count -ne 14) { throw "Expected 14 app locale catalogs, found $($catalogs.Count)." }

    # The base MSI is en-US; the other 13 UI languages ship as small transforms.
    & $wix @buildArgs -culture en-US -out $msiPath $wxs
    if ($LASTEXITCODE -ne 0) { throw "wix build failed with exit code $LASTEXITCODE." }
    if (-not (Test-Path -LiteralPath $msiPath -PathType Leaf)) { throw "WiX did not produce $msiPath" }

    $transformTemp = Join-Path $Context.MsiDir "transform-build-$arch"
    if (Test-Path -LiteralPath $transformTemp) { Remove-Item -LiteralPath $transformTemp -Recurse -Force }
    New-Item -ItemType Directory -Path $transformTemp -Force | Out-Null
    try {
        foreach ($catalog in $catalogs | Where-Object BaseName -ne 'en-US') {
            $culture = $catalog.BaseName
            $mst = Join-Path $Context.MsiDir "OpenTaskbar-$($Context.Tag)-win-$arch-$culture.mst"
            if (Test-Path -LiteralPath $mst) { Remove-Item -LiteralPath $mst -Force }
            $cultureMsi = Join-Path $transformTemp "$culture.msi"
            & $wix @buildArgs -culture $culture -out $cultureMsi $wxs
            if ($LASTEXITCODE -ne 0) { throw "wix build failed for culture $culture." }
            & $wix msi transform $msiPath $cultureMsi -out $mst -t language
            if ($LASTEXITCODE -ne 0) { throw "wix transform failed for culture $culture." }
            Write-Host ('  transform {0} ({1} KB)' -f $culture, [math]::Round((Get-Item $mst).Length / 1KB)) -ForegroundColor DarkGray
        }
    } finally {
        Remove-Item -LiteralPath $transformTemp -Recurse -Force -ErrorAction SilentlyContinue
    }

    # ICE91 (per-user folders) and ICE61 (same-version upgrades) are intentional.
    & $wix msi validate $msiPath -sice 61 -sice 91
    if ($LASTEXITCODE -ne 0) { throw "wix msi validate failed with exit code $LASTEXITCODE." }
    Write-Host "MSI ready: $msiPath" -ForegroundColor Green
    return $msiPath
}

function Invoke-MsixStep($Context, [string]$TargetRuntime) {
    $arch = (Get-ReleaseArchitecture $TargetRuntime).Name
    Write-StepHeader "Building MSIX package for $TargetRuntime"
    $manifestTemplate = Join-Path $Context.Root 'packaging\msix\AppxManifest.Rust.xml'
    $assetsDir = Join-Path $Context.Root 'packaging\msix\Assets'
    if (-not (Test-Path -LiteralPath $manifestTemplate -PathType Leaf)) {
        throw "Missing Rust MSIX manifest: $manifestTemplate"
    }
    $exe = Join-Path $Context.OutputDir "OpenTaskbar-$arch.exe"
    if (-not $Context.BuiltRuntimes.Contains($TargetRuntime)) {
        $exe = Invoke-PortableStep -Context $Context -TargetRuntime $TargetRuntime
    }
    Assert-PayloadArchitecture -Path $exe -Runtime $TargetRuntime

    $makeAppx = Get-ChildItem 'C:\Program Files (x86)\Windows Kits\10\bin' -Recurse -Filter 'makeappx.exe' -ErrorAction SilentlyContinue |
        Where-Object FullName -like '*\x64\*' | Sort-Object FullName |
        Select-Object -Last 1 -ExpandProperty FullName
    if (-not $makeAppx) { throw "makeappx.exe not found. Install the Windows 10/11 SDK." }

    $stagingDir = Join-Path $Context.MsixDir "staging-$arch"
    if (Test-Path -LiteralPath $stagingDir) { Remove-Item -LiteralPath $stagingDir -Recurse -Force }
    New-Item -ItemType Directory -Path $stagingDir -Force | Out-Null
    Copy-Item -LiteralPath $exe -Destination (Join-Path $stagingDir 'OpenTaskBar.exe') -Force
    Copy-Item -LiteralPath $assetsDir -Destination (Join-Path $stagingDir 'Assets') -Recurse -Force
    Copy-Item -LiteralPath (Join-Path $Context.Root 'README.md') -Destination (Join-Path $stagingDir 'README.md') -Force

    # MSIX identity requires four numeric components (`X.Y.Z.0`).
    $parts = ($Context.Version -split '[-+]')[0].Split('.')
    while ($parts.Length -lt 4) { $parts += '0' }
    $msixVersion = ($parts[0..3]) -join '.'
    [xml]$manifest = Get-Content -LiteralPath $manifestTemplate -Raw
    $manifest.Package.Identity.Version = $msixVersion
    $manifest.Package.Identity.ProcessorArchitecture = $arch
    [IO.File]::WriteAllText((Join-Path $stagingDir 'AppxManifest.xml'), $manifest.OuterXml, [Text.UTF8Encoding]::new($false))

    $msixPath = Join-Path $Context.MsixDir "OpenTaskbar_${msixVersion}_${arch}.msix"
    & $makeAppx pack /d $stagingDir /p $msixPath /o
    if ($LASTEXITCODE -ne 0) { throw "makeappx pack failed with exit code $LASTEXITCODE" }

    if ($Context.LocalSign) {
        $signTool = Get-ChildItem 'C:\Program Files (x86)\Windows Kits\10\bin' -Recurse -Filter 'signtool.exe' -ErrorAction SilentlyContinue |
            Where-Object FullName -like '*\x64\*' | Sort-Object FullName |
            Select-Object -Last 1 -ExpandProperty FullName
        if (-not $signTool) { throw "signtool.exe not found for local test signing." }
        $publisher = $manifest.Package.Identity.Publisher
        $cert = Get-ChildItem Cert:\CurrentUser\My | Where-Object Subject -eq $publisher | Select-Object -First 1
        if (-not $cert) {
            $cert = New-SelfSignedCertificate -Type Custom -Subject $publisher -KeyUsage DigitalSignature `
                -FriendlyName 'OpenTaskbar Rust Local MSIX Test' -CertStoreLocation 'Cert:\CurrentUser\My' `
                -TextExtension @('2.5.29.37={text}1.3.6.1.5.5.7.3.3', '2.5.29.19={text}')
        }
        & $signTool sign /fd SHA256 /sha1 $cert.Thumbprint $msixPath
        if ($LASTEXITCODE -ne 0) { throw "signtool failed with exit code $LASTEXITCODE" }
    }
    Write-Host "MSIX ready: $msixPath" -ForegroundColor Green
    return $msixPath
}

function Invoke-PackageStep($Context) {
    Write-StepHeader "Packaging release artifacts for $($Context.Tag)"
    $readme = Join-Path $Context.Root 'README.md'
    $license = Join-Path $Context.Root 'LICENSE'
    $changelog = Join-Path $Context.Root 'CHANGELOG.md'
    foreach ($input in @($readme, $license, (Join-Path $Context.Root 'Cargo.toml'))) {
        if (-not (Test-Path -LiteralPath $input -PathType Leaf)) { throw "Missing packaging input: $input" }
    }
    $crateVersion = Get-CargoVersion -ManifestPath (Join-Path $Context.Root 'Cargo.toml')

    # Remove only artifacts owned by this step so repeated runs are reproducible.
    Get-ChildItem -LiteralPath $Context.OutputDir -File -Filter "OpenTaskbar-$($Context.Tag)-*" | Remove-Item -Force
    foreach ($name in @('checksums.txt', 'release-manifest.json', 'release-notes.md')) {
        Remove-Item -LiteralPath (Join-Path $Context.OutputDir $name) -Force -ErrorAction SilentlyContinue
    }
    foreach ($arch in @('x64', 'x86')) {
        Remove-Item -LiteralPath (Join-Path $Context.OutputDir "OpenTaskbarWatchdog-$arch.exe") -Force -ErrorAction SilentlyContinue
    }

    $assets = [System.Collections.Generic.List[object]]::new()
    foreach ($arch in @('x64', 'x86')) {
        $builtExe = Join-Path $Context.OutputDir "OpenTaskbar-$arch.exe"
        if (-not (Test-Path -LiteralPath $builtExe -PathType Leaf)) {
            throw "Missing Rust build output: $builtExe (run -Step portable first)."
        }
        $expectedMachine = if ($arch -eq 'x86') { 0x014C } else { 0x8664 }
        $actualMachine = Get-PeMachine -Path $builtExe
        if ($actualMachine -ne $expectedMachine) {
            throw ("Rust executable for {0} has PE machine 0x{1:X4}, expected 0x{2:X4}." -f $arch, $actualMachine, $expectedMachine)
        }
        $exeName = "OpenTaskbar-$($Context.Tag)-win-$arch.exe"
        $zipName = "OpenTaskbar-$($Context.Tag)-win-$arch.zip"
        $exePath = Join-Path $Context.OutputDir $exeName
        $zipPath = Join-Path $Context.OutputDir $zipName
        Copy-Item -LiteralPath $builtExe -Destination $exePath -Force
        New-DeterministicZip -Destination $zipPath -Entries ([ordered]@{
            'OpenTaskBar.exe' = $builtExe; 'README.md' = $readme; 'LICENSE' = $license
        })
        Assert-ZipEntryHash -ZipPath $zipPath -EntryName 'OpenTaskBar.exe' -ExpectedHash (Get-Sha256 -Path $builtExe)

        foreach ($asset in @(
            @{ Path = $exePath; Name = $exeName; Architecture = $arch; Kind = 'rust-executable' },
            @{ Path = $zipPath; Name = $zipName; Architecture = $arch; Kind = 'rust-archive' }
        )) {
            $assets.Add([ordered]@{
                name         = $asset.Name
                architecture = $asset.Architecture
                kind         = $asset.Kind
                size         = (Get-Item -LiteralPath $asset.Path).Length
                sha256       = Get-Sha256 -Path $asset.Path
                port         = 'rust'
            })
        }
    }

    # Tagged MSI copies and .mst transforms join checksums and SLSA subjects.
    if (Test-Path -LiteralPath $Context.MsiDir -PathType Container) {
        foreach ($arch in @('x64', 'x86')) {
            $msiName = "OpenTaskbar-$($Context.Tag)-win-$arch.msi"
            $source = Join-Path $Context.MsiDir $msiName
            if (-not (Test-Path -LiteralPath $source -PathType Leaf)) { continue }
            $destination = Join-Path $Context.OutputDir $msiName
            Copy-Item -LiteralPath $source -Destination $destination -Force
            $assets.Add([ordered]@{
                name         = $msiName; architecture = $arch; kind = 'rust-installer'
                size         = (Get-Item -LiteralPath $destination).Length
                sha256       = Get-Sha256 -Path $destination; port = 'rust'
            })
        }
        Get-ChildItem -LiteralPath $Context.MsiDir -File -Filter "OpenTaskbar-$($Context.Tag)-win-*.mst" |
            Sort-Object Name | ForEach-Object {
                if ($_.Name -notmatch '-win-(x64|x86)-') {
                    throw "Cannot infer architecture from transform name: $($_.Name)"
                }
                $destination = Join-Path $Context.OutputDir $_.Name
                Copy-Item -LiteralPath $_.FullName -Destination $destination -Force
                $assets.Add([ordered]@{
                    name         = $_.Name; architecture = $Matches[1]; kind = 'rust-installer-transform'
                    size         = (Get-Item -LiteralPath $destination).Length
                    sha256       = Get-Sha256 -Path $destination; port = 'rust'
                })
            }
    }

    $checksumLines = @($assets | Sort-Object name | ForEach-Object { "$($_.sha256) *$($_.name)" })
    Write-Utf8NoBom -Path (Join-Path $Context.OutputDir 'checksums.txt') -Text ($checksumLines -join "`n")
    # Verify every row on disk before those hashes become attestation subjects.
    foreach ($line in $checksumLines) {
        if ($line -match '^([0-9a-f]{64}) \*(.+)$') {
            $path = Join-Path $Context.OutputDir $Matches[2]
            if (-not (Test-Path -LiteralPath $path -PathType Leaf)) {
                throw "checksums.txt references a missing artifact: $($Matches[2])"
            }
            $actual = Get-Sha256 -Path $path
            if ($actual -ne $Matches[1]) {
                throw "Checksum mismatch for $($Matches[2]): $actual != $($Matches[1])"
            }
        }
    }

    $manifest = [ordered]@{
        schemaVersion = 3; tag = $Context.Tag; version = $Context.Version; channel = $Context.Channel
        prerelease = [bool]$Context.Prerelease; commit = $Context.Commit
        checksumsFile = 'checksums.txt'; assets = @($assets)
        rustPort = [ordered]@{
            manifest = 'Cargo.toml'; crateVersion = $crateVersion; locales = 14; keyParity = $true
            watchdog = [ordered]@{
                embedded = $true; architectureValidatedBy = 'crates/opentaskbar-shell/build.rs'
                runtimeExtraction = 'shared app-data directory for crash recovery'
            }
        }
        verification = [ordered]@{
            checksums = 'checksums.txt (verified before attestation)'
            slsa = 'actions/attest@v4 Sigstore provenance; subjects from checksums.txt'
            virusTotal = 'optional report-only scan of release ZIPs (VIRUSTOTAL_API_KEY)'
        }
    }
    if (@($assets | Where-Object kind -eq 'rust-installer').Count -gt 0) {
        $manifest.rustInstaller = [ordered]@{
            format = 'msi'; authoring = 'packaging/msi/OpenTaskbar.wxs (WiX v5 .NET tool)'
            scope = 'per-user; no elevation required'
            folderSelection = 'WixUI_InstallDir Destination Folder with Browse'
            defaultDirectory = '%LOCALAPPDATA%\Programs\OpenTaskbar'
            startMenu = 'Start Menu and desktop shortcuts; removable from Settings > Apps'
            localization = 'en-US MSI plus 13 language transforms (.mst), one per remaining app locale'
            upgrade = 'AllowSameVersionUpgrades: newer dev/stable builds replace older ones'
        }
        $manifest.verification.msi = 'wix msi validate ICEs plus cargo xtask gate msi dialog/payload check'
    }
    Write-Utf8NoBom -Path (Join-Path $Context.OutputDir 'release-manifest.json') -Text ($manifest | ConvertTo-Json -Depth 8)
    Write-Utf8NoBom -Path (Join-Path $Context.OutputDir 'release-notes.md') -Text (
        Get-ReleaseNotes -ChangelogPath $changelog -Version $Context.Version -TagName $Context.Tag
    )
    foreach ($asset in $assets) {
        Write-Host ('  {0} [{1}, sha256 {2}]' -f $asset.name, $asset.architecture, $asset.sha256)
    }
    return "$($assets.Count) assets for $($Context.Tag)"
}

function Invoke-ManifestsStep($Context) {
    Write-StepHeader "Verifying package-manager manifests for $($Context.Tag)"
    $checksumsPath = Join-Path $Context.OutputDir 'checksums.txt'
    if (-not (Test-Path -LiteralPath $checksumsPath -PathType Leaf)) {
        throw "Missing $checksumsPath (run -Step package first)."
    }
    $hashes = @{}
    foreach ($line in Get-Content -LiteralPath $checksumsPath) {
        if ($line -match '^([0-9a-f]{64}) \*(.+)$') { $hashes[$Matches[2]] = $Matches[1] }
    }
    $winget = Join-Path $Context.OutputDir "OpenTaskbar-$($Context.Tag)-winget-installer.yaml"
    $default = Join-Path $Context.OutputDir "OpenTaskbar-$($Context.Tag)-winget-default.yaml"
    $locale = Join-Path $Context.OutputDir "OpenTaskbar-$($Context.Tag)-winget-locale-en-US.yaml"
    $scoopPath = Join-Path $Context.OutputDir "OpenTaskbar-$($Context.Tag)-scoop.json"
    foreach ($path in @($winget, $default, $locale, $scoopPath)) {
        if (-not (Test-Path -LiteralPath $path -PathType Leaf)) { throw "Manifest is missing: $path" }
    }

    $installerLines = @(Get-Content -LiteralPath $winget)
    $defaultLines = @(Get-Content -LiteralPath $default)
    $localeLines = @(Get-Content -LiteralPath $locale)
    $scoop = Get-Content -Raw -LiteralPath $scoopPath | ConvertFrom-Json
    $problems = [System.Collections.Generic.List[string]]::new()
    $single = {
        param([string]$Prefix, [string]$Expected, [string]$Message)
        $values = @(Get-YamlValues -Lines $installerLines -Prefix $Prefix)
        if ($values.Count -ne 1 -or $values[0] -ne $Expected) { $problems.Add($Message) }
    }

    & $single 'PackageIdentifier:' 'OpenTaskbar.OpenTaskbar' 'winget PackageIdentifier must be OpenTaskbar.OpenTaskbar.'
    & $single 'PackageVersion:' $Context.Version "winget PackageVersion must be $($Context.Version)."
    & $single 'ManifestVersion:' '1.10.0' 'winget ManifestVersion must be 1.10.0.'
    if ($defaultLines -notcontains 'ManifestType: defaultLocale') {
        $problems.Add('winget default manifest must declare ManifestType defaultLocale.')
    }
    foreach ($required in @('ManifestType: locale', "PackageVersion: $($Context.Version)", 'Publisher: alztrk')) {
        if ($localeLines -notcontains $required) { $problems.Add("winget locale manifest must declare $required.") }
    }
    if ((@(Get-YamlValues -Lines $installerLines -Prefix '- Architecture:')) -join ',' -ne 'x64,x86') {
        $problems.Add('winget must declare x64 and x86 installers.')
    }
    $urls = @(Get-YamlValues -Lines $installerLines -Prefix '  InstallerUrl:')
    $shaLines = @(Get-YamlValues -Lines $installerLines -Prefix '  InstallerSha256:')
    if ($urls.Count -ne 2 -or $shaLines.Count -ne 2) {
        $problems.Add('winget must have one URL and hash per architecture.')
    }
    for ($i = 0; $i -lt [math]::Min($urls.Count, $shaLines.Count); $i++) {
        $asset = $urls[$i].Split('/')[-1]
        if ($urls[$i] -notlike "*/$($Context.Tag)/*") {
            $problems.Add("winget installer URL must point at the $($Context.Tag) release: $asset")
        }
        if (-not $hashes.ContainsKey($asset) -or $hashes[$asset] -ne $shaLines[$i]) {
            $problems.Add("winget hash mismatch for $asset.")
        }
    }
    if ($scoop.version -ne $Context.Version) { $problems.Add("Scoop version must be $($Context.Version).") }
    if ($scoop.bin -ne 'OpenTaskBar.exe') { $problems.Add('Scoop bin must be OpenTaskBar.exe.') }
    if (($scoop.shortcuts | ForEach-Object { $_[0] }) -notcontains 'OpenTaskBar.exe') {
        $problems.Add('Scoop must create an OpenTaskbar shortcut.')
    }
    foreach ($key in @('64bit', '32bit')) {
        $block = $scoop.architecture.$key
        if ($null -eq $block) { $problems.Add("Scoop is missing the $key architecture."); continue }
        $asset = $block.url.Split('/')[-1]
        if ($block.url -notlike "*/$($Context.Tag)/*") {
            $problems.Add("Scoop URL must point at the $($Context.Tag) release: $asset")
        }
        if (-not $hashes.ContainsKey($asset) -or $hashes[$asset] -ne $block.hash) {
            $problems.Add("Scoop hash mismatch for $asset.")
        }
    }
    if ($problems.Count -gt 0) {
        foreach ($problem in $problems) { throw $problem }
    }
    Write-Host "Package-manager manifests OK for $($Context.Tag)." -ForegroundColor Green
    return "$($Context.Tag) manifests"
}

#endregion

#region Dispatch

function Get-Operations {
    param([string[]]$Steps, [string]$FallbackRuntime, [bool]$RunAll)
    $names = foreach ($name in $Steps) {
        if ($name -eq 'all') { @('portable', 'msi', 'msix', 'package', 'manifests') } else { $name }
    }
    $names = @($names | Select-Object -Unique)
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
