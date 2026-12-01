[CmdletBinding()]
param(
    [string]$BinaryPath = 'bin/numera-comic-colorizer.exe',
    [string]$PublisherManifest = 'docs/signing/publisher.json'
)

$ErrorActionPreference = 'Stop'
if (-not $IsWindows -or [string]::IsNullOrWhiteSpace($env:RUNNER_TEMP)) {
    throw 'Authenticode signing requires a Windows runner with RUNNER_TEMP.'
}
if ([string]::IsNullOrWhiteSpace($env:NUMERA_SIGNING_PFX_BASE64) -or
    [string]::IsNullOrWhiteSpace($env:NUMERA_SIGNING_PASSWORD)) {
    throw 'The signing environment needs a publisher PFX and password.'
}

function Invoke-SignTool {
    param(
        [string]$Tool,
        [string]$Phase,
        [string[]]$ToolArguments
    )

    $start = [System.Diagnostics.ProcessStartInfo]::new()
    $start.FileName = $Tool
    $start.UseShellExecute = $false
    foreach ($argument in $ToolArguments) {
        $start.ArgumentList.Add($argument)
    }
    $process = [System.Diagnostics.Process]::Start($start)
    try {
        if (-not $process.WaitForExit(120000)) {
            if (-not $process.HasExited) { $process.Kill($true) }
            $null = $process.WaitForExit(10000)
            throw "SignTool timed out during $Phase."
        }
        if ($process.ExitCode -ne 0) {
            throw "SignTool failed during $Phase with exit code $($process.ExitCode)."
        }
    } finally {
        $process.Dispose()
    }
}

$binary = (Resolve-Path -LiteralPath $BinaryPath).Path
if (-not (Test-Path -LiteralPath $binary -PathType Leaf)) {
    throw 'The signing target must be an executable file.'
}
$publisher = Get-Content -LiteralPath $PublisherManifest -Raw -Encoding utf8 | ConvertFrom-Json
$expected = [System.Security.Cryptography.X509Certificates.X509Certificate2]::CreateFromPem($publisher.certificate_pem)
$pinnedSha256 = [Convert]::ToHexString([System.Security.Cryptography.SHA256]::HashData($expected.RawData))
if ($expected.Thumbprint -ne $publisher.certificate_thumbprint -or
    $pinnedSha256 -ne $publisher.certificate_sha256) {
    throw 'The publisher certificate does not match the pinned fingerprint.'
}

$sdk = Join-Path ${env:ProgramFiles(x86)} 'Windows Kits\10\bin'
$tool = Get-ChildItem (Join-Path $sdk '*\x64\signtool.exe') -File |
    Sort-Object { [version]$_.Directory.Parent.Name } -Descending | Select-Object -First 1
if ($null -eq $tool) { throw 'Windows SDK SignTool was not found.' }

$scratch = Join-Path $env:RUNNER_TEMP ('numera-signing-' + [guid]::NewGuid().ToString('N'))
$null = New-Item -ItemType Directory -Path $scratch
$pfx = Join-Path $scratch 'publisher.pfx'
$publicCert = Join-Path $scratch 'publisher.cer'
$rootPath = "Cert:\LocalMachine\Root\$($expected.Thumbprint)"
$myPaths = @()
$addedRoot = $false
try {
    Write-Host 'Loading and checking the protected signing PFX.'
    [System.IO.File]::WriteAllBytes($pfx, [Convert]::FromBase64String($env:NUMERA_SIGNING_PFX_BASE64))
    $password = ConvertTo-SecureString $env:NUMERA_SIGNING_PASSWORD -AsPlainText -Force
    Remove-Item Env:NUMERA_SIGNING_PFX_BASE64, Env:NUMERA_SIGNING_PASSWORD
    $pfxData = Get-PfxData -FilePath $pfx -Password $password
    $leaves = @($pfxData.EndEntityCertificates | Where-Object Thumbprint -eq $expected.Thumbprint)
    if ($leaves.Count -ne 1 -or
        [Convert]::ToHexString([System.Security.Cryptography.SHA256]::HashData($leaves[0].RawData)) -ne $pinnedSha256) {
        throw 'The signing PFX does not contain the pinned publisher certificate.'
    }
    $incomingPaths = @($pfxData.EndEntityCertificates) + @($pfxData.OtherCertificates) |
        Where-Object { $null -ne $_ } |
        ForEach-Object { "Cert:\CurrentUser\My\$($_.Thumbprint)" } |
        Sort-Object -Unique
    if ($incomingPaths | Where-Object { Test-Path -LiteralPath $_ }) {
        throw 'A signing PFX certificate already exists in the personal store.'
    }
    $myPaths = @($incomingPaths)
    $null = Import-PfxCertificate -FilePath $pfx -Password $password -CertStoreLocation Cert:\CurrentUser\My
    Remove-Item -LiteralPath $pfx -Force
    $imported = Get-Item -LiteralPath "Cert:\CurrentUser\My\$($expected.Thumbprint)"
    if (-not $imported.HasPrivateKey) {
        throw 'The signing PFX does not contain the pinned publisher private key.'
    }

    Write-Host 'Preparing trust for the pinned certificate in the Windows machine store.'
    if (-not (Test-Path -LiteralPath $rootPath)) {
        [System.IO.File]::WriteAllBytes($publicCert, $expected.RawData)
        $addedRoot = $true
        $null = Import-Certificate -FilePath $publicCert -CertStoreLocation Cert:\LocalMachine\Root -Confirm:$false
    }
    $trusted = Get-Item -LiteralPath $rootPath
    if ([Convert]::ToHexString([System.Security.Cryptography.SHA256]::HashData($trusted.RawData)) -ne $pinnedSha256) {
        throw 'The trusted certificate does not match the pinned publisher.'
    }

    Write-Host 'Signing the Windows executable.'
    Invoke-SignTool -Tool $tool.FullName -Phase 'signing' -ToolArguments @(
        'sign', '/sha1', $expected.Thumbprint, '/s', 'My', '/fd', 'SHA256', $binary
    )
    Write-Host 'Adding the RFC 3161 timestamp.'
    Invoke-SignTool -Tool $tool.FullName -Phase 'timestamping' -ToolArguments @(
        'timestamp', '/tr', 'http://timestamp.digicert.com', '/td', 'SHA256', $binary
    )
    Write-Host 'Verifying the Windows executable and timestamp.'
    Invoke-SignTool -Tool $tool.FullName -Phase 'verification' -ToolArguments @(
        'verify', '/pa', '/all', '/tw', $binary
    )
    $signature = Get-AuthenticodeSignature -LiteralPath $binary
    if ($signature.Status -ne 'Valid' -or
        $signature.SignerCertificate.Thumbprint -ne $expected.Thumbprint -or
        $null -eq $signature.TimeStamperCertificate) {
        throw 'The file does not have a valid signature and timestamp from the pinned publisher.'
    }
    $signerSha256 = [Convert]::ToHexString([System.Security.Cryptography.SHA256]::HashData($signature.SignerCertificate.RawData))
    if ($signerSha256 -ne $pinnedSha256) {
        throw 'The Authenticode signer does not match the pinned publisher certificate.'
    }
    [pscustomobject]@{
        SignerThumbprint = $signature.SignerCertificate.Thumbprint
        SignerSha256 = $signerSha256
        TimestampThumbprint = $signature.TimeStamperCertificate.Thumbprint
    }
} finally {
    try {
        if ($addedRoot -and (Test-Path -LiteralPath $rootPath)) {
            Remove-Item -LiteralPath $rootPath -Force -Confirm:$false
        }
    } finally {
        try {
            foreach ($certPath in $myPaths) {
                if (Test-Path -LiteralPath $certPath) {
                    Remove-Item -LiteralPath $certPath -DeleteKey -Force -Confirm:$false
                }
            }
        } finally {
            Remove-Item -LiteralPath $scratch -Recurse -Force
        }
    }
}
