SKOLA QYAL — Windows 10/11 (sorgente + installer)
==================================================

Questo pacchetto contiene il codice sorgente completo e richiede Rust
per compilare Skola Qyal sul tuo PC Windows.

CONTENUTO
---------
- Cargo.toml, Cargo.lock, src\   codice sorgente
- Install.ps1                    compila la release e installa skola-qyal.exe
- install.bat                    avvia Install.ps1 con doppio clic
- installa-rust.ps1              scarica e installa Rust con rustup (se manca)
- installa-rust.bat              avvia installa-rust.ps1 con doppio clic
- README.txt                     questo file
- README.md                      documentazione completa
- LICENSE

INSTALLAZIONE RAPIDA
--------------------
1. Installa Rust (se non è già installato), in uno di questi modi:
   a) doppio clic su installa-rust.bat
   b) PowerShell nella cartella skola-qyal-windows:
        powershell -ExecutionPolicy Bypass -File .\installa-rust.ps1
   c) manualmente da https://rustup.rs (vedi sotto)
2. Esegui l'installer di Skola Qyal:
   doppio clic su install.bat, oppure in PowerShell:
        powershell -ExecutionPolicy Bypass -File .\Install.ps1
3. Riapri il terminale e verifica:
        skola-qyal doctor
   Poi avvia:
        skola-qyal

GUIDA PER INSTALLARE RUST MANUALMENTE
-------------------------------------
1. Scarica e installa Rust da https://rustup.rs
   In alternativa, in PowerShell:
        winget install Rustlang.Rustup
   oppure scarica rustup-init.exe da https://win.rustup.rs/x86_64
   e scegli la toolchain stabile MSVC (x86_64-pc-windows-msvc).
2. Il compilatore Rust su Windows richiede il linker MSVC: se non hai già
   Visual Studio, installa "Visual Studio Build Tools" con il carico di lavoro
   "Sviluppo desktop con C++" (C++ Build Tools):
        https://visualstudio.microsoft.com/visual-cpp-build-tools/
   In alternativa puoi usare il comando:
        winget install Microsoft.VisualStudio.2022.BuildTools --override "--wait --passive --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended"
3. Chiudi e riapri PowerShell, poi verifica:
        cargo --version
   Dovrebbe apparire una versione stabile, ad esempio cargo 1.x.
4. Torna al punto 2 di "INSTALLAZIONE RAPIDA" ed esegui .\Install.ps1.

NOTE
----
- Se cargo non viene trovato dopo l'installazione, chiudi e riapri PowerShell
  oppure esegui temporaneamente:
        $env:Path = "$env:USERPROFILE\.cargo\bin;$env:Path"
- La compilazione avviene in locale; serve una connessione a Internet la prima
  volta per scaricare i crate Rust. Il binario viene creato in
  target\release\skola-qyal.exe e copiato in %LOCALAPPDATA%\SkolaQyal\bin.
- git e ffmpeg sono opzionali: abilitano /git e il montaggio dei video.
