#requires -Version 7.4
<#
.SYNOPSIS
  Builds Quayside's MSIX package for the Microsoft Store from a built quayside.exe, or joins the
  packages for each architecture into one bundle.

.DESCRIPTION
  Lays out quayside.exe, the Store icons and packaging/msix/AppxManifest.xml (with its {{...}}
  values filled in) in <Output>\layout, then:

  - with -Register, registers that folder as an installed app, for trying the package on this PC.
    Needs Developer Mode, and no signing.
  - otherwise, packs it into <Output>\Quayside_<version>_<arch>.msix with MakeAppx from the
    Windows SDK. The Store signs what it accepts, so the package isn't signed here.

  With -Bundle, joins every .msix in that folder into <Output>\Quayside_<version>.msixbundle, which
  is what release.yml submits to the Store, so each PC gets its own architecture's package.

  -Name, -Publisher and -PublisherDisplayName default to the Store's identity for Quayside
  (Partner Center > Quayside > Product identity), which the Store checks on upload.

.EXAMPLE
  pnpm tauri build --no-bundle
  pwsh -File scripts\msix.ps1 -Exe src-tauri\target\release\quayside.exe -Register

.EXAMPLE
  pwsh -File scripts\msix.ps1 -Bundle target\msix-all -Output target\msix
#>
[CmdletBinding(DefaultParameterSetName = 'Package')]
param(
    [Parameter(Mandatory, ParameterSetName = 'Package')][string]$Exe,
    # The WSL relay for this architecture (release.yml's wsl-relay job). Without it, Docker in WSL
    # distros is off, as in any build without the relay.
    [Parameter(ParameterSetName = 'Package')][string]$Relay,
    [Parameter(ParameterSetName = 'Package')][ValidateSet('x64', 'arm64')][string]$Arch = 'x64',
    [Parameter(ParameterSetName = 'Package')][string]$Name = 'DavidPine.Quayside',
    [Parameter(ParameterSetName = 'Package')][string]$Publisher = 'CN=D978F92C-A5CA-45B8-8FC2-B8AB05824218',
    [Parameter(ParameterSetName = 'Package')][string]$PublisherDisplayName = 'David Pine',
    [Parameter(ParameterSetName = 'Package')][switch]$Register,
    # A folder of .msix packages, one per architecture, to join into one .msixbundle.
    [Parameter(Mandatory, ParameterSetName = 'Bundle')][string]$Bundle,
    [string]$Version,
    [string]$Output = 'target/msix'
)
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true

$root = Split-Path $PSScriptRoot -Parent
if (-not $Version) {
    $Version = (Get-Content (Join-Path $root 'src-tauri/tauri.conf.json') -Raw | ConvertFrom-Json).version
}
# The Store wants four parts, and the fourth is its own and must be 0.
$core = ($Version -split '[-+]')[0]
$parts = @($core -split '\.')
if ($parts.Count -ne 3 -or ($parts | Where-Object { $_ -notmatch '^\d+$' })) { throw "Version '$Version' isn't major.minor.patch." }
$packageVersion = "$core.0"

function Get-MakeAppx {
    $found = Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin\*\x64\makeappx.exe" -ErrorAction SilentlyContinue |
        Where-Object { $_.Directory.Parent.Name -as [version] } |
        Sort-Object { [version]$_.Directory.Parent.Name } | Select-Object -Last 1
    if (-not $found) { throw 'MakeAppx.exe not found. Install the Windows SDK.' }
    $found.FullName
}

if ($PSCmdlet.ParameterSetName -eq 'Bundle') {
    $packages = @(Get-ChildItem $Bundle -Filter *.msix -File)
    if ($packages.Count -eq 0) { throw "No .msix packages in $Bundle." }
    New-Item -ItemType Directory $Output -Force | Out-Null
    $bundleFile = Join-Path $Output "Quayside_$core.msixbundle"
    & (Get-MakeAppx) bundle /o /d $Bundle /p $bundleFile /bv $packageVersion | Out-Host
    Write-Host "Bundled $($packages.Name -join ', ') into $bundleFile"
    return
}

$layout = Join-Path $Output 'layout'
if (Test-Path $layout) { Remove-Item $layout -Recurse -Force }
New-Item -ItemType Directory (Join-Path $layout 'Assets') -Force | Out-Null

Copy-Item $Exe (Join-Path $layout 'quayside.exe')
# Beside the exe, where the installers put it. bin\quayside.cmd stays out: the package's
# execution alias is `quayside`, and the install folder's path changes with every version.
if ($Relay) {
    New-Item -ItemType Directory (Join-Path $layout 'wsl-relay') -Force | Out-Null
    Copy-Item $Relay (Join-Path $layout 'wsl-relay/quayside-wsl-relay')
}
foreach ($icon in 'StoreLogo.png', 'Square150x150Logo.png', 'Square44x44Logo.png') {
    Copy-Item (Join-Path $root "src-tauri/icons/$icon") (Join-Path $layout "Assets/$icon")
}

$escape = { param($s) [System.Security.SecurityElement]::Escape($s) }
$manifest = (Get-Content (Join-Path $root 'packaging/msix/AppxManifest.xml') -Raw).
    Replace('{{NAME}}', (& $escape $Name)).
    Replace('{{PUBLISHER}}', (& $escape $Publisher)).
    Replace('{{PUBLISHER_DISPLAY_NAME}}', (& $escape $PublisherDisplayName)).
    Replace('{{VERSION}}', $packageVersion).
    Replace('{{ARCH}}', $Arch)
if ($manifest -match '\{\{\w+\}\}') { throw "AppxManifest.xml still has $($Matches[0])." }
Set-Content (Join-Path $layout 'AppxManifest.xml') $manifest -NoNewline -Encoding utf8

if ($Register) {
    Add-AppxPackage -Register (Resolve-Path (Join-Path $layout 'AppxManifest.xml')) -ForceUpdateFromAnyVersion
    Write-Host "Registered $Name $packageVersion from $layout"
    return
}

$package = Join-Path $Output "Quayside_${core}_$Arch.msix"
& (Get-MakeAppx) pack /o /d $layout /p $package | Out-Host
Write-Host "Packed $package"
