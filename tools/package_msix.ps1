# Wrap an already tested portable Windows package in an MSIX for the Microsoft Store.
# Follows the one of Leaf. The Store signs what it publishes: this script never needs a purchased certificate.
param(
    [Parameter(Mandatory)][string]$Portable,
    [string]$Identity = "$PSScriptRoot/../packaging/microsoft-store/identity.json",
    [string]$Output = "$PSScriptRoot/../dist/store"
)
$ErrorActionPreference = 'Stop'
$source = Resolve-Path "$PSScriptRoot/../packaging/microsoft-store"
$id = Get-Content $Identity -Raw | ConvertFrom-Json
$kit = Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin\10.*\x64\makeappx.exe" |
    Sort-Object { [version]$_.Directory.Parent.Name } | Select-Object -Last 1
if (!$kit) { throw 'The Windows SDK is not installed' }
$kit = $kit.DirectoryName
function Invoke-Kit([string]$Tool, [string[]]$Arguments) {
    $log = & "$kit\$Tool" @Arguments 2>&1
    if ($LASTEXITCODE -ne 0) { $log | Select-Object -Last 40 | Out-Host; throw "$Tool failed" }
}

New-Item $Output -ItemType Directory -Force | Out-Null
$Output = (Resolve-Path $Output).Path
$work = Join-Path $Output 'work'
if (Test-Path $work) { Remove-Item $work -Recurse -Force }
Expand-Archive $Portable "$work/unpacked"
$stage = (Get-ChildItem "$work/unpacked" -Directory | Select-Object -First 1).FullName
$stem = (Get-Content "$stage/BUILD.json" -Raw | ConvertFrom-Json).version

# The Store needs four numbers, the first one not 0 and the last one 0, that always grow.
# 0.1.0-alpha.7-windows.1 becomes 1.0.71.0, 0.1.0-beta.1-windows.1 1.0.10011.0,
# 0.1.0-rc.1-windows.1 1.0.20011.0, 0.1.0-windows.1 1.0.30001.0 and 0.1.1-windows.1 1.0.30011.0.
# From 0.2 on, the second number is that of Stem: 0.2.0-beta.2-windows.1 becomes 1.2.10021.0.
if ($stem -notmatch '^0\.([1-9]\d?)\.(?:0-(alpha|beta|rc)\.)?(\d{1,3})-windows\.(\d)$') { throw "Choose a Store version for $stem" }
$number = [int]$Matches[3] * 10 + [int]$Matches[4]
$number += @{ 'alpha' = 0; 'beta' = 10000; 'rc' = 20000; '' = 30000 }["$($Matches[2])"]
$minor = if ($Matches[1] -eq '1') { 0 } else { [int]$Matches[1] }
$version = "1.$minor.$number.0"

$manifest = Get-Content "$source/AppxManifest.xml.in" -Raw
$values = @{ IDENTITY_NAME = $id.identityName; PUBLISHER = $id.publisher; VERSION = $version
    DISPLAY_NAME = $id.displayName; PUBLISHER_DISPLAY_NAME = $id.publisherDisplayName }
foreach ($key in $values.Keys) {
    $manifest = $manifest.Replace("@$key@", [Security.SecurityElement]::Escape($values[$key]))
}
if ($manifest -match '@[A-Z_]+@') { throw "Unfilled manifest value $($Matches[0])" }

# Index only the logos: folders such as share/locale/es would be taken for language variants.
$index = Join-Path $work 'index'
New-Item $index -ItemType Directory | Out-Null
Copy-Item "$source/Assets" $index -Recurse
Set-Content "$index/AppxManifest.xml" $manifest -Encoding utf8NoBOM
Invoke-Kit makepri.exe @('createconfig', '/cf', "$work\priconfig.xml", '/dq', 'en-US', '/o')
# Keep every size in the single package instead of asking for resource packages.
[xml]$config = Get-Content "$work\priconfig.xml"
$config.resources.SelectNodes('packaging') | ForEach-Object { [void]$config.resources.RemoveChild($_) }
$config.Save("$work\priconfig.xml")
Invoke-Kit makepri.exe @('new', '/pr', $index, '/cf', "$work\priconfig.xml", '/mn', "$index\AppxManifest.xml", '/of', "$index\resources.pri", '/o')
Copy-Item "$index/*" $stage -Recurse -Force
# In an MSIX, GTK trusts this index of MSYS2, which doesn't list the icons of Stem.
Remove-Item "$stage/share/icons/hicolor/icon-theme.cache" -ErrorAction SilentlyContinue

$revision = (Get-Content "$stage/BUILD.json" -Raw | ConvertFrom-Json).source
Set-Content "$stage/README.txt" @"
Stem $stem, packaged for the Microsoft Store as $version

Exact Stem source: https://github.com/frandavid100/stem/tree/$revision
Stem: GPL-3.0-or-later. See share/licenses.
Bundled runtime package versions: BUILD.json. Source packages and recipes:
https://repo.msys2.org/mingw/sources/
https://github.com/msys2/MINGW-packages
GTK is built again with AccessKit, for screen readers: see .github/workflows/windows.yml.
"@ -Encoding utf8NoBOM

$package = Join-Path $Output "Stem-$stem-x86_64.msix"
Invoke-Kit makeappx.exe @('pack', '/o', '/h', 'SHA256', '/d', $stage, '/p', $package)
Set-Content "$Output/package.json" (@{ stem = $stem; version = $version; source = $revision
    identityName = $id.identityName; publisher = $id.publisher; file = (Split-Path $package -Leaf) } | ConvertTo-Json)
Remove-Item $work -Recurse -Force
Write-Output "MSIX_PACKAGE_OK $package version=$version bytes=$((Get-Item $package).Length)"
