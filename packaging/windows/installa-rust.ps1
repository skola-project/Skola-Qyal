# Skola Qyal - installa Rust (rustup) su Windows 10/11
$ErrorActionPreference = "Stop"
try { [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12 } catch {}

function Test-Cargo {
    if (Get-Command cargo -ErrorAction SilentlyContinue) { return $true }
    $cargoBin = Join-Path $env:USERPROFILE ".cargo\bin"
    if (Test-Path (Join-Path $cargoBin "cargo.exe")) {
        $env:Path = "$cargoBin;$env:Path"
        return $true
    }
    return $false
}

if (Test-Cargo) {
    Write-Host ("Rust e gia installato: " + (& cargo --version)) -ForegroundColor Green
    exit 0
}

$cargoBin = Join-Path $env:USERPROFILE ".cargo\bin"
if (-not (Test-Path $cargoBin)) {
    New-Item -ItemType Directory -Force -Path $cargoBin | Out-Null
}

Write-Host "Download di rustup-init.exe da https://win.rustup.rs/x86_64 ..." -ForegroundColor Cyan
$rustup = Join-Path $env:TEMP "skola-qyal-rustup-init.exe"
try {
    Invoke-WebRequest -Uri "https://win.rustup.rs/x86_64" -OutFile $rustup -UseBasicParsing
} catch {
    Write-Host "Download non riuscito. Controlla la connessione o installa Rust da https://rustup.rs" -ForegroundColor Red
    exit 1
}

Write-Host "Installazione di Rust (toolchain stabile MSVC)..." -ForegroundColor Cyan
& $rustup -y --default-toolchain stable --profile minimal
$code = $LASTEXITCODE
Remove-Item $rustup -Force -ErrorAction SilentlyContinue
if ($code -ne 0) {
    Write-Host "Installazione di Rust non riuscita (codice $code)." -ForegroundColor Red
    exit $code
}

if (-not (Test-Cargo)) {
    Write-Host "Rust installato ma cargo non trovato. Riapri PowerShell e riprova." -ForegroundColor Yellow
    exit 1
}

Write-Host ("Rust installato: " + (& cargo --version)) -ForegroundColor Green

if (-not (Get-Command cl.exe -ErrorAction SilentlyContinue)) {
    Write-Host "Nota: se la compilazione segnala un linker mancante, installa Visual Studio Build Tools" -ForegroundColor Yellow
    Write-Host "con il carico di lavoro 'Sviluppo desktop con C++':" -ForegroundColor Yellow
    Write-Host "  https://visualstudio.microsoft.com/visual-cpp-build-tools/" -ForegroundColor Yellow
}

Write-Host "Ora esegui .\Install.ps1 (o doppio clic su install.bat) per installare Skola Qyal." -ForegroundColor Cyan
