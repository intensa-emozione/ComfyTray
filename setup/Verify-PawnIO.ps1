$ErrorActionPreference = 'Stop'
$sig = Get-AuthenticodeSignature -LiteralPath "$PSScriptRoot\PawnIO_setup.exe"
if ($sig.Status -ne 'Valid' -or $sig.SignerCertificate.Thumbprint -ne 'F380DCC9F706E2756A5047B832FFE719E1BC35F5') {
    exit 1
}
exit 0
