# Menyiapkan WebView2 Runtime yang dibawa bersama aplikasi: runtime\WebView2Runtime\
# Sumber bawaan: runtime terpasang di komputer ini (Fixed Version setara). Bisa juga -Source <folder
# hasil ekstrak Microsoft.WebView2.FixedVersionRuntime.*.cab>.
# Berkas yang tidak dipakai WebView2 (pemasang Edge, bahasa yang tidak didukung) dibuang.
param([string]$Source)
$ErrorActionPreference = 'Stop'
$root = $PSScriptRoot
if (-not $Source) {
  $base = "${env:ProgramFiles(x86)}\Microsoft\EdgeWebView\Application"
  $Source = Get-ChildItem $base -Directory | Where-Object { $_.Name -match '^\d+\.\d+\.\d+\.\d+$' } |
    Sort-Object { [version]$_.Name } -Descending | Select-Object -First 1 -ExpandProperty FullName
}
if (-not $Source -or -not (Test-Path "$Source\msedgewebview2.exe")) { throw "WebView2 Runtime tidak ditemukan di '$Source'." }
$target = "$root\runtime\WebView2Runtime"
if (Test-Path $target) { Remove-Item $target -Recurse -Force }
New-Item -ItemType Directory -Force $target | Out-Null
Write-Host "Menyalin dari $Source ..."
robocopy $Source $target /E /NFL /NDL /NJH /NJS /NP /XD Installer /XF *.log | Out-Null
if ($LASTEXITCODE -ge 8) { throw "robocopy gagal ($LASTEXITCODE)." }
$keep = 'en-US','id','ms','fil','vi','th','ta','zh-CN'
Get-ChildItem "$target\Locales" -Filter *.pak | Where-Object { $keep -notcontains $_.BaseName } | Remove-Item -Force
$size = (Get-ChildItem $target -Recurse -File | Measure-Object Length -Sum).Sum
[IO.File]::WriteAllText("$root\runtime\runtime.size", [string]$size)
Write-Host ("Siap: {0}  ({1:N0} MB)" -f $target, ($size / 1MB))
