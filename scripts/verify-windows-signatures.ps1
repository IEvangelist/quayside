<#
.SYNOPSIS
Checks the Authenticode signatures on signed Windows installers before a release uses them.

.DESCRIPTION
Each MSI and NSIS installer in -Path, and the app inside each MSI, must pass `signtool verify /pa`
(a valid signature from a certificate Windows trusts for code signing) and carry a timestamp, so
the signature outlives the certificate. So must each file -Programs names in -Path, such as the
OpenVMM that microVM sandboxes run. One certificate must have signed them all. The NSIS installer
is checked on the outside only: SignPath can't sign the app inside it.

The app is read out of the MSI's embedded cabinet through the Windows Installer API and tar.exe,
without installing anything, so it works for an ARM64 MSI on an x64 runner too. A table of results
goes to the job summary when there is one. Exits 1 if any check fails.

.EXAMPLE
pwsh -File scripts/verify-windows-signatures.ps1 -Path signed -Expect 4 -Programs openvmm.exe
#>
param(
    [Parameter(Mandatory)] [string] $Path,
    # How many installers -Path should hold; 0 accepts any number but none.
    [int] $Expect = 0,
    # The file inside each MSI that must be signed.
    [string] $App = 'quayside.exe',
    # Other signed programs -Path must hold.
    [string[]] $Programs = @()
)

$ErrorActionPreference = 'Stop'

function Find-SignTool {
    $found = Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin\*\x64\signtool.exe" -ErrorAction SilentlyContinue |
        Sort-Object { [version]$_.Directory.Parent.Name } | Select-Object -Last 1
    if (-not $found) { throw 'signtool.exe from the Windows SDK isn''t installed.' }
    $found.FullName
}

# Copies one file out of an MSI's embedded cabinets into $Destination and returns its path, or
# $null when the MSI doesn't list it.
function Expand-MsiFile([string] $Msi, [string] $FileName, [string] $Destination) {
    $installer = New-Object -ComObject WindowsInstaller.Installer
    $db = $installer.OpenDatabase($Msi, 0)
    try {
        # A cabinet stores each file under its File table key; FileName is "SHORT~1.EXE|long-name.exe".
        $key = $null
        $view = $db.OpenView('SELECT `File`, `FileName` FROM `File`')
        [void]$view.Execute()
        while ($row = $view.Fetch()) {
            if (($row.StringData(2) -split '\|')[-1] -eq $FileName) { $key = $row.StringData(1) }
        }
        [void]$view.Close()
        if (-not $key) { return $null }

        # Embedded cabinets are the Media table's entries that start with '#', each a stream.
        $cabinets = @()
        $view = $db.OpenView('SELECT `Cabinet` FROM `Media`')
        [void]$view.Execute()
        while ($row = $view.Fetch()) {
            $name = $row.StringData(1)
            if ($name.StartsWith('#')) { $cabinets += $name.Substring(1) }
        }
        [void]$view.Close()

        foreach ($cabinet in $cabinets) {
            $view = $db.OpenView("SELECT ``Data`` FROM ``_Streams`` WHERE ``Name``='$cabinet'")
            [void]$view.Execute()
            $row = $view.Fetch()
            $size = $row.DataSize(1)
            $bytes = [byte[]]::new($size)
            for ($at = 0; $at -lt $size; $at += $count) {
                $count = [Math]::Min(4MB, $size - $at)
                # Format 3 returns the raw bytes two to a character; copying the characters' memory
                # keeps every byte, where decoding them as text wouldn't.
                $chars = $row.ReadStream(1, $count, 3).ToCharArray()
                $chunk = [byte[]]::new($chars.Length * 2)
                [Buffer]::BlockCopy($chars, 0, $chunk, 0, $chunk.Length)
                [Array]::Copy($chunk, 0, $bytes, $at, $count)
            }
            [void]$view.Close()
            $cab = Join-Path $Destination $cabinet
            [IO.File]::WriteAllBytes($cab, $bytes)
            # tar.exe (bsdtar, part of Windows) reads cabinets and keeps each member's name.
            & tar.exe -xf $cab -C $Destination $key 2>$null
            $member = Join-Path $Destination $key
            if (Test-Path -LiteralPath $member) {
                $out = Join-Path $Destination $FileName
                Move-Item -LiteralPath $member $out -Force
                return $out
            }
        }
        $null
    } finally {
        [void][Runtime.InteropServices.Marshal]::ReleaseComObject($db)
        [void][Runtime.InteropServices.Marshal]::ReleaseComObject($installer)
    }
}

function Test-Signature([string] $File, [string] $Label) {
    $output = & $script:signtool verify /pa /v $File 2>&1
    $verified = $LASTEXITCODE -eq 0
    $sig = Get-AuthenticodeSignature -LiteralPath $File
    $problems = @()
    if (-not $verified) {
        $reason = ($output | Where-Object { "$_" -match 'SignTool Error' } | Select-Object -First 1)
        $problems += "signtool verify /pa failed$(if ($reason) { " ($("$reason".Trim() -replace '^SignTool Error:\s*'))" })"
    } elseif ($sig.Status -ne 'Valid') {
        $problems += "Windows reports the signature as $($sig.Status)"
    }
    if ($sig.SignerCertificate -and -not $sig.TimeStamperCertificate) { $problems += 'the signature has no timestamp' }
    [pscustomobject]@{
        Label      = $Label
        Passed     = -not $problems
        Problems   = $problems -join '; '
        Signer     = if ($sig.SignerCertificate) { $sig.SignerCertificate.GetNameInfo('SimpleName', $false) } else { '' }
        Thumbprint = if ($sig.SignerCertificate) { $sig.SignerCertificate.Thumbprint } else { '' }
        Timestamp  = if ($sig.TimeStamperCertificate) { $sig.TimeStamperCertificate.GetNameInfo('SimpleName', $false) } else { '' }
    }
}

$script:signtool = Find-SignTool
$installers = @(Get-ChildItem -LiteralPath $Path -File | Where-Object { $_.Name -like '*.msi' -or $_.Name -like '*-setup.exe' } | Sort-Object Name)
$failed = @()
if (-not $installers) { $failed += "No installers in $Path." }
elseif ($Expect -and $installers.Count -ne $Expect) {
    $failed += "Expected $Expect installers in $Path, found $($installers.Count): $($installers.Name -join ', ')."
}

$results = @()
$work = Join-Path ([IO.Path]::GetTempPath()) "verify-signatures-$PID"
foreach ($installer in $installers) {
    $results += Test-Signature $installer.FullName $installer.Name
    if ($installer.Extension -eq '.msi') {
        $dir = Join-Path $work ([IO.Path]::GetFileNameWithoutExtension($installer.Name))
        New-Item -ItemType Directory -Force $dir | Out-Null
        $inner = Expand-MsiFile $installer.FullName $App $dir
        if ($inner) { $results += Test-Signature $inner "$($installer.Name) > $App" }
        else { $failed += "$($installer.Name) doesn't contain $App." }
    }
}
Remove-Item -Recurse -Force $work -ErrorAction SilentlyContinue
foreach ($program in $Programs) {
    $file = Join-Path $Path $program
    if (Test-Path -LiteralPath $file) { $results += Test-Signature $file $program }
    else { $failed += "$program isn't in $Path." }
}

foreach ($result in $results | Where-Object { -not $_.Passed }) { $failed += "$($result.Label): $($result.Problems)." }
$certificates = @($results | Where-Object Thumbprint | Select-Object -ExpandProperty Thumbprint -Unique)
if ($certificates.Count -gt 1) { $failed += "More than one certificate signed these files: $($certificates -join ', ')." }

$results | Format-Table Label, Passed, Signer, Timestamp, Problems -AutoSize -Wrap | Out-String -Width 200 | Write-Host
if ($env:GITHUB_STEP_SUMMARY) {
    $lines = @('### Windows signatures', '', '| File | `signtool verify /pa` and timestamp | Signed by | Timestamped by |', '|---|---|---|---|')
    foreach ($r in $results) {
        $mark = if ($r.Passed) { '✅ Valid' } else { "❌ $($r.Problems)" }
        $lines += "| $($r.Label) | $mark | $($r.Signer) | $($r.Timestamp) |"
    }
    $lines += '', 'The NSIS installers are signed on the outside only; the app inside them isn''t signed.', ''
    $lines | Add-Content -LiteralPath $env:GITHUB_STEP_SUMMARY -Encoding utf8
}

if ($failed) {
    foreach ($message in $failed) { Write-Host "::error title=Windows signing::$message" }
    exit 1
}
Write-Host "Every installer, the $App inside each MSI$(if ($Programs) { " and $($Programs -join ', ')" }) has a valid, timestamped signature from one certificate."
