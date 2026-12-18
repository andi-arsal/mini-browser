# Membangun satu berkas: dist\MiniBrowser.exe (WebView2 dipakai dari Windows, tanpa pendamping).
# 'Continue': peringatan cargo (stderr) bukan kegagalan; yang dicek adalah $LASTEXITCODE.
$ErrorActionPreference = 'Continue'
cargo build --release
if ($LASTEXITCODE) { throw 'build gagal' }
New-Item -ItemType Directory dist -Force | Out-Null
Copy-Item target\release\mini-browser.exe dist\MiniBrowser.exe -Force
& "$PSScriptRoot\sign.ps1" -Files "$PSScriptRoot\dist\MiniBrowser.exe"
"{0:N1} MB -> dist\MiniBrowser.exe" -f ((Get-Item dist\MiniBrowser.exe).Length / 1MB)
