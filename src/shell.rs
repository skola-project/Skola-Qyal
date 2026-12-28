//! Integrazione Fish/Bash per usare Skola Qyal direttamente dal terminale.

const SHELL_INIT_BASH: &str = r#"# Skola Qyal — integrazione Bash
# Attiva con: eval "$(skola-qyal shell-init bash)"
__qyal_last_cmd=""
__qyal_last_status=0

__qyal_prompt_command() {
    local __qyal_st=$?
    __qyal_last_status=$__qyal_st
    local __qyal_hist
    __qyal_hist=$(HISTTIMEFORMAT='' builtin history 1 2>/dev/null)
    if [[ $__qyal_hist =~ ^[[:space:]]*[0-9]+[[:space:]]+(.*)$ ]]; then
        __qyal_last_cmd="${BASH_REMATCH[1]}"
    else
        __qyal_last_cmd="${__qyal_hist#"${__qyal_hist%%[![:space:]]*}"}"
    fi
    return "$__qyal_st"
}

# Mantiene eventuali hook PROMPT_COMMAND già presenti.
if [[ "$(declare -p PROMPT_COMMAND 2>/dev/null)" == "declare -a"* ]]; then
    __qyal_has_hook=0
    for __qyal_hook in "${PROMPT_COMMAND[@]}"; do
        [[ "$__qyal_hook" == *"__qyal_prompt_command"* ]] && __qyal_has_hook=1
    done
    if [[ $__qyal_has_hook -eq 0 ]]; then
        PROMPT_COMMAND=(__qyal_prompt_command "${PROMPT_COMMAND[@]}")
    fi
    unset __qyal_has_hook __qyal_hook
elif [[ "${PROMPT_COMMAND:-}" != *"__qyal_prompt_command"* ]]; then
    PROMPT_COMMAND="__qyal_prompt_command${PROMPT_COMMAND:+;$PROMPT_COMMAND}"
fi

ai() {
    if [[ "${1:-}" == "-h" || "${1:-}" == "--help" ]]; then
        printf 'Uso: ai <domanda>  (oppure ? <domanda>)\n'
        printf 'Aggiunge automaticamente directory, ultimo comando, exit code e stdin via pipe.\n'
        return 0
    fi
    local __qyal_piped=""
    if [[ ! -t 0 ]]; then
        __qyal_piped=$(cat)
    fi
    local __qyal_question=""
    if [[ $# -eq 0 ]]; then
        if [[ -n "$__qyal_piped" ]]; then
            __qyal_question="Spiega questo output."
        else
            printf 'Uso: ai <domanda>  (oppure ? <domanda>)\n' >&2
            return 2
        fi
    else
        __qyal_question="$*"
    fi
    {
        printf 'Directory: %s\n' "$PWD"
        if [[ -n "${__qyal_last_cmd:-}" ]]; then
            printf 'Ultimo comando: %s\n' "$__qyal_last_cmd"
            printf 'Stato ultimo comando: %s\n' "${__qyal_last_status:-0}"
        fi
        if [[ -n "$__qyal_piped" ]]; then
            printf '\nInput/output fornito via pipe:\n%s\n' "$__qyal_piped"
        fi
    } | command skola-qyal shell-ask -- "$__qyal_question"
}

alias '?'='ai'
"#;

const SHELL_INIT_FISH: &str = r#"# Skola Qyal — integrazione Fish
# Attiva con: skola-qyal shell-init fish | source

if not set -q __qyal_last_cmd
    set -g __qyal_last_cmd ""
end
if not set -q __qyal_last_status
    set -g __qyal_last_status 0
end

function __qyal_postexec --on-event fish_postexec
    set -g __qyal_last_status $status
    set -g __qyal_last_cmd (string join ' ' -- $argv)
end

function ai --description 'Chiedi a Skola Qyal (Jyaq) dal terminale'
    if test (count $argv) -gt 0
        switch $argv[1]
            case -h --help
                printf 'Uso: ai <domanda>  (oppure ? <domanda>)\n'
                printf 'Aggiunge automaticamente directory, ultimo comando, exit code e stdin via pipe.\n'
                return 0
        end
    end
    set -l __qyal_question ""
    if test (count $argv) -eq 0
        if not isatty stdin
            set __qyal_question "Spiega questo output."
        else
            printf 'Uso: ai <domanda>  (oppure ? <domanda>)\n' >&2
            return 2
        end
    else
        set __qyal_question (string join ' ' -- $argv)
    end
    begin
        printf 'Directory: %s\n' "$PWD"
        if test -n "$__qyal_last_cmd"
            printf 'Ultimo comando: %s\n' "$__qyal_last_cmd"
            printf 'Stato ultimo comando: %s\n' "$__qyal_last_status"
        end
        if not isatty stdin
            printf '\nInput/output fornito via pipe:\n'
            cat
        end
    end | command skola-qyal shell-ask -- "$__qyal_question"
end

if status is-interactive
    abbr --add --position command -- '?' 'ai'
end
"#;

pub fn init_script(shell: &str) -> Result<&'static str, String> {
    match shell.trim().to_ascii_lowercase().as_str() {
        "bash" => Ok(SHELL_INIT_BASH),
        "fish" => Ok(SHELL_INIT_FISH),
        other => Err(format!("shell non supportata: {other} (usa bash o fish)")),
    }
}

fn trim_context(context: &str) -> String {
    const MAX_CHARS: usize = 16_000;
    let trimmed = context.trim();
    if trimmed.chars().count() <= MAX_CHARS {
        return trimmed.to_string();
    }
    let tail: String = trimmed
        .chars()
        .rev()
        .take(MAX_CHARS)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    format!("… (contesto troncato)\n{tail}")
}

pub fn build_ask_prompt(question: &str, context: &str) -> String {
    let q = question.trim();
    let context = trim_context(context);
    if context.is_empty() {
        return q.to_string();
    }
    format!(
        "[Contesto dal terminale]\n{context}\n[Fine contesto]\n\nDomanda: {q}\n\nUsa il contesto solo se è pertinente (per esempio per spiegare l'ultimo comando o un errore); se la domanda è generale rispondi normalmente in modo conciso."
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scripts_define_ai_and_question_alias() {
        let bash = init_script("BASH").unwrap();
        assert!(bash.contains("ai()"));
        assert!(bash.contains("alias '?'='ai'"));
        assert!(bash.contains("PROMPT_COMMAND"));
        assert!(bash.contains("shell-ask"));
        let fish = init_script("fish").unwrap();
        assert!(fish.contains("function ai"));
        assert!(fish.contains("not isatty stdin"));
        assert!(fish.contains("\n            cat\n"));
        assert!(fish.contains("fish_postexec"));
        assert!(fish.contains("abbr --add"));
        assert!(fish.contains("shell-ask"));
        assert!(init_script("zsh").is_err());
    }

    #[test]
    fn ask_prompt_uses_context_only_when_present() {
        assert_eq!(build_ask_prompt("  ciao  ", "  "), "ciao");
        let p = build_ask_prompt(
            "spiega l'ultimo comando",
            "Ultimo comando: false\nStato ultimo comando: 1",
        );
        assert!(p.contains("Ultimo comando: false"));
        assert!(p.contains("Stato ultimo comando: 1"));
        assert!(p.contains("Domanda: spiega l'ultimo comando"));
    }

    #[test]
    fn ask_prompt_truncates_long_context_from_the_tail() {
        let long = format!("INIZIO\n{}\nFINE-ERRORE", "x".repeat(20_000));
        let p = build_ask_prompt("perché?", &long);
        assert!(p.contains("contesto troncato"));
        assert!(p.contains("FINE-ERRORE"));
        assert!(!p.contains("INIZIO"));
    }
}
