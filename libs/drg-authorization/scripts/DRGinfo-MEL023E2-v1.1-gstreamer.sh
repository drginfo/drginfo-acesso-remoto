#!/usr/bin/env bash
# DRGinfo consultoria & suporte | MEL023E2 | v1.1 | 2026-12-03
# Corrige dependencias nativas GStreamer e retoma cargo check incremental.
# Executar como usuario comum; sudo exclusivamente para APT.
set -Eeuo pipefail
umask 077
if (( EUID == 0 )); then echo 'ABORTADO: execute como usuario comum.' >&2; exit 1; fi
ROOT="$HOME/projetos/drginfo-rustdesk-fork"
cd "$ROOT"
[[ -f src/drg_authorization.rs && -f libs/hbb_common/Cargo.toml ]] || { echo 'ABORTADO: arquivos da MEL023E2 ou submodulo ausentes.' >&2; exit 1; }
[[ $(git rev-parse --short=9 HEAD) == 8a00dd145 ]] || { echo 'ABORTADO: baseline diferente.' >&2; exit 1; }
mkdir -p "$HOME/Downloads"
LOG="$HOME/Downloads/DRGinfo-MEL023E2-v1.1-$(date -u +%Y%m%dT%H%M%SZ).log"
# O pipeline externo preserva o status de falha e aguarda a gravacao do log.
run() {
    echo '===== DRGinfo MEL023E2 v1.1 ====='
    echo "UTC: $(date -u +%FT%TZ)"
    echo "LOG: $LOG"
    # Instalar somente quando o pkg-config nao localizar as interfaces necessarias.
    if ! pkg-config --exists 'gstreamer-1.0 >= 1.10' gstreamer-base-1.0 gstreamer-app-1.0 gstreamer-video-1.0; then
        sudo apt-get update
        sudo apt-get install --no-install-recommends libgstreamer1.0-dev libgstreamer-plugins-base1.0-dev
    fi
    pkg-config --modversion gstreamer-1.0 gstreamer-base-1.0 gstreamer-app-1.0 gstreamer-video-1.0
    dpkg-query -W libgstreamer1.0-dev libgstreamer-plugins-base1.0-dev || true
    echo '===== CARGO CHECK INCREMENTAL ====='
    cargo check --locked --lib
    echo '===== MEL023E2 COMPILADA ====='
    git status --short
}
# Nao usar cargo clean, atualizar lockfile ou executar Cargo como root.
run 2>&1 | tee "$LOG"
echo "LOG: $LOG"
