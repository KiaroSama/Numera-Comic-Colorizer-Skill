[CmdletBinding()]
param()

$ErrorActionPreference = 'Stop'
if (-not $IsWindows -or [string]::IsNullOrWhiteSpace($env:RUNNER_TEMP)) {
    throw 'The Authenticode smoke test requires a hosted Windows runner.'
}
if ((Test-Path Env:NUMERA_SIGNING_PFX_BASE64) -or (Test-Path Env:NUMERA_SIGNING_PASSWORD)) {
    throw 'The Authenticode smoke test requires a clean signing environment.'
}

$runId = [guid]::NewGuid().ToString('N')
$scratch = Join-Path $env:RUNNER_TEMP "numera-authenticode-$runId"
$null = New-Item -ItemType Directory -Path $scratch
$binary = Join-Path $scratch 'smoke fixture.exe'
$pfx = Join-Path $scratch 'smoke fixture.pfx'
$manifest = Join-Path $scratch 'fixture publisher.json'
$fixtureMy = $null
$fixtureRoot = $null
try {
    $source = Join-Path $env:SystemRoot 'System32\where.exe'
    $sourceDigest = (Get-FileHash -LiteralPath $source -Algorithm SHA256).Hash
    Copy-Item -LiteralPath $source -Destination $binary
    $fixtureBytes = [System.IO.File]::ReadAllBytes($binary)
    if ($fixtureBytes.Length -le 0x40 -or [BitConverter]::ToInt32($fixtureBytes, 0x3c) -le 0x40) {
        throw 'The Windows smoke fixture has no PE DOS stub to vary.'
    }
    # Alter one DOS stub byte in the copy so the Windows catalog does not identify it as the system file.
    $fixtureBytes[0x40] = $fixtureBytes[0x40] -bxor 1
    [System.IO.File]::WriteAllBytes($binary, $fixtureBytes)
    $beforeSigning = (Get-FileHash -LiteralPath $binary -Algorithm SHA256).Hash

    $fixture = New-SelfSignedCertificate -Type CodeSigningCert -Subject "CN=Numera Authenticode smoke $runId" `
        -HashAlgorithm SHA256 -KeyAlgorithm RSA -KeyLength 2048 -KeyExportPolicy Exportable `
        -NotAfter ([DateTime]::UtcNow.AddDays(1)) -CertStoreLocation Cert:\CurrentUser\My
    $fixtureMy = "Cert:\CurrentUser\My\$($fixture.Thumbprint)"
    $fixtureRoot = "Cert:\LocalMachine\Root\$($fixture.Thumbprint)"
    $fixtureSha256 = [Convert]::ToHexString([System.Security.Cryptography.SHA256]::HashData($fixture.RawData))
    [ordered]@{
        certificate_pem = $fixture.ExportCertificatePem()
        certificate_thumbprint = $fixture.Thumbprint
        certificate_sha256 = $fixtureSha256
    } | ConvertTo-Json | Set-Content -LiteralPath $manifest -Encoding utf8

    $fixturePassword = [guid]::NewGuid().ToString('N')
    $securePassword = ConvertTo-SecureString $fixturePassword -AsPlainText -Force
    $null = Export-PfxCertificate -Cert $fixture -FilePath $pfx -Password $securePassword `
        -ChainOption EndEntityCertOnly
    Remove-Item -LiteralPath $fixtureMy -DeleteKey -Force -Confirm:$false
    if ((Test-Path -LiteralPath $fixtureMy) -or (Test-Path -LiteralPath $fixtureRoot)) {
        throw 'The disposable certificate must start outside the signing and trust stores.'
    }

    $env:NUMERA_SIGNING_PASSWORD = $fixturePassword
    $env:NUMERA_SIGNING_PFX_BASE64 = [Convert]::ToBase64String([System.IO.File]::ReadAllBytes($pfx))
    Remove-Item -LiteralPath $pfx -Force
    $signingScratchBefore = @(Get-ChildItem -LiteralPath $env:RUNNER_TEMP -Directory -Filter 'numera-signing-*' |
        ForEach-Object FullName)
    $proof = & (Join-Path $PSScriptRoot 'windows-authenticode.ps1') -BinaryPath $binary -PublisherManifest $manifest
    if ($proof.SignerThumbprint -ne $fixture.Thumbprint -or $proof.SignerSha256 -ne $fixtureSha256 -or
        [string]::IsNullOrWhiteSpace($proof.TimestampThumbprint) -or
        $beforeSigning -eq (Get-FileHash -LiteralPath $binary -Algorithm SHA256).Hash) {
        throw 'The smoke fixture lacks a signature and timestamp from the expected fixture certificate.'
    }
    if ((Test-Path -LiteralPath $fixtureMy) -or (Test-Path -LiteralPath $fixtureRoot) -or
        (Test-Path Env:NUMERA_SIGNING_PASSWORD) -or (Test-Path Env:NUMERA_SIGNING_PFX_BASE64)) {
        throw 'The Authenticode step left disposable credentials or trust behind.'
    }
    $newScratch = Get-ChildItem -LiteralPath $env:RUNNER_TEMP -Directory -Filter 'numera-signing-*' |
        Where-Object { $_.FullName -notin $signingScratchBefore }
    if ($newScratch -or $sourceDigest -ne (Get-FileHash -LiteralPath $source -Algorithm SHA256).Hash) {
        throw 'The Authenticode step left signing files behind or changed the system fixture.'
    }
    Write-Host 'Verified disposable Authenticode signing, RFC 3161 timestamp, and cleanup.'
} finally {
    Remove-Item Env:NUMERA_SIGNING_PASSWORD, Env:NUMERA_SIGNING_PFX_BASE64 -ErrorAction SilentlyContinue
    try {
        if ($fixtureMy -and (Test-Path -LiteralPath $fixtureMy)) {
            Remove-Item -LiteralPath $fixtureMy -DeleteKey -Force -Confirm:$false
        }
        if ($fixtureRoot -and (Test-Path -LiteralPath $fixtureRoot)) {
            Remove-Item -LiteralPath $fixtureRoot -Force -Confirm:$false
        }
    } finally {
        Remove-Item -LiteralPath $scratch -Recurse -Force
    }
}
