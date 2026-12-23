$ErrorActionPreference = "Stop"

$repo = "enzoenbrrr/down-plus"
$root = Split-Path -Parent $PSScriptRoot
$confPath = Join-Path $root "src-tauri\tauri.conf.json"
$keyPath = Join-Path $env:USERPROFILE ".tauri\down-plus.key"

if (-not (Test-Path $keyPath)) {
    throw "Cle de signature introuvable : $keyPath"
}

$conf = Get-Content $confPath -Raw | ConvertFrom-Json
$version = $conf.version
if (-not $version) {
    throw "Version introuvable dans src-tauri/tauri.conf.json"
}

Write-Host "==> Compilation et signature de DOWN+ v$version..." -ForegroundColor Cyan

$env:TAURI_SIGNING_PRIVATE_KEY = (Get-Content $keyPath -Raw).Trim()
$env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD = ""

$vcvars = "C:\Program Files (x86)\Microsoft Visual Studio\18\BuildTools\VC\Auxiliary\Build\vcvars64.bat"
if (-not (Test-Path $vcvars)) {
    $vcvars = "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat"
}

Push-Location $root
try {
    cmd.exe /c "call `"$vcvars`" >nul && npx tauri build --bundles nsis -- --offline"
    if ($LASTEXITCODE -ne 0) {
        throw "Echec de tauri build (code $LASTEXITCODE)"
    }
} finally {
    Pop-Location
}

$nsisDir = Join-Path $root "src-tauri\target\release\bundle\nsis"
$setupExe = Get-ChildItem $nsisDir -Filter "*_${version}_x64-setup.exe" | Select-Object -First 1
if (-not $setupExe) {
    throw "Installeur NSIS introuvable dans $nsisDir"
}
$sigPath = "$($setupExe.FullName).sig"
if (-not (Test-Path $sigPath)) {
    throw "Signature .sig introuvable ($sigPath). Verifiez createUpdaterArtifacts dans tauri.conf.json."
}

$signature = (Get-Content $sigPath -Raw).Trim()
$uploadDir = Join-Path $root "release-upload"
New-Item -ItemType Directory -Force -Path $uploadDir | Out-Null
Get-ChildItem $uploadDir -Force | Remove-Item -Force -Recurse

# Use ASCII filename without '+' so GitHub Releases never rewrites '+' into '.' in the download URL
$cleanAssetName = "DOWN-plus_${version}_x64-setup.exe"
$uploadExePath = Join-Path $uploadDir $cleanAssetName
Copy-Item $setupExe.FullName $uploadExePath -Force

$downloadUrl = "https://github.com/$repo/releases/download/v$version/$cleanAssetName"
$pubDate = (Get-Date).ToUniversalTime().ToString("yyyy-MM-ddTHH:mm:ssZ")

$manifest = [ordered]@{
    version   = $version
    notes     = "Mise a jour DOWN+ v$version"
    pub_date  = $pubDate
    platforms = [ordered]@{
        "windows-x86_64" = [ordered]@{
            signature = $signature
            url       = $downloadUrl
        }
    }
}

$latestJsonPath = Join-Path $uploadDir "latest.json"
$jsonText = $manifest | ConvertTo-Json -Depth 5
[IO.File]::WriteAllText($latestJsonPath, $jsonText, [Text.UTF8Encoding]::new($false))

Write-Host ""
Write-Host "Release v$version prete dans : $uploadDir" -ForegroundColor Green
Write-Host "  1. $cleanAssetName"
Write-Host "  2. latest.json"
Write-Host ""
Write-Host "Pour publier sur GitHub :" -ForegroundColor Yellow
Write-Host "  - Ouvrez https://github.com/$repo/releases/new"
Write-Host "  - Tag : v$version"
Write-Host "  - Glissez-deposez les 2 fichiers de release-upload\ puis cliquez sur Publish release."
