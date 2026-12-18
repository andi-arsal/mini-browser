# Menandatangani berkas dengan sertifikat penandatanganan kode "CN=Andi Arsal Nur" dari
# penyimpanan sertifikat pengguna. Kunci privatnya tidak pernah masuk repositori.
# Tanpa sertifikat itu (mis. di komputer lain) berkas dibiarkan tidak bertanda tangan.
param([Parameter(Mandatory)][string[]]$Files)
$ErrorActionPreference = 'Stop'

$cert = Get-ChildItem Cert:\CurrentUser\My -CodeSigningCert |
    Where-Object { $_.Subject -eq 'CN=Andi Arsal Nur' -and $_.HasPrivateKey -and $_.NotAfter -gt (Get-Date) } |
    Sort-Object NotAfter -Descending | Select-Object -First 1
if (-not $cert) { Write-Warning 'Sertifikat tidak ditemukan; berkas tidak ditandatangani.'; return }

foreach ($file in $Files) {
    # Stempel waktu membuat tanda tangan tetap sah setelah sertifikatnya kedaluwarsa.
    $result = Set-AuthenticodeSignature -FilePath $file -Certificate $cert -HashAlgorithm SHA256 `
        -TimestampServer 'http://timestamp.digicert.com'
    if (-not $result.SignerCertificate) { throw "Gagal menandatangani $file : $($result.StatusMessage)" }
    if (-not $result.TimeStamperCertificate) { Write-Warning "Tanpa stempel waktu: $file" }
    Write-Host "Ditandatangani: $(Split-Path -Leaf $file)"
}
