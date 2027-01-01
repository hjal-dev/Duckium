param(
    [string]$Version = '1.0.1',
    [string]$Engine = 'H:\DevTools\duckium-target\release\duckium.dll',
    [string]$OutDir = (Join-Path $PSScriptRoot 'Release'),
    [string]$AngleDirectory
)

$ErrorActionPreference = 'Stop'
if (-not (Test-Path $Engine)) {
    throw "duckium.dll not found at $Engine. Build it first: cd Engine; cargo build --release --lib"
}
$angleFiles = @('libEGL.dll', 'libGLESv2.dll')
if (-not $AngleDirectory) {
    $build = Join-Path (Split-Path -Parent $Engine) 'build'
    $AngleDirectory = Get-ChildItem -Path "$build\mozangle-*\out", "$build\mozangle\*\out" -Directory -ErrorAction SilentlyContinue |
        Where-Object { Test-Path -LiteralPath (Join-Path $_.FullName 'libEGL.dll') } |
        Sort-Object LastWriteTimeUtc -Descending |
        Select-Object -First 1 -ExpandProperty FullName
}
if (-not $AngleDirectory) {
    throw 'Set -AngleDirectory to the folder containing libEGL.dll and libGLESv2.dll.'
}
foreach ($file in $angleFiles) {
    if (-not (Test-Path -LiteralPath (Join-Path $AngleDirectory $file) -PathType Leaf)) {
        throw "$file was not found in $AngleDirectory."
    }
}

dotnet build (Join-Path $PSScriptRoot 'Unity\Duckium.Unity.csproj') -c Release -v q -nologo | Out-Host
if ($LASTEXITCODE -ne 0) {
    throw 'build failed'
}

$noticeFile = Join-Path $PSScriptRoot 'THIRD-PARTY-LICENSES.txt'
$noticeText = Get-Content -LiteralPath $noticeFile -Raw
$cargoHome = $env:CARGO_HOME
if (-not $cargoHome) {
    $cargoHome = Join-Path $HOME '.cargo'
}
$registries = @(Get-ChildItem -LiteralPath (Join-Path $cargoHome 'registry\src') -Directory)
$manifest = Join-Path $PSScriptRoot 'Engine\Cargo.toml'
$dependencyLines = cargo tree --manifest-path $manifest --offline --locked --target x86_64-pc-windows-msvc -e normal --prefix none --format '{p}'
if ($LASTEXITCODE -ne 0) {
    throw 'Could not read the Windows release dependencies from the local Cargo cache.'
}

$dependencyDirs = @{}
foreach ($line in $dependencyLines) {
    if ($line -notmatch '^([\w-]+) v(\S+)' -or $Matches[1] -eq 'duckium') {
        continue
    }
    $crateName = $Matches[1]
    $crateVersion = $Matches[2]
    $key = "$crateName-$crateVersion"
    if (-not $noticeText.Contains("$crateName $crateVersion | ")) {
        throw "Update THIRD-PARTY-LICENSES.txt for $crateName $crateVersion before packaging."
    }
    foreach ($registry in $registries) {
        $crateDir = Join-Path $registry.FullName $key
        if (Test-Path -LiteralPath $crateDir -PathType Container) {
            $dependencyDirs[$key] = $crateDir
            break
        }
    }
    if (-not $dependencyDirs.ContainsKey($key)) {
        throw "Missing Cargo source in the local cache for $crateName $crateVersion."
    }
}

$old = Join-Path $OutDir ('old\' + (Get-Date -Format 'yyyy-MM-dd_HHmmss'))
$stage = Join-Path $OutDir 'staging'
$licenseStage = Join-Path $OutDir 'staging-licenses'
$zip = Join-Path $OutDir "Duckium-$Version.zip"
$licenseZip = Join-Path $OutDir "Duckium-$Version-licenses.zip"
foreach ($path in @($stage, $licenseStage, $zip, $licenseZip)) {
    if (Test-Path $path) {
        New-Item -ItemType Directory -Force $old | Out-Null
        Move-Item $path $old
    }
}

$plugin = Join-Path $stage 'BepInEx\plugins\Duckium'
New-Item -ItemType Directory -Force $plugin, $licenseStage | Out-Null
Copy-Item (Join-Path $PSScriptRoot 'Unity\bin\Release\Duckium.Unity.dll') $plugin
Copy-Item $Engine (Join-Path $plugin 'Duckium.dll')
foreach ($file in $angleFiles) {
    Copy-Item -LiteralPath (Join-Path $AngleDirectory $file) -Destination $plugin
}
Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'ANGLE-NOTICES.txt') -Destination $licenseStage
Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'LICENSE') -Destination $licenseStage
Copy-Item -LiteralPath $noticeFile -Destination $licenseStage
@(
    'Duckium source: https://github.com/hjal-dev/Duckium'
    'Servo source: https://github.com/servo/servo'
    'See THIRD-PARTY-LICENSES.txt for dependency versions and upstream source links.'
) | Set-Content -LiteralPath (Join-Path $licenseStage 'SOURCE.txt') -Encoding utf8

foreach ($dependency in $dependencyDirs.GetEnumerator()) {
    foreach ($file in Get-ChildItem -LiteralPath $dependency.Value -Recurse -File) {
        if ($file.Name -notmatch '^(licen[cs]e|copying|copyright|notice|unlicense|third[-_ ]?party(?:[-_ ]?(?:notices|licenses))?)(?:[-_.].*)?$') {
            continue
        }
        if ([Array]::IndexOf([IO.File]::ReadAllBytes($file.FullName), [byte]0) -ge 0) {
            continue
        }
        $relative = $file.FullName.Substring($dependency.Value.Length + 1)
        $target = Join-Path $licenseStage "third-party-notices\$($dependency.Key)\$relative"
        [IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($target)) | Out-Null
        Copy-Item -LiteralPath $file.FullName -Destination $target
    }
}


Add-Type -AssemblyName System.IO.Compression
Add-Type -AssemblyName System.IO.Compression.FileSystem
foreach ($package in @(@($stage, $zip), @($licenseStage, $licenseZip))) {
    $source = $package[0]
    $target = $package[1]
    $archive = [System.IO.Compression.ZipFile]::Open($target, [System.IO.Compression.ZipArchiveMode]::Create)
    try {
        foreach ($file in Get-ChildItem $source -Recurse -File) {
            $name = $file.FullName.Substring($source.Length + 1).Replace('\', '/')
            [System.IO.Compression.ZipFileExtensions]::CreateEntryFromFile($archive, $file.FullName, $name, [System.IO.Compression.CompressionLevel]::Optimal) | Out-Null
        }
    } finally {
        $archive.Dispose()
    }
    Write-Output ("{0}  {1} MB  SHA256 {2}" -f (Split-Path $target -Leaf), [math]::Round((Get-Item $target).Length / 1MB, 1), (Get-FileHash $target -Algorithm SHA256).Hash)
}
