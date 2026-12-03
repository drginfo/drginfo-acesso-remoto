#!/usr/bin/env bash
# DRGinfo consultoria & suporte | MEL023E2 | v1.2 | 2026-12-03
# Prepara dependencias nativas usuais do cliente Linux e retoma cargo check.
# Usuario comum; sudo exclusivamente para APT. Nao altera codigo ou lockfile.
set -Eeuo pipefail
umask 077
(( EUID != 0 )) || { echo 'ABORTADO: execute como usuario comum.' >&2; exit 1; }
ROOT="$HOME/projetos/drginfo-rustdesk-fork"
cd "$ROOT"
[[ -f src/drg_authorization.rs && -f libs/hbb_common/Cargo.toml ]] || { echo 'ABORTADO: modulo ou submodulo ausente.' >&2; exit 1; }
[[ $(git rev-parse --short=9 HEAD) == 8a00dd145 ]] || { echo 'ABORTADO: baseline diferente.' >&2; exit 1; }
mkdir -p "$HOME/Downloads"
LOG="$HOME/Downloads/DRGinfo-MEL023E2-v1.2-$(date -u +%Y%m%dT%H%M%SZ).log"
exec > >(tee "$LOG") 2>&1
trap 'rc=$?; echo "===== FIM: status $rc ====="; echo "LOG: $LOG"' EXIT
# Pacotes de desenvolvimento, nao apenas bibliotecas de runtime.
# GTK/GStreamer, audio, X11/Wayland, codecs, USB e ferramentas de build.
packages=(build-essential pkg-config cmake clang libclang-dev nasm
 libgtk-3-dev libgstreamer1.0-dev libgstreamer-plugins-base1.0-dev
 libglib2.0-dev libdbus-1-dev libpulse-dev libasound2-dev
 libx11-dev libxext-dev libxfixes-dev libxi-dev libxtst-dev libxrandr-dev
 libxcb1-dev libxcb-randr0-dev libxcb-shape0-dev libxcb-xfixes0-dev
 libwayland-dev libxkbcommon-dev libxkbcommon-x11-dev libdrm-dev libgbm-dev
 libegl1-mesa-dev libgl-dev libssl-dev libudev-dev libv4l-dev
 libvpx-dev libopus-dev libyuv-dev libfuse3-dev libpam0g-dev
 libayatana-appindicator3-dev)
echo '===== DRGinfo MEL023E2 v1.2 ====='
echo "UTC: $(date -u +%FT%TZ)"
echo "LOG: $LOG"
# Selecionar somente pacotes ainda nao instalados.
missing=()
for p in "${packages[@]}"; do
    if [[ $(dpkg-query -W -f='${db:Status-Status}' "$p" 2>/dev/null || true) != installed ]]; then
        missing+=("$p")
    fi
done
if ((${#missing[@]})); then
    sudo apt-get update
    available=()
    for p in "${missing[@]}"; do
        if apt-cache show "$p" >/dev/null 2>&1; then available+=("$p"); else echo "AVISO: pacote indisponivel: $p"; fi
    done
    if ((${#available[@]})); then
        # APT apresenta a transacao para aprovacao. Nao executar upgrade geral.
        sudo apt-get install --no-install-recommends --no-remove "${available[@]}"
    fi
fi
echo '===== INVENTARIO DE DEPENDENCIAS ====='
for p in "${packages[@]}"; do
    dpkg-query -W -f='${Package} ${Version} ${db:Status-Status}\n' "$p" 2>/dev/null || true
done
# Confirmar apenas as interfaces que bloquearam a compilacao.
pkg-config --exists 'gdk-3.0 >= 3.22' 'gstreamer-1.0 >= 1.10' gstreamer-base-1.0 gstreamer-app-1.0 gstreamer-video-1.0
pkg-config --modversion gdk-3.0 gstreamer-1.0 gstreamer-base-1.0 gstreamer-app-1.0 gstreamer-video-1.0
echo '===== CARGO CHECK INCREMENTAL ====='
cargo check --locked --lib
echo '===== MEL023E2 COMPILADA ====='
git status --short
