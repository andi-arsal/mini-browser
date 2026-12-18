# Membuat Installer\Output\MiniBrowser-Setup.exe
#   1) bangun Mini Browser (cargo build --release)  2) kompres jadi payload  3) kompilasi installer (payload tertanam)
# Jalankan:  powershell -ExecutionPolicy Bypass -File Installer\build-installer.ps1 [-SkipBuild]
# -WithRuntime: sertakan WebView2 Runtime (jalankan prepare-runtime.ps1 dulu) -> MiniBrowser-Setup-Full.exe
param([switch]$SkipBuild, [switch]$WithRuntime)
$ErrorActionPreference = 'Stop'
$inst = $PSScriptRoot
$root = Split-Path -Parent $PSScriptRoot
$out  = "$inst\Output"
New-Item -ItemType Directory -Force $out | Out-Null

# Roslyn (Visual Studio Build Tools), lalu csc .NET Framework bila tidak ada
$candidates = @(
  "${env:ProgramFiles(x86)}\Microsoft Visual Studio\2022\BuildTools\MSBuild\Current\Bin\Roslyn\csc.exe",
  "${env:ProgramFiles}\Microsoft Visual Studio\2022\Community\MSBuild\Current\Bin\Roslyn\csc.exe",
  "${env:ProgramFiles(x86)}\Microsoft Visual Studio\2019\BuildTools\MSBuild\Current\Bin\Roslyn\csc.exe",
  "$env:WINDIR\Microsoft.NET\Framework64\v4.0.30319\csc.exe")
$csc = $candidates | Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $csc) { throw "csc.exe tidak ditemukan." }

if (-not $SkipBuild) {
  Write-Host "1) Membangun Mini Browser..."
  Push-Location $root
  try { & cargo build --release; if ($LASTEXITCODE -ne 0) { throw "cargo build gagal." } } finally { Pop-Location }
}
$exe = "$root\target\release\mini-browser.exe"
if (-not (Test-Path $exe)) { throw "$exe tidak ada." }

# Ditandatangani sebelum dikemas, sehingga program hasil pasang juga bertanda tangan.
& "$root\sign.ps1" -Files $exe

Write-Host "2) Mengemas payload..."
$payload = "$inst\payload.bin"
$in = [IO.File]::OpenRead($exe)
$fs = [IO.File]::Create($payload)
$z  = New-Object IO.Compression.DeflateStream($fs, [IO.Compression.CompressionLevel]::Optimal)
$in.CopyTo($z); $z.Dispose(); $fs.Dispose(); $in.Dispose()
[IO.File]::WriteAllText("$inst\payload.size", [string](Get-Item $exe).Length)
$ver = (Select-String -Path "$root\Cargo.toml" -Pattern '^version\s*=\s*"([^"]+)"' | Select-Object -First 1).Matches[0].Groups[1].Value
[IO.File]::WriteAllText("$inst\version.txt", $ver)

$extra = @()
$name = 'MiniBrowser-Setup.exe'
if ($WithRuntime) {
  $rt = "$root\runtime\WebView2Runtime"
  if (-not (Test-Path "$rt\msedgewebview2.exe")) { throw "Jalankan prepare-runtime.ps1 dulu." }
  Write-Host "2b) Mengemas WebView2 Runtime (butuh beberapa menit)..."
  $zip = "$inst\runtime.zip"
  Remove-Item $zip -Force -ErrorAction SilentlyContinue
  Add-Type -AssemblyName System.IO.Compression.FileSystem
  [IO.Compression.ZipFile]::CreateFromDirectory($rt, $zip, [IO.Compression.CompressionLevel]::Optimal, $false)
  $extra = @("/resource:$zip,runtime.zip", "/resource:$root\runtime\runtime.size,runtime.size")
  $name = 'MiniBrowser-Setup-Full.exe'
}

Write-Host "3) Mengompilasi installer..."
$dst = "$out\$name"
& $csc /nologo /codepage:65001 /target:winexe /platform:x64 /optimize+ /out:$dst `
  /win32icon:"$inst\app.ico" /win32manifest:"$inst\app.manifest" `
  /r:System.dll /r:System.Drawing.dll /r:System.Windows.Forms.dll /r:System.IO.Compression.dll `
  /resource:"$payload,payload.bin" /resource:"$inst\payload.size,payload.size" /resource:"$inst\version.txt,version.txt" `
  /resource:"$inst\splash.png,splash.png" /resource:"$inst\side.png,side.png" @extra "$inst\Setup.cs"
if ($LASTEXITCODE -ne 0) { throw "Kompilasi installer gagal." }
Remove-Item $payload, "$inst\payload.size", "$inst\version.txt" -Force
if ($WithRuntime) { Remove-Item "$inst\runtime.zip" -Force }
& "$root\sign.ps1" -Files $dst
Write-Host ("Selesai: {0}  ({1:N1} MB)" -f $dst, ((Get-Item $dst).Length / 1MB))
