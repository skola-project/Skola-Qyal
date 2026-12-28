# Skola Qyal - installer per Windows 10/11 (compila il sorgente incluso con Rust)
$ErrorActionPreference = "Stop"

Set-Location -Path $PSScriptRoot

$cargoBin = Join-Path $env:USERPROFILE ".cargo\bin"
if (-not (Get-Command cargo -ErrorAction SilentlyContinue) -and (Test-Path (Join-Path $cargoBin "cargo.exe"))) {
    $env:Path = "$cargoBin;$env:Path"
}
if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
    Write-Host "Rust/Cargo non trovato." -ForegroundColor Yellow
    Write-Host "Esegui prima .\installa-rust.ps1 (o doppio clic su installa-rust.bat) e leggi README.txt."
    Write-Host "In alternativa installa Rust da https://rustup.rs (toolchain stabile MSVC), riapri PowerShell e riprova:"
    Write-Host "  powershell -ExecutionPolicy Bypass -File .\Install.ps1"
    exit 1
}

Write-Host "Compilazione di Skola Qyal (release)..." -ForegroundColor Cyan
cargo build --release --locked
if ($LASTEXITCODE -ne 0) {
    cargo build --release
}

$bin = Join-Path $PSScriptRoot "target\release\skola-qyal.exe"
if (-not (Test-Path $bin)) {
    Write-Host "Compilazione non riuscita: skola-qyal.exe non trovato." -ForegroundColor Red
    exit 1
}

$dest = Join-Path $env:LOCALAPPDATA "SkolaQyal\bin"
New-Item -ItemType Directory -Force -Path $dest | Out-Null
$target = Join-Path $dest "skola-qyal.exe"
Copy-Item $bin $target -Force

$userPath = [Environment]::GetEnvironmentVariable("Path", "User")
if ($null -eq $userPath) { $userPath = "" }
if ($userPath -notlike "*$dest*") {
    $newPath = if ($userPath.TrimEnd(';').Length -gt 0) { $userPath.TrimEnd(';') + ";" + $dest } else { $dest }
    [Environment]::SetEnvironmentVariable("Path", $newPath, "User")
    Write-Host "Aggiunto $dest al PATH utente." -ForegroundColor Green
}

Write-Host "Skola Qyal installato in $target" -ForegroundColor Green
Write-Host "Riapri il terminale ed esegui: skola-qyal doctor"
Write-Host "Per iniziare: skola-qyal"
