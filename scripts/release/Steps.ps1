#region Steps

function Invoke-PortableStep($Context, [string]$TargetRuntime) {
    $architecture = Get-ReleaseArchitecture $TargetRuntime
    $arch = $architecture.Name
    $target = $architecture.RustTarget
    $manifest = Join-Path $Context.Root 'Cargo.toml'
    if (-not (Test-Path -LiteralPath $manifest -PathType Leaf)) { throw "Missing Cargo manifest: $manifest" }
    Write-StepHeader "Building portable EXE for $TargetRuntime"

    if (-not $Context.SkipTargetInstall) {
        & rustup target add $target | Out-Host
        if ($LASTEXITCODE -ne 0) { throw "Could not install Rust target $target." }
    }
    & cargo build --locked --manifest-path $manifest --release --target $target | Out-Host
    if ($LASTEXITCODE -ne 0) { throw "Rust release build failed for $TargetRuntime." }

    $built = Join-Path $Context.Root "artifacts\cargo\$target\release\OpenTaskBar.exe"
    if (-not (Test-Path -LiteralPath $built -PathType Leaf)) {
        throw "Expected Rust binary not found: $built"
    }
    $finalExe = Join-Path $Context.OutputDir "OpenTaskbar-$arch.exe"
    $temporaryExe = "$finalExe.$([guid]::NewGuid().ToString('N')).tmp.exe"
    try {
    Copy-Item -LiteralPath $built -Destination $temporaryExe -Force

    # Compress with UPX --best (lossless, ~70% size reduction).
    $upx = Join-Path $Context.Root 'tools\upx\upx.exe'
    if (Test-Path -LiteralPath $upx -PathType Leaf) {
        Write-Host "Compressing $finalExe with UPX --best..." -ForegroundColor Cyan
        & $upx --best $temporaryExe | Out-Host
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
    Assert-PayloadArchitecture -Path $temporaryExe -Runtime $TargetRuntime
    Move-Item -LiteralPath $temporaryExe -Destination $finalExe -Force
    } finally {
        Remove-Item -LiteralPath $temporaryExe -Force -ErrorAction SilentlyContinue
    }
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
    Assert-PayloadArchitecture -Path $payload -Runtime $TargetRuntime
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
    & $wix @buildArgs -culture en-US -out $msiPath $wxs | Out-Host
    if ($LASTEXITCODE -ne 0) { throw "wix build failed with exit code $LASTEXITCODE." }
    if (-not (Test-Path -LiteralPath $msiPath -PathType Leaf)) { throw "WiX did not produce $msiPath" }

    $transformTemp = Join-Path $Context.MsiDir "transform-build-$arch-$([guid]::NewGuid().ToString('N'))"
    if (Test-Path -LiteralPath $transformTemp) { Remove-Item -LiteralPath $transformTemp -Recurse -Force }
    New-Item -ItemType Directory -Path $transformTemp -Force | Out-Null
    try {
        foreach ($catalog in $catalogs | Where-Object BaseName -ne 'en-US') {
            $culture = $catalog.BaseName
            $mst = Join-Path $Context.MsiDir "OpenTaskbar-$($Context.Tag)-win-$arch-$culture.mst"
            if (Test-Path -LiteralPath $mst) { Remove-Item -LiteralPath $mst -Force }
            $cultureMsi = Join-Path $transformTemp "$culture.msi"
            & $wix @buildArgs -culture $culture -out $cultureMsi $wxs | Out-Host
            if ($LASTEXITCODE -ne 0) { throw "wix build failed for culture $culture." }
            & $wix msi transform $msiPath $cultureMsi -out $mst -t language | Out-Host
            if ($LASTEXITCODE -ne 0) { throw "wix transform failed for culture $culture." }
            Write-Host ('  transform {0} ({1} KB)' -f $culture, [math]::Round((Get-Item $mst).Length / 1KB)) -ForegroundColor DarkGray
        }
    } finally {
        Remove-Item -LiteralPath $transformTemp -Recurse -Force -ErrorAction SilentlyContinue
    }

    # ICE91 (per-user folders) and ICE61 (same-version upgrades) are intentional.
    & $wix msi validate $msiPath -sice 61 -sice 91 | Out-Host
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

    $stagingDir = Join-Path $Context.MsixDir "staging-$arch-$([guid]::NewGuid().ToString('N'))"
    if (Test-Path -LiteralPath $stagingDir) { Remove-Item -LiteralPath $stagingDir -Recurse -Force }
    New-Item -ItemType Directory -Path $stagingDir -Force | Out-Null
    try {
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
    & $makeAppx pack /d $stagingDir /p $msixPath /o | Out-Host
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
        & $signTool sign /fd SHA256 /sha1 $cert.Thumbprint $msixPath | Out-Host
        if ($LASTEXITCODE -ne 0) { throw "signtool failed with exit code $LASTEXITCODE" }
    }
    Write-Host "MSIX ready: $msixPath" -ForegroundColor Green
    return $msixPath
    } finally {
        Remove-Item -LiteralPath $stagingDir -Recurse -Force -ErrorAction SilentlyContinue
    }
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
    $localeCount = Assert-ReleaseLocaleParity -Root $Context.Root
    foreach ($arch in @('x64', 'x86')) {
        Assert-PayloadArchitecture -Path (Join-Path $Context.OutputDir "OpenTaskbar-$arch.exe") -Runtime "win-$arch"
    }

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
        Assert-PayloadArchitecture -Path $builtExe -Runtime "win-$arch"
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
            manifest = 'Cargo.toml'; crateVersion = $crateVersion; locales = $localeCount; keyParity = $true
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
        throw ($problems -join "`n")
    }
    Write-Host "Package-manager manifests OK for $($Context.Tag)." -ForegroundColor Green
    return "$($Context.Tag) manifests"
}

#endregion
