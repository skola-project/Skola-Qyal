SKOLA QYAL — macOS (sorgente + installer)
=========================================

Questo pacchetto contiene il codice sorgente completo e richiede Rust
per compilare Skola Qyal sul tuo Mac.

CONTENUTO
---------
- Cargo.toml, Cargo.lock, src/   codice sorgente
- install.command                compila la release e installa skola-qyal
- installa-rust.command          installa Rust con rustup (se manca)
- README.txt                     questo file
- README.md                      documentazione completa
- LICENSE

INSTALLAZIONE RAPIDA
--------------------
1. Apri Terminale nella cartella skola-qyal-macos.
2. Rendi eseguibili gli script:
     chmod +x installa-rust.command install.command
3. Installa Rust (se non è già installato):
     ./installa-rust.command
4. Compila e installa Skola Qyal:
     ./install.command
5. Verifica:
     skola-qyal doctor
   Poi avvia:
     skola-qyal

GUIDA PER INSTALLARE RUST MANUALMENTE
------------------------------------
1. Installa gli Xcode Command Line Tools (servono per il linker):
     xcode-select --install
2. Installa Rust con rustup:
     curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
   (documentazione ufficiale: https://rustup.rs)
3. Carica Rust nella sessione corrente:
     source "$HOME/.cargo/env"
4. Verifica:
     cargo --version
   Dovrebbe apparire una versione stabile, ad esempio cargo 1.x.
5. Torna al punto 4 di "INSTALLAZIONE RAPIDA" ed esegui ./install.command.

NOTE
----
- Se cargo non viene trovato dopo l'installazione, chiudi e riapri Terminale
  oppure esegui: source "$HOME/.cargo/env"
- La compilazione avviene in locale; serve una connessione a Internet la prima
  volta per scaricare i crate Rust. Il binario viene creato in
  target/release/skola-qyal e copiato in ~/.local/bin/skola-qyal.
- ffmpeg è opzionale: serve solo per montare i video.
- Per cambiare la cartella di installazione:
     SKOLA_QYAL_PREFIX=/tuo/path ./install.command
