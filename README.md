# Skola Qyal

**Skola Qyal** è l'agente di coding da terminale di Skola, scritto in **Rust**: porta sul tuo computer tutto il mondo di [Skola ChatBot](https://chatbot.skola-app.org) — chat, ricerca web, memoria, allegati, immagini, video, musica, voce — e aggiunge strumenti concreti per lavorare sul codice. **Jyaq** instrada ogni richiesta verso il modello giusto e **Kimih**, il gatto pixel, pensa e scrive insieme a te.

- Versione: `1.0.0`
- Licenza: GNU GPL v3 (`GPL-3.0-only`)
- Sito e download: <https://chatbot.skola-app.org/install.html>

## Caratteristiche

- **Jyaq fusion router**: sceglie automaticamente il modello e il livello di ragionamento (`low` / `medium` / `high`) in base alla richiesta, con fallback tra più backend.
- **Kimih**: mascotte pixel-art animata (36×20) disegnata con mezzi blocchi; cambia stato in sincrono con Jyaq (`Idle`, `Thinking`, `Writing`, `Working`, `Happy`, `Error`).
- **TUI completa** (ratatui + crossterm): cronologia, autocompletamento dei comandi, popup di approvazione, temi scuro/chiaro, scorrimento; più modalità `--plain` e prompt singolo.
- **Tab multitasking**: fino a 5 tab indipendenti (chat, modello e modalità propri) che lavorano in parallelo; con 2 tab si apre il layout **double-tab** affiancato e il tiling si estende fino a 5 pannelli (`Ctrl+T`, `Ctrl+X`, `Alt+1…5`/`Alt+←/→`, `Ctrl+←/→`, `Ctrl+PgUp/PgDn`, `Ctrl+G`, `/tab` o clic del mouse).
- **Controllo completo con il mouse**: clic sulle tab e sui pannelli per cambiarli, pulsanti **+ Nuova / ▦ Tiling / × Chiudi**, voci di autocompletamento cliccabili, cursore posizionabile nell'input, pulsanti **Sì / No / Sempre** nella modale di approvazione e rotellina che scorre il pannello sotto il puntatore.
- **Integrazione Fish/Bash**: `skola-qyal shell-init fish` o `bash` aggiunge i comandi `ai <domanda>` e `? <domanda>` direttamente nel terminale, con directory corrente, ultimo comando/exit code e input via pipe come contesto.
- **Tool per il workspace**: `read_file`, `write_file`, `edit_file`, `list_dir`, `search_code`, `find_files`, `run_command`, `git`, `fetch_url`, `web_search`, confinati nella cartella di lavoro con backup automatici prima delle modifiche e approvazione esplicita.
- **Tutta la chat del sito**: chat salvate, temporanee e fissate, memoria persistente, allegati, esportazione trascritti, lingua automatica, istruzioni personalizzate e ricerca web.
- **Media e modalità**: `/image`, `/video` (frame + ffmpeg, con fallback slideshow HTML), `/music` (WAV sintetizzato in Rust), `/tts` (voce) e modalità sticky con `/mode`; `/mode codice` limita Jyaq ai modelli CODE/advanced, `/mode avanzati` solo ai modelli frontier.
- **Endpoint personale**: qualsiasi endpoint OpenAI-compatibile (Ollama, LM Studio, vLLM…) con `--endpoint` o `/endpoint`, senza chiavi hardcoded.

## Installazione

### Linux (binario già compilato, x86_64)

```bash
unzip skola-qyal-linux.zip
cd skola-qyal-linux
./install.sh
skola-qyal doctor
```

`install.sh` copia l'eseguibile in `~/.local/bin` (personalizzabile con `SKOLA_QYAL_PREFIX`). Il binario non richiede dipendenze esterne; `ffmpeg` è opzionale e serve solo per montare i video.

### Windows 10/11 (sorgente + installer)

Il pacchetto per Windows contiene il codice sorgente completo, `Install.ps1`, `README.txt` con la guida e `installa-rust.ps1` / `installa-rust.bat`: l'installer compila il binario in locale.

1. Se Rust non è già presente, esegui `installa-rust.bat` (oppure `powershell -ExecutionPolicy Bypass -File .\installa-rust.ps1`) oppure installa [Rust](https://rustup.rs) (toolchain stabile MSVC); la guida completa è in `README.txt`.
2. Estrai lo zip, apri PowerShell nella cartella `skola-qyal-windows` ed esegui:

```powershell
powershell -ExecutionPolicy Bypass -File .\Install.ps1
```

Lo script compila la release, copia `skola-qyal.exe` in `%LOCALAPPDATA%\SkolaQyal\bin` e aggiunge la cartella al `PATH` utente. Riapri il terminale e lancia `skola-qyal doctor`.

### macOS (sorgente + installer)

Il pacchetto per macOS contiene il codice sorgente completo, `install.command`, `README.txt` con la guida e `installa-rust.command`.

```bash
unzip skola-qyal-macos.zip
cd skola-qyal-macos
chmod +x installa-rust.command install.command
./installa-rust.command   # solo se Rust non è già installato
./install.command
skola-qyal doctor
```

Servono Xcode Command Line Tools (`xcode-select --install`) e [Rust](https://rustup.rs) (oppure installali con `./installa-rust.command`). Lo script compila la release e installa il binario in `~/.local/bin`.

### Da sorgente (tutte le piattaforme)

```bash
cargo build --release
./target/release/skola-qyal doctor
```

Requisiti: Rust stabile (edizione 2021, Cargo). I test si eseguono con `cargo test --release`.

## Configurazione

Skola Qyal funziona senza configurazione (backend gratuito Pollinations con limiti) e sfrutta chiavi opzionali se presenti nell'ambiente:

| Variabile | Uso |
| --- | --- |
| `GEMINI_API_KEY` / `GEMINI_API_KEYS` | Chiavi Google Gemini (separate da virgola) |
| `POLLINATIONS_API_KEY` (o `SKOLA_QYAL_API_KEY`) | Chiave segreta Pollinations (`sk_…`, non `pk_…`) |
| `SKOLA_QYAL_ENDPOINT` | Endpoint OpenAI-compatibile personale |
| `SKOLA_QYAL_MODEL` | Modello da usare con l'endpoint personale |
| `SKOLA_QYAL_HOME` | Cartella dati alternativa |
| `SKOLA_QYAL_TIMEOUT` | Timeout HTTP in secondi |

Nella chat puoi anche usare `/key`, `/endpoint`, `/model`, `/config` e `/doctor`. **Non inserire mai chiavi nei file del progetto o in chiaro nei commit.**

Dati locali:

- Linux: `~/.local/share/skola-qyal` (`$XDG_DATA_HOME/skola-qyal`)
- macOS: `~/Library/Application Support/skola-qyal`
- Windows: `%APPDATA%\skola-qyal`

Contengono `config.json`, `chats.json`, `memory.json`, `output/`, `backups/` e la cronologia della TUI.

## Uso

```bash
skola-qyal                              # TUI a schermo intero
skola-qyal --plain                      # REPL classica a righe
skola-qyal "spiega questo progetto"     # prompt singolo
skola-qyal -p - < richiesta.txt         # prompt da stdin
skola-qyal --agent -y "aggiungi i test" # tool attivi con approvazione automatica
skola-qyal --search "novità Rust 2026" --json
skola-qyal --image "un gatto astronauta"
skola-qyal --music "melodia allegra per studiare"
skola-qyal --video "onda al tramonto"
skola-qyal --tts "Ciao, sono Skola Qyal"
skola-qyal doctor                       # diagnostica completa
```

Opzioni principali: `-p/--prompt`, `--plain`, `--agent/--no-agent`, `-y/--yes`, `--model`, `--endpoint`, `-C/--workspace`, `--lang`, `--no-mascot`, `--search`, `--image`, `--video`, `--music`, `--tts`, `--json`, `-h/--help`, `-V/--version`.

### Comandi nella chat

`/help` `/new` `/temp` `/chats` `/open` `/del` `/export` `/rename` `/pin` `/model` `/models` `/think` `/search` `/image` `/video` `/music` `/tts` `/mode` `/attach` `/attachments` `/memory` `/files` `/media` `/lang` `/system` `/theme` `/mascot` `/tools` `/agent` `/approvals` `/read` `/write` `/edit` `/ls` `/tree` `/grep` `/find` `/run` `/git` `/code` `/key` `/endpoint` `/config` `/doctor` `/clear` `/tab` `/quit`

`/mode` accetta `testo`, `codice`, `avanzati`, `immagine`, `video`, `musica` o `tts`. In `codice` e `avanzati`, `/models` e `/model` accettano solo i modelli ammessi dalla modalità; `/mode testo` ripristina tutti i modelli Jyaq.

`/tab` accetta `new`, `close`, `next`, `prev`, `<n>`, `tile [on|off]` e `single` (senza argomento mostra l'elenco delle tab). Nella barra in alto ogni tab è cliccabile, con i pulsanti **+ Nuova**, **▦ Tiling** e **× Chiudi** a destra.

### Integrazione Fish / Bash

Puoi usare l'AI di Qyal direttamente dal tuo terminale, senza aprire la TUI, con i comandi `ai` e `?`:

```fish
# Fish: aggiungi al file ~/.config/fish/config.fish
skola-qyal shell-init fish | source
```

```bash
# Bash: aggiungi al file ~/.bashrc
eval "$(skola-qyal shell-init bash)"
```

Dopo aver riaperto il terminale (o ricaricato la configurazione):

```fish
? come si usa tar?
ai spiega l'ultimo comando
un comando | ai perche questo errore?
echo "output" | ai riassumi
```

`ai` aggiunge automaticamente il contesto della shell — directory corrente, ultimo comando eseguito con il suo exit code e l'eventuale input/output passato via pipe — e interroga Qyal in modalità one-shot senza tool, in modo rapido e sicuro. `?` è un'abbreviazione/alias di `ai`. Per il terminale completo, i tool e le tab resta disponibile `skola-qyal` (TUI) o `skola-qyal --plain`.

### Scorciatoie TUI

| Tasto | Azione |
| --- | --- |
| `Invio` | Invia il messaggio o esegue il comando |
| `Esc` | Annulla il turno in corso / pulisce l'input |
| `Ctrl+C` | Annulla il turno; a terminale fermo chiude l'app |
| `Tab` / `↑` `↓` | Completa o scorri i comandi nella barra `/` |
| `↑` / `↓` | Cronologia input (fuori dall'autocompletamento) |
| `PgUp` / `PgDn` / rotellina | Scorrono la conversazione (la rotellina non sposta i comandi) |
| `Ctrl+A/E/U/K/W` | Inizio/fine riga, taglia, cancella parola |
| `Ctrl+T` / `Ctrl+X` | Nuova tab / chiude la tab attiva (fino a 5 tab) |
| `Alt+1…5` / `Alt+←/→` | Cambia tab attiva |
| `Ctrl+←/→` / `Ctrl+PgUp/PgDn` / `Ctrl+N`/`Ctrl+P` | Cambiano tab anche se il terminale non invia Alt+numero/frecce |
| `Ctrl+G` | Attiva/disattiva il layout tiled (double-tab con 2 tab) |
| Mouse | Clic su tab, pannelli, pulsanti + / Tiling / ×, suggerimenti, input e Sì/No/Sempre; rotellina sul pannello interessato |

Durante una richiesta di approvazione: `s` Sì · `n` No · `a` Sempre per la sessione · `Esc` No, oppure clic sui pulsanti **Sì / No / Sempre**.

### Sicurezza dei tool

Gli strumenti operano solo dentro il workspace (`-C/--workspace`, predefinito la cartella corrente); i tentativi di uscire dal workspace vengono bloccati. Ogni scrittura, modifica o comando viene mostrato in anteprima e richiede approvazione secondo `/approvals` (`ask`, `auto`, `readonly`). Prima di modificare un file esistente viene creato un backup in `backups/`. Per script e CI usa `-y` con consapevolezza.

## Media

- `/image`: immagine JPEG/PNG/WebP salvata in `output/`.
- `/video`: frame generati, montati in MP4 con `ffmpeg` se disponibile, altrimenti slideshow HTML.
- `/music`: composizione WAV sintetizzata in Rust (nessun servizio esterno).
- `/tts`: sintesi vocale in MP3.
- I file generati dal modello (`file` block) vengono salvati in `output/` e scaricabili dalla chat.

## Struttura del progetto

```
src/
  main.rs      entry point
  lib.rs       moduli e VERSION
  app.rs       CLI, una tantum, doctor, helper
  tui.rs       TUI ratatui: stato, eventi, turni
  plain.rs     REPL --plain
  commands.rs  Session e comandi slash
  agent.rs     loop agente, streaming, media task
  ui.rs        rendering TUI, markdown, temi, modale approvazioni
  kimih.rs     gatto pixel-art e stati
  jyaq.rs      routing Jyaq, candidati, prompt di sistema
  net.rs       backend HTTP (Gemini, Pollinations, endpoint custom, ricerca)
  tools.rs     tool del workspace, sandbox, approvazioni, backup
  media.rs     WAV, video, PDF, DOCX, ADXE, TTS
  store.rs     persistenza config/chat/memoria, titoli, tag
  screen.rs    raw mode, schermo alternativo, bracketed paste, ripristino
```

## Licenza

GNU General Public License v3.0 — vedi [`LICENSE`](../LICENSE).
