#region Shared helpers

function Get-ReleaseArchitecture([string]$Runtime) {
    switch ($Runtime) {
        'win-x64' { return @{ Name = 'x64'; RustTarget = 'x86_64-pc-windows-msvc'; PeMachine = 0x8664 } }
        'win-x86' { return @{ Name = 'x86'; RustTarget = 'i686-pc-windows-msvc'; PeMachine = 0x014C } }
        default { throw "Unsupported runtime: $Runtime" }
    }
}

function Assert-PayloadArchitecture([string]$Path, [string]$Runtime) {
    $expected = (Get-ReleaseArchitecture $Runtime).PeMachine
    $actual = Get-PeMachine -Path $Path
    if ($actual -ne $expected) {
        throw ("Payload for {0} has PE machine 0x{1:X4}, expected 0x{2:X4}." -f $Runtime, $actual, $expected)
    }
}

function Get-PeMachine([string]$Path) {
    $bytes = [IO.File]::ReadAllBytes($Path)
    if ($bytes.Length -lt 64 -or $bytes[0] -ne 0x4D -or $bytes[1] -ne 0x5A) {
        throw "Not a valid Windows executable: $Path"
    }
    $offset = [BitConverter]::ToInt32($bytes, 0x3C)
    if ($offset -le 0 -or ($offset + 6) -gt $bytes.Length -or
        [BitConverter]::ToUInt32($bytes, $offset) -ne 0x00004550) {
        throw "Missing PE signature: $Path"
    }
    return [BitConverter]::ToUInt16($bytes, $offset + 4)
}

function Get-Sha256([string]$Path) {
    return (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant()
}

function Get-Sha256Bytes([byte[]]$Bytes) {
    $sha = [Security.Cryptography.SHA256]::Create()
    try {
        return ([BitConverter]::ToString($sha.ComputeHash($Bytes)) -replace '-', '').ToLowerInvariant()
    } finally { $sha.Dispose() }
}

function Write-Utf8NoBom([string]$Path, [string]$Text) {
    [IO.File]::WriteAllText($Path, $Text + "`n", [Text.UTF8Encoding]::new($false))
}

function New-DeterministicZip([string]$Destination, $Entries) {
    if (Test-Path -LiteralPath $Destination) { Remove-Item -LiteralPath $Destination -Force }
    $stream = [IO.File]::Create($Destination)
    try {
        $zip = [IO.Compression.ZipArchive]::new($stream, [IO.Compression.ZipArchiveMode]::Create, $false)
        try {
            $fixed = [DateTimeOffset]::new(1980, 1, 1, 0, 0, 0, [TimeSpan]::Zero)
            foreach ($name in $Entries.Keys) {
                $entry = $zip.CreateEntry($name, [IO.Compression.CompressionLevel]::Optimal)
                $entry.LastWriteTime = $fixed
                $target = $entry.Open()
                try {
                    $source = [IO.File]::OpenRead($Entries[$name])
                    try { $source.CopyTo($target) } finally { $source.Dispose() }
                } finally { $target.Dispose() }
            }
        } finally { $zip.Dispose() }
    } finally { $stream.Dispose() }
}

function Assert-ZipEntryHash([string]$ZipPath, [string]$EntryName, [string]$ExpectedHash) {
    $stream = [IO.File]::OpenRead($ZipPath)
    try {
        $zip = [IO.Compression.ZipArchive]::new($stream, [IO.Compression.ZipArchiveMode]::Read)
        try {
            $entry = $zip.GetEntry($EntryName)
            if (-not $entry) { throw "ZIP $ZipPath is missing $EntryName" }
            $entryStream = $entry.Open()
            try {
                $actual = (Get-FileHash -InputStream $entryStream -Algorithm SHA256).Hash.ToLowerInvariant()
                if ($actual -ne $ExpectedHash) {
                    throw "ZIP integrity check failed for ${EntryName}: $actual != $ExpectedHash"
                }
            } finally { $entryStream.Dispose() }
        } finally { $zip.Dispose() }
    } finally { $stream.Dispose() }
}

function Get-ReleaseNotes([string]$ChangelogPath, [string]$Version, [string]$TagName) {
    if (Test-Path -LiteralPath $ChangelogPath) {
        $lines = @(Get-Content -LiteralPath $ChangelogPath)
        foreach ($heading in @(
            '^##\s+' + [regex]::Escape($TagName.TrimStart('v', 'V')) + '(\s|$)',
            '^##\s+' + [regex]::Escape($Version) + '(\s|$)',
            '^##\s+Unreleased(\s|$)'
        )) {
            $start = [array]::FindIndex($lines, [Predicate[string]] { param($line) $line -match $heading })
            if ($start -lt 0) { continue }
            $end = $lines.Count
            for ($i = $start + 1; $i -lt $lines.Count; $i++) {
                if ($lines[$i] -match '^##\s+') { $end = $i; break }
            }
            if ($end -le $start + 1) { continue }
            $section = @($lines[($start + 1)..($end - 1)])
            while ($section.Count -gt 0 -and [string]::IsNullOrWhiteSpace($section[0])) {
                $section = @($section[1..($section.Count - 1)])
            }
            while ($section.Count -gt 0 -and [string]::IsNullOrWhiteSpace($section[-1])) {
                $section = @($section[0..($section.Count - 2)])
            }
            if ($section.Count -gt 0) { return "## OpenTaskbar $TagName`n`n" + ($section -join "`n") }
        }
    }
    return "## OpenTaskbar $TagName`n`nNo changelog entry found for this version; see the commit history."
}

function Resolve-WixTool($Context) {
    $found = Get-Command wix.exe -ErrorAction SilentlyContinue
    $tool = if ($found) { $found.Source } else { Join-Path $env:USERPROFILE '.dotnet\tools\wix.exe' }
    if (-not (Test-Path -LiteralPath $tool -PathType Leaf)) { $tool = '' }

    if ($Context.InstallWix -and -not $tool) {
        Write-Host "Installing WiX .NET tool $($Context.WixVersion)..." -ForegroundColor Cyan
        & dotnet tool install --global wix --version $Context.WixVersion | Out-Host
        if ($LASTEXITCODE -ne 0) { throw "Could not install the WiX .NET tool $($Context.WixVersion)." }
        $tool = Join-Path $env:USERPROFILE '.dotnet\tools\wix.exe'
    }
    if (-not $tool) {
        throw "WiX v$($Context.WixVersion) is required (pass -InstallTool or install the pinned tool)."
    }

    # Build hosts may carry a newer WiX on PATH; keep the pinned v5 reproducible.
    $installed = ((& $tool --version) -join '').Trim()
    if ($installed -notmatch ('^' + [regex]::Escape($Context.WixVersion) + '(?:\+.*)?$')) {
        if (-not $Context.InstallWix) {
            throw "WiX v5 is required (found $installed at $tool)."
        }
        $localDir = Join-Path $Context.Root "artifacts\tools\wix-$($Context.WixVersion)"
        if (-not (Test-Path -LiteralPath (Join-Path $localDir 'wix.exe') -PathType Leaf)) {
            Write-Host "Installing pinned WiX $($Context.WixVersion) into $localDir..." -ForegroundColor Cyan
            & dotnet tool install --tool-path $localDir wix --version $Context.WixVersion | Out-Host
            if ($LASTEXITCODE -ne 0) { throw "Could not install the pinned WiX tool into $localDir." }
        }
        $tool = Join-Path $localDir 'wix.exe'
    }
    if (-not (Test-Path -LiteralPath $tool -PathType Leaf)) { throw "WiX tool is missing: $tool" }

    $installed = ((& $tool --version) -join '').Trim()
    if ($LASTEXITCODE -ne 0 -or $installed -notmatch ('^' + [regex]::Escape($Context.WixVersion) + '(?:\+.*)?$')) {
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

function Assert-ReleaseLocaleParity([string]$Root) {
    $catalogs = @(Get-ChildItem -LiteralPath (Join-Path $Root 'crates/opentaskbar-core/locales') -Filter '*.json' -File)
    $reference = $catalogs | Where-Object BaseName -eq 'en-US'
    if (-not $reference) { throw 'Missing en-US locale.' }
    function Get-CatalogKeys($Catalog) {
        $data = Get-Content -Raw -LiteralPath $Catalog.FullName | ConvertFrom-Json -AsHashtable
        foreach ($category in $data.Keys) {
            foreach ($key in $data[$category].Keys) { "$category.$key" }
        }
    }
    $expected = @(Get-CatalogKeys $reference | Sort-Object -CaseSensitive)
    foreach ($catalog in $catalogs) {
        $actual = @(Get-CatalogKeys $catalog | Sort-Object -CaseSensitive)
        if (Compare-Object $expected $actual -CaseSensitive) {
            throw "Locale key parity failed: $($catalog.Name)"
        }
    }
    return $catalogs.Count
}

#endregion
