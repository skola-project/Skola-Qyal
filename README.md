# Skola Qyal

![Skola Qyal terminal demo](skola-qyal-demo.svg)

Skola Qyal is an AI-powered coding assistant written in Rust for Linux, macOS, and Windows. It runs as an interactive terminal CLI.

## Features

- Interactive terminal chat with recent conversation history
- Non-interactive single-prompt mode
- Built-in commands to read, edit, and run files and commands
- File changes always preceded by a preview and explicit confirmation
- Automatic `.bak` backup when overwriting an existing file
- No AI-suggested command is executed without authorization
- Works with Pollinations or any service exposing the OpenAI-compatible `/v1/chat/completions` API (cloud or local, e.g. Ollama)

## Requirements

- Rust and Cargo from [rustup.rs](https://rustup.rs)
- A Pollinations API key, or a service with an OpenAI-compatible chat completions endpoint

## Configuration

### Pollinations (default)

With no custom endpoint, Skola Qyal uses Pollinations at `https://gen.pollinations.ai/v1/chat/completions` and looks for the key in this order:

1. `POLLINATIONS_API_KEY`
2. `SKOLA_QYAL_API_KEY`
3. `SKOLA_CODE_API_KEY`
4. user config file (Linux: `${XDG_CONFIG_HOME:-~/.config}/skola-qyal/pollinations_api_key`)

Create a key at <https://enter.pollinations.ai/keys>. The default model is `qwen/qwen3-coder-30b-a3b-instruct`.

Set the key for the current terminal session:

- Linux/macOS: `export POLLINATIONS_API_KEY="your-key"`
- Windows PowerShell: `$env:POLLINATIONS_API_KEY="your-key"`
- Windows Command Prompt: `set POLLINATIONS_API_KEY=your-key`

### Custom endpoint

Use `SKOLA_QYAL_ENDPOINT` for another provider or a local server, `SKOLA_QYAL_MODEL` to select the model, and `SKOLA_QYAL_API_KEY` for authentication on non-Pollinations cloud endpoints. Legacy `SKOLA_CODE_*` variables remain supported.

### Local model

Start a local server exposing `/v1/chat/completions`, then configure endpoint and model. Example with Ollama:

```sh
export SKOLA_QYAL_ENDPOINT="http://localhost:11434/v1/chat/completions"
export SKOLA_QYAL_MODEL="qwen2.5-coder:7b"
cargo run --release --bin skola-qyal
```

No Pollinations key is needed in this case. Speed, context size, and practical limits depend on your hardware and installed model; cloud providers may apply usage limits or charges.

## Build and run

From the `skola-qyal` folder, run:

```sh
cargo build --release
```

Run the compiled binary:

- Linux/macOS: `./target/release/skola-qyal`
- Windows PowerShell: `./target/release/skola-qyal.exe`

You can also pass a single non-interactive prompt:

```sh
./target/release/skola-qyal "explain this error"
```

## Commands

- `/edit <file>` — ask for a file change, review the preview, then explicitly approve saving it
- `/read <file>` — print a text file (up to 1 MB)
- `/run <command>` — run a shell command after explicit confirmation
- `/ls` — list the current directory
- `/model` — show the configured model (to change it, set `SKOLA_QYAL_MODEL` and restart)
- `/help` — show the command list
- `/exit` — close Skola Qyal

## Security

Skola Qyal does not execute AI-suggested commands automatically. `/run` asks for confirmation every time, `/edit` shows the proposed content and asks before writing, creating a `.bak` copy first if the file already exists. Text files that are read or edited are limited to 1 MB. Keep API keys in environment variables or a private user config file and never commit them to the repository.

## License

GPL-3.0-only (as declared in `Cargo.toml`).

---

this README was made entirely using Skola Qyal
