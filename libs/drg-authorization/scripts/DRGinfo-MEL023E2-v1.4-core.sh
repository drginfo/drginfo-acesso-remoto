#!/usr/bin/env bash
# DRGinfo consultoria & suporte | MEL023E2 v1.4 | 03/12/2026
# Extrai o modulo para crate independente, sem duplicar a implementacao.
set -Eeuo pipefail
umask 077
ROOT="$HOME/projetos/drginfo-rustdesk-fork"
cd "$ROOT"
LOG="$HOME/Downloads/DRGinfo-MEL023E2-v1.4-$(date -u +%Y%m%dT%H%M%SZ).log"
mkdir -p "$HOME/Downloads"
exec > >(tee -a "$LOG") 2>&1
trap 'rc=$?; echo "===== FIM: status $rc | LOG: $LOG ====="' EXIT
[[ $EUID != 0 ]] || { echo 'Execute sem sudo'; exit 1; }
[[ $(git rev-parse --short=9 HEAD) == 8a00dd145 ]] || { echo 'Baseline inesperada'; exit 1; }
CORE=libs/drg-authorization
DOC=docs/MEL023E2-DECISAO-MODULAR.md
[[ -f src/drg_authorization.rs ]] || { echo 'Modulo original ausente'; exit 1; }
# A crate possui workspace proprio para nao resolver dependencias de captura.
if [[ ! -e "$CORE" && ! -e "$DOC" ]]; then
  mkdir -p "$CORE/src" docs
  cp src/drg_authorization.rs "$CORE/src/lib.rs"
  cat > "$CORE/Cargo.toml" <<'TOML'
[package]
name = "drg-authorization"
version = "0.1.0"
edition = "2021"
publish = false

[workspace]

[dependencies]
serde = { version = "1", features = ["derive"] }
serde_json = "1"
sha2 = "0.10"
uuid = "1"
hex = "0.4"
reqwest = { version = "0.12", default-features = false, features = ["json", "rustls-tls"] }
TOML
  # Preserva os arquivos originais ate a compilacao isolada ser aprovada.
  cat > "$CORE/.gitignore" <<'TXT'
/target/
TXT
  cat > "$DOC" <<'MD'
# DRGinfo consultoria & suporte
## MEL023E2 - Decisao modular (03/12/2026)

Nucleo de autorizacao em crate Rust independente, sem dependencias de captura,
GTK, GStreamer ou VCPKG. A integracao definitiva utilizara dependencia local
por caminho, sem duplicacao de implementacao. Ate a validacao inicial, o modulo
original e preservado como mecanismo de recuperacao.

Pendencias: interoperabilidade binaria e criptografica com a Central e HBBS/HBBR,
provisionamento de identidade, integracao ao cliente e compilacao Windows.
Compilacao Linux integral bloqueada por VCPKG_ROOT em scrap; compatibilidade
WebM requer tratamento reproduzivel. Nenhuma alteracao em producao.

Rollback antes da integracao: remover somente a nova crate e este documento.
MD
elif [[ ! -f "$CORE/Cargo.toml" || ! -f "$CORE/src/lib.rs" || ! -f "$DOC" ]]; then
  echo 'Estado parcial inesperado; preservando arquivos'; exit 1
fi
cmp -s src/drg_authorization.rs "$CORE/src/lib.rs" || { echo 'Fontes divergentes; abortado'; exit 1; }
# Usar o lock existente como ponto de partida sem modificar o lock do cliente.
if [[ ! -f "$CORE/Cargo.lock" ]]; then cp Cargo.lock "$CORE/Cargo.lock"; fi
# Verifica o codigo existente, sem compilar o workspace multimidia.
cargo check --manifest-path "$CORE/Cargo.toml"
cargo check --locked --manifest-path "$CORE/Cargo.toml"
echo '===== NUCLEO ISOLADO COMPILADO ====='
echo 'Integracao definitiva e interoperabilidade ainda pendentes.'
git status --short
