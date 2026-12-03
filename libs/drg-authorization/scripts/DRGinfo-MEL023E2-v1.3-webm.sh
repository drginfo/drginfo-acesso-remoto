#!/usr/bin/env bash
# DRGinfo consultoria & suporte
# MEL023E2 | v1.3 | 03/12/2026
# Corrige a inclusao de cstdint durante o cargo check local.
# Executar como usuario comum. Sem APT, sudo, clean, push ou deploy.
set -euo pipefail
umask 077
if (( EUID == 0 )); then echo 'ABORTADO: execute como usuario comum.' >&2; exit 1; fi
ROOT="$HOME/projetos/drginfo-rustdesk-fork"
cd "$ROOT"
[[ -f Cargo.toml && -f Cargo.lock && -f src/drg_authorization.rs ]] || { echo 'ABORTADO: projeto MEL023E2 nao localizado.' >&2; exit 1; }
mkdir -p "$HOME/Downloads"
LOG="$HOME/Downloads/DRGinfo-MEL023E2-v1.3-$(date -u +%Y%m%dT%H%M%SZ).log"
run() {
    echo '===== DRGinfo MEL023E2 v1.3 ====='
    date -u +%FT%TZ
    git log -1 --oneline || return
    c++ --version || return
    # Acrescenta o cabecalho apenas neste processo e seus filhos.
    # Preserva flags previamente definidas, sem editar cache de terceiros.
    export CXXFLAGS="${CXXFLAGS:+$CXXFLAGS }-include cstdint"
    printf 'CXXFLAGS: %s\n' "$CXXFLAGS"
    echo '===== CARGO CHECK ====='
    cargo check --locked --lib || return
    echo '===== MEL023E2 CARGO CHECK APROVADO ====='
    git status --short || return
}
set +e
run 2>&1 | tee "$LOG"
statuses=("${PIPESTATUS[@]}")
set -e
rc=${statuses[0]}
if (( statuses[1] != 0 )); then rc=${statuses[1]}; fi
printf '===== FIM: status %s =====\nLOG: %s\n' "$rc" "$LOG" | tee -a "$LOG"
exit "$rc"
