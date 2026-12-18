# Menyalin hasil build dari dist\ ke website\downloads\ dan menulis sidik jari SHA-256.
# Jalankan setiap kali dist\ dibangun ulang, sebelum situs diunggah.
# -Url https://alamat-situs/ sekaligus mengisi alamat untuk pratinjau tautan
# (WhatsApp, Facebook, dan lainnya).
param([string]$Url)

$ErrorActionPreference = 'Stop'
if ($Url -and $Url -notmatch '^https://') { throw 'Url harus diawali https://' }

$dist = Join-Path (Split-Path $PSScriptRoot) 'dist'
$out = Join-Path $PSScriptRoot 'downloads'
New-Item -ItemType Directory -Force $out | Out-Null

$sums = foreach ($name in 'MiniBrowser-Setup.exe', 'MiniBrowser.exe', 'MiniBrowser-Setup-Full.exe', 'mini-browser_0.1.1_amd64.deb') {
    Copy-Item (Join-Path $dist $name) $out -Force
    $hash = (Get-FileHash (Join-Path $out $name) -Algorithm SHA256).Hash.ToLower()
    "$hash  $name"
}
$sums | Set-Content (Join-Path $out 'SHA256SUMS.txt') -Encoding ascii
$sums

if ($Url) {
    $base = $Url.TrimEnd('/') + '/'
    $page = Join-Path $PSScriptRoot 'index.html'
    $utf8 = New-Object Text.UTF8Encoding $false
    $html = [IO.File]::ReadAllText($page, $utf8)
    $old = [regex]::Match($html, '<meta property="og:url" content="([^"]*)">').Groups[1].Value
    if (-not $old) { throw 'Tag og:url tidak ditemukan di index.html' }
    $html = $html.Replace("content=`"$old`"", "content=`"$base`"")
    $html = $html.Replace("content=`"${old}assets/share.jpg`"", "content=`"${base}assets/share.jpg`"")
    [IO.File]::WriteAllText($page, $html, $utf8)
    "Alamat pratinjau: $base"
}
