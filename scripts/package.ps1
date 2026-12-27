<#
.SYNOPSIS
Builds oraflow.exe and packs it with its licenses into dist\.
.PARAMETER Tag
The release tag, such as v0.1.0. It must match the version in Cargo.toml.
#>
param([string]$Tag)

$ErrorActionPreference = 'Stop'
Set-Location (Split-Path $PSScriptRoot)
$platform = 'x86_64-pc-windows-msvc'

$metadata = cargo metadata --locked --format-version 1 --filter-platform $platform
if ($LASTEXITCODE) { throw 'cargo metadata failed.' }
$metadata = ($metadata -join "`n") | ConvertFrom-Json
$version = ($metadata.packages | Where-Object name -eq 'oraflow').version
if ($Tag -and $Tag -ne "v$version") { throw "Tag $Tag does not match version $version in Cargo.toml." }

cargo build --release --locked
if ($LASTEXITCODE) { throw 'The build failed.' }

$used = cargo tree --locked --edges normal --target $platform --prefix none --format '{p}'
if ($LASTEXITCODE) { throw 'cargo tree failed.' }
$names = @{}
foreach ($line in $used) { $part = $line -split ' '; $names["$($part[0]) $($part[1].TrimStart('v'))"] = $true }

$text = New-Object System.Text.StringBuilder
[void]$text.AppendLine('OraFlow contains the following open-source libraries.')
foreach ($package in $metadata.packages | Sort-Object name, version) {
    $id = "$($package.name) $($package.version)"
    if ($package.name -eq 'oraflow' -or -not $names[$id]) { continue }
    [void]$text.AppendLine("`n$('=' * 80)`n$id`nLicense: $($package.license)`n$($package.repository)`n")
    $files = Get-ChildItem (Split-Path $package.manifest_path) -File | Where-Object Name -Match '^(licen[sc]e|copying|copyright|notice|unlicense)'
    foreach ($file in $files) { [void]$text.AppendLine([IO.File]::ReadAllText($file.FullName)) }
    if (-not $files) { [void]$text.AppendLine("Authors: $($package.authors -join ', ')") }
}

$name = "oraflow-v$version-windows-x64"
$folder = "dist\$name"
New-Item -ItemType Directory -Force $folder | Out-Null
[IO.File]::WriteAllText("$PWD\$folder\THIRD-PARTY-LICENSES.txt", $text.ToString())
Copy-Item target\release\oraflow.exe, README.md, LICENSE $folder -Force
Compress-Archive $folder "dist\$name.zip" -Force
$hash = (Get-FileHash "dist\$name.zip" -Algorithm SHA256).Hash.ToLower()
[IO.File]::WriteAllText("$PWD\dist\$name.zip.sha256", "$hash  $name.zip`n")
Write-Output "dist\$name.zip"
