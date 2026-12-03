param([string]$Binary,[string]$Version,[string]$Arch,[string]$OutDir)
$Version = $Version.TrimStart('v')
New-Item -ItemType Directory -Force $OutDir, staging-msi | Out-Null
Copy-Item $Binary "$OutDir\spectra-$Version-windows-$Arch.exe"
Copy-Item $Binary staging-msi\spectra.exe
Copy-Item packaging\spectra.wxs staging-msi\spectra.wxs
$env:VERSION = $Version
$wix = "${env:ProgramFiles(x86)}\WiX Toolset v3.14\bin"
& "$wix\candle.exe" -arch x64 staging-msi\spectra.wxs -out staging-msi\spectra.wixobj
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
& "$wix\light.exe" staging-msi\spectra.wixobj -out "$OutDir\spectra-$Version-windows-$Arch.msi"
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
Remove-Item "$OutDir\spectra-$Version-windows-$Arch.wixpdb" -Force -ErrorAction SilentlyContinue
Remove-Item -Recurse -Force staging-msi
