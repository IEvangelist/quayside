#requires -Version 7.4
<#
.SYNOPSIS
  Writes the WinGet manifests for a Stable Quayside release and checks them against WinGet's schema.

.DESCRIPTION
  WinGet installs Quayside; the app's own updater keeps it current. RequireExplicitUpgrade keeps
  `winget upgrade --all` away from the package, so the two never fight over an install.

  Reads the release (Latest unless -Tag is given) with gh, downloads its four Windows installers,
  checks each against the digest GitHub recorded on upload, reads each MSI's ProductCode and
  UpgradeCode with Windows Installer, and writes a version, installer and en-US locale manifest to
  <Output>\manifests\i\IEvangelist\Quayside\<version>, the layout microsoft/winget-pkgs uses.

  Windows only (it reads the MSIs through COM). Needs gh signed in, or GH_TOKEN set.

.EXAMPLE
  pwsh -File scripts\winget.ps1
  pwsh -File scripts\winget.ps1 -Tag v0.7.1 -Output target\winget
#>
param(
    [string]$Tag,
    [string]$Output = 'target/winget',
    [string]$Repository = 'IEvangelist/quayside'
)
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true

$id = 'IEvangelist.Quayside'
$manifestVersion = '1.10.0'
# WinGet's JSON schemas for manifest 1.10.0, at the winget-cli commit that last changed them.
$schemaCommit = 'b49f784e4b1d5bf2b8aa85dfbe3ba5d360b6be12'
$schemaSha256 = [ordered]@{
    version       = '330a3ece4ed602afb0c4f35290d14dec1e188e7b3c2fb330893ac3daac82b547'
    installer     = 'cca7bea1fbdaa18a3d5231de7f9f896b1dd41283c33a03a0565771861d393b31'
    defaultLocale = '77e406d25b35f908f70fb893335155e9e8a83aa59a6f3e9f959692e995e51e3c'
}

$release = (gh api ($Tag ? "repos/$Repository/releases/tags/$Tag" : "repos/$Repository/releases/latest")) | ConvertFrom-Json
$Tag = $release.tag_name
if ($release.draft -or $release.prerelease) { throw "$Tag is a draft or a prerelease. WinGet gets Stable releases only." }
if ($Tag -notmatch '^v(\d+\.\d+\.\d+)$') { throw "$Tag isn't a Stable vMAJOR.MINOR.PATCH tag." }
$version = $Matches[1]
$releaseDate = ([DateTimeOffset]$release.published_at).UtcDateTime.ToString('yyyy-MM-dd')

# setup.exe first: it installs per user with no admin prompt and is what the README recommends.
$installers = @(
    @{ Asset = "Quayside_${version}_x64-setup.exe"; Architecture = 'x64'; Type = 'nullsoft'; Scope = 'user' }
    @{ Asset = "Quayside_${version}_arm64-setup.exe"; Architecture = 'arm64'; Type = 'nullsoft'; Scope = 'user' }
    @{ Asset = "Quayside_${version}_x64_en-US.msi"; Architecture = 'x64'; Type = 'wix'; Scope = 'machine' }
    @{ Asset = "Quayside_${version}_arm64_en-US.msi"; Architecture = 'arm64'; Type = 'wix'; Scope = 'machine' }
)

$downloads = Join-Path ([IO.Path]::GetTempPath()) "quayside-winget-$version"
if (Test-Path $downloads) { Remove-Item $downloads -Recurse -Force }
New-Item -ItemType Directory -Force $downloads | Out-Null
foreach ($installer in $installers) {
    $asset = $release.assets | Where-Object name -CEQ $installer.Asset
    if (!$asset) { throw "$Tag doesn't carry $($installer.Asset)." }
    if ($asset.state -ne 'uploaded') { throw "$Tag hasn't finished uploading $($installer.Asset)." }
}
gh release download $Tag --repo $Repository --dir $downloads @($installers | ForEach-Object { '--pattern', $_.Asset })

function Get-MsiProperties([string]$Path) {
    $msi = New-Object -ComObject WindowsInstaller.Installer
    $db = $msi.OpenDatabase($Path, 0)
    try {
        $properties = @{}
        foreach ($name in 'ProductName', 'ProductVersion', 'ProductCode', 'UpgradeCode') {
            $view = $db.OpenView("SELECT ``Value`` FROM ``Property`` WHERE ``Property`` = '$name'")
            $view.Execute()
            $record = $view.Fetch()
            $properties[$name] = $record ? $record.StringData(1) : $null
            $view.Close()
        }
        $properties
    } finally {
        [void][Runtime.InteropServices.Marshal]::ReleaseComObject($db)
        [void][Runtime.InteropServices.Marshal]::ReleaseComObject($msi)
    }
}

$entries = foreach ($installer in $installers) {
    $path = Join-Path $downloads $installer.Asset
    $sha256 = (Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash
    $digest = ($release.assets | Where-Object name -CEQ $installer.Asset).digest
    if ($digest -and $digest -ne "sha256:$($sha256.ToLowerInvariant())") {
        throw "$($installer.Asset) doesn't match the digest GitHub recorded ($digest)."
    }
    $entry = [ordered]@{
        Architecture    = $installer.Architecture
        InstallerType   = $installer.Type
        Scope           = $installer.Scope
        InstallerUrl    = "https://github.com/$Repository/releases/download/$Tag/$($installer.Asset)"
        InstallerSha256 = $sha256
    }
    if ($installer.Type -eq 'nullsoft') {
        # The NSIS installer registers under HKCU\...\Uninstall\Quayside.
        $entry.ProductCode = 'Quayside'
    } else {
        $msi = Get-MsiProperties $path
        if ($msi.ProductVersion -ne $version) { throw "$($installer.Asset) is version $($msi.ProductVersion), not $version." }
        if ($msi.ProductName -cne 'Quayside') { throw "$($installer.Asset) registers as '$($msi.ProductName)', not 'Quayside'." }
        if (!$msi.ProductCode -or !$msi.UpgradeCode) { throw "$($installer.Asset) has no ProductCode or UpgradeCode." }
        $entry.ProductCode = $msi.ProductCode
        $entry.AppsAndFeaturesEntries = @([ordered]@{ UpgradeCode = $msi.UpgradeCode })
    }
    Write-Host "$($installer.Asset): SHA-256 $sha256, ProductCode $($entry.ProductCode)"
    $entry
}

$manifests = [ordered]@{
    version       = [ordered]@{
        PackageIdentifier = $id
        PackageVersion    = $version
        DefaultLocale     = 'en-US'
        ManifestType      = 'version'
        ManifestVersion   = $manifestVersion
    }
    installer     = [ordered]@{
        PackageIdentifier      = $id
        PackageVersion         = $version
        InstallerLocale        = 'en-US'
        UpgradeBehavior        = 'install'
        # Install-only: `winget upgrade --all` skips Quayside, whose updater owns updates.
        RequireExplicitUpgrade = $true
        ReleaseDate            = $releaseDate
        Installers             = @($entries)
        ManifestType           = 'installer'
        ManifestVersion        = $manifestVersion
    }
    defaultLocale = [ordered]@{
        PackageIdentifier   = $id
        PackageVersion      = $version
        PackageLocale       = 'en-US'
        Publisher           = 'David Pine'
        PublisherUrl        = 'https://github.com/IEvangelist'
        PublisherSupportUrl = "https://github.com/$Repository/issues"
        Author              = 'David Pine'
        PackageName         = 'Quayside'
        PackageUrl          = 'https://ievangelist.github.io/quayside/'
        License             = 'MIT'
        LicenseUrl          = "https://github.com/$Repository/blob/$Tag/LICENSE"
        Copyright           = 'Copyright (c) 2026-Present David Pine'
        ShortDescription    = "Run and manage containers on WSL Containers, Docker Engine or Podman, with no Docker Desktop required."
        Description         = 'Quayside is a desktop app for containers. Run, inspect and manage containers, images, volumes, networks, Compose apps and Kubernetes on WSL Containers, Docker Engine or Podman. It updates itself after the first install.'
        Moniker             = 'quayside'
        Tags                = @('compose', 'containers', 'docker', 'kubernetes', 'podman', 'wsl', 'wslc')
        ReleaseNotesUrl     = "https://github.com/$Repository/releases/tag/$Tag"
        Documentations      = @([ordered]@{ DocumentLabel = 'Docs'; DocumentUrl = 'https://ievangelist.github.io/quayside/' })
        ManifestType        = 'defaultLocale'
        ManifestVersion     = $manifestVersion
    }
}

# Plain YAML where that's unambiguous, single quotes otherwise (versions, dates, GUIDs, hashes).
function Format-Scalar($Value) {
    if ($Value -is [bool]) { return $Value.ToString().ToLowerInvariant() }
    $text = [string]$Value
    $plain = $text -match '^[A-Za-z][^\r\n]*$' -and $text -notmatch ': |:$| #|\s$' -and
        $text -notmatch '^(?i:true|false|yes|no|on|off|null|y|n)$'
    $plain ? $text : "'" + $text.Replace("'", "''") + "'"
}

function ConvertTo-Yaml([Collections.IDictionary]$Map) {
    foreach ($key in $Map.Keys) {
        $value = $Map[$key]
        if ($value -is [array]) {
            "${key}:"
            foreach ($item in $value) {
                if ($item -is [Collections.IDictionary]) {
                    $lines = @(ConvertTo-Yaml $item)
                    "- $($lines[0])"
                    $lines | Select-Object -Skip 1 | ForEach-Object { "  $_" }
                } else {
                    "- $(Format-Scalar $item)"
                }
            }
        } else {
            "${key}: $(Format-Scalar $value)"
        }
    }
}

$schemaDir = Join-Path ([IO.Path]::GetTempPath()) "quayside-winget-schema-$schemaCommit"
New-Item -ItemType Directory -Force $schemaDir | Out-Null
$dir = Join-Path $Output "manifests/i/IEvangelist/Quayside/$version"
if (Test-Path $dir) { Remove-Item $dir -Recurse -Force }
New-Item -ItemType Directory -Force $dir | Out-Null

foreach ($type in $manifests.Keys) {
    $schema = Join-Path $schemaDir "$type.json"
    if (!(Test-Path $schema) -or (Get-FileHash $schema).Hash -ne $schemaSha256[$type]) {
        Invoke-WebRequest "https://raw.githubusercontent.com/microsoft/winget-cli/$schemaCommit/schemas/JSON/manifests/v$manifestVersion/manifest.$type.$manifestVersion.json" -OutFile $schema
        if ((Get-FileHash $schema).Hash -ne $schemaSha256[$type]) { throw "WinGet's $type schema doesn't match its pinned SHA-256." }
    }
    $errors = $null
    if (!(Test-Json -Json ($manifests[$type] | ConvertTo-Json -Depth 10) -SchemaFile $schema -ErrorVariable errors -ErrorAction SilentlyContinue)) {
        throw "The $type manifest doesn't match WinGet's schema: $($errors -join '; ')"
    }
    $file = switch ($type) {
        version { "$id.yaml" }
        installer { "$id.installer.yaml" }
        defaultLocale { "$id.locale.en-US.yaml" }
    }
    $text = @(
        "# yaml-language-server: `$schema=https://aka.ms/winget-manifest.$type.$manifestVersion.schema.json"
        "# Created by scripts/winget.ps1 in https://github.com/$Repository"
        ''
        ConvertTo-Yaml $manifests[$type]
    ) -join "`n"
    [IO.File]::WriteAllText((Join-Path $dir $file), "$text`n", [Text.UTF8Encoding]::new($false))
}

Remove-Item $downloads -Recurse -Force
Write-Host "$id $version`: $dir"
if ($env:GITHUB_OUTPUT) {
    "version=$version", "path=$dir" | Out-File -FilePath $env:GITHUB_OUTPUT -Append -Encoding utf8
}
