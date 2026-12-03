#!/usr/bin/env bash
# DRGinfo consultoria & suporte | MEL023E2 v1.6 | 03/12/2026
# Consolida o nucleo homologado como dependencia local, sem recompilar RustDesk.
set -Eeuo pipefail
umask 077
ROOT="$HOME/projetos/drginfo-rustdesk-fork"
DL="$HOME/Downloads"
CORE=libs/drg-authorization
LOG="$DL/DRGinfo-MEL023E2-v1.6-$(date -u +%Y%m%dT%H%M%SZ).log"
mkdir -p "$DL"
exec > >(tee -a "$LOG") 2>&1
trap 'rc=$?; echo "===== FIM: status $rc | LOG: $LOG ====="' EXIT
fail() { echo "ABORTADO: $*" >&2; exit 1; }
[[ $EUID != 0 ]] || fail 'Execute sem sudo'
cd "$ROOT"
[[ $(git rev-parse --short=9 HEAD) == 8a00dd145 ]] || fail 'Baseline inesperada'
[[ $(git branch --show-current) == fix/drginfo-windows-startup-diagnostics ]] || fail 'Branch inesperada'
git diff --cached --quiet || fail 'Existem alteracoes previamente staged'
git diff --quiet -- Cargo.toml Cargo.lock || fail 'Manifesto ou lock ja alterado'
cmp -s src/drg_authorization.rs "$CORE/src/lib.rs" || fail 'Fontes divergentes'
[[ -f "$CORE/Cargo.lock" && -f "$CORE/examples/lab_http.rs" && -f "$CORE/tests/lab_http.py" ]] || fail 'Nucleo ou teste ausente'
grep -qxF 'pub mod drg_authorization;' src/lib.rs || fail 'Declaracao do modulo ausente'
# Confirma evidencias existentes, sem repetir testes aprovados.
E4=DRGinfo-MEL023E2-v1.4-20261203T194934Z.log
E5=DRGinfo-MEL023E2-v1.5-20261203T195426Z.log
grep -qF '===== NUCLEO ISOLADO COMPILADO =====' "$DL/$E4" || fail 'Evidencia v1.4 ausente'
grep -qF '===== MEL023E2 INTEROPERABILIDADE APROVADA =====' "$DL/$E5" || fail 'Evidencia v1.5 ausente'
for f in "$E4" "$E5"; do grep -qF 'FIM: status 0' "$DL/$f" || fail "Evidencia sem sucesso: $f"; done
DOC=docs/MEL023E2-INVENTARIO-CHANGELOG.md
[[ ! -e "$DOC" ]] || fail 'Documento de consolidacao ja existe'
for f in docs/MEL023E2-AUTORIZACAO-CLIENTE.md docs/MEL023E2-DECISAO-MODULAR.md docs/MEL023E2-INTEROPERABILIDADE.md "$CORE/.gitignore" "$CORE/scripts/DRGinfo-MEL023E2-v1.5-interoperabilidade.sh"; do [[ -f "$f" ]] || fail "Arquivo ausente: $f"; done
# Alteracoes reversiveis: copia privada de apenas tres arquivos.
TMP=$(mktemp -d)
cp Cargo.toml Cargo.lock src/drg_authorization.rs "$TMP/"
rollback=1
trap 'rc=$?; if (( rollback )); then cp "$TMP/Cargo.toml" Cargo.toml; cp "$TMP/Cargo.lock" Cargo.lock; cp "$TMP/drg_authorization.rs" src/drg_authorization.rs; echo "Manifesto, lock e modulo restaurados"; fi; rm -rf -- "$TMP"; echo "===== FIM: status $rc | LOG: $LOG ====="' EXIT
# A crate permanece fora do workspace multimidia e e consumida via path.
grep -qxF 'exclude = ["vdi/host"]' Cargo.toml || fail 'Formato workspace inesperado'
[[ $(grep -cxF '[dependencies]' Cargo.toml) == 1 ]] || fail 'Secao dependencies inesperada'
sed -i '/^\[dependencies\]$/a drg-authorization = { path = "libs/drg-authorization" }' Cargo.toml
sed -i 's@^exclude = \["vdi/host"\]$@exclude = ["vdi/host", "libs/drg-authorization"]@' Cargo.toml
cat > src/drg_authorization.rs <<'RS'
//! DRGinfo MEL023E2: interface de compatibilidade do cliente.
//! Implementacao unica em libs/drg-authorization.
pub use ::drg_authorization::*;
RS
# Resolve o grafo sem executar build scripts nativos. O lock do cliente precisa
# registrar a nova crate; o lock independente permanece intacto.
echo '===== RESOLUCAO CARGO (SEM COMPILACAO) ====='
if ! cargo metadata --offline --format-version 1 --filter-platform x86_64-unknown-linux-gnu > "$TMP/metadata.json"; then
    echo 'Cache incompleto ou resolucao offline indisponivel; tentando resolucao normal.'
    cargo metadata --format-version 1 --filter-platform x86_64-unknown-linux-gnu > "$TMP/metadata.json"
fi
# Impedir troca/remocao de versoes/fontes ja fixadas; novas entradas sao aceitas.
lock_packages() { awk '/^\[\[package\]\]/{if(n!="")print n,v,s;n=v=s="";next} /^name = /{n=$0} /^version = /{if(n!="")v=$0} /^source = /{s=$0} END{if(n!="")print n,v,s}' "$1" | LC_ALL=C sort -u; }
lock_packages "$TMP/Cargo.lock" > "$TMP/old-packages"
lock_packages Cargo.lock > "$TMP/new-packages"
LC_ALL=C comm -23 "$TMP/old-packages" "$TMP/new-packages" > "$TMP/removed"
if [[ -s "$TMP/removed" ]]; then cat "$TMP/removed"; fail 'Lock mudou versoes/fontes anteriores; requer revisao'; fi
# A resolucao final deve ser reproduzivel com --locked e sem rede.
cargo metadata --locked --offline --format-version 1 --filter-platform x86_64-unknown-linux-gnu > "$TMP/metadata.json"
grep -q '"name":"drg-authorization"' "$TMP/metadata.json" || fail 'Crate nao localizada no grafo'
rollback=0
# Preservar scripts e evidencias explicitamente, sem incluir backups ou caches.
mkdir -p docs/evidencias "$CORE/scripts"
copy_once() { if [[ -e "$2" ]]; then cmp -s "$1" "$2" || fail "Arquivo divergente: $2"; else cp -- "$1" "$2"; fi; }
for f in "$DL"/DRGinfo-MEL023E2-v1.[1-5]-*.sh; do [[ -f "$f" ]] || continue; copy_once "$f" "$CORE/scripts/${f##*/}"; done
SELF=DRGinfo-MEL023E2-v1.6-consolidacao.sh
copy_once "$(realpath "$0")" "$CORE/scripts/$SELF"
for f in "$E4" "$E5"; do copy_once "$DL/$f" "docs/evidencias/$f"; done
cat > "$DOC" <<MD
# DRGinfo consultoria & suporte
## MEL023E2 — Inventario e changelog (03/12/2026)

- v1.1–1.3: dependencias nativas e compatibilidade WebM; build Linux integral bloqueado por VCPKG_ROOT.
- v1.4: crate independente compilada (13,95 s); evidencia: evidencias/$E4.
- v1.5: interoperabilidade HTTP Rust/Django e Ed25519 aprovada; evidencia: evidencias/$E5. Central: f7c1bf2.
- v1.6: dependencia local no manifesto principal; modulo cliente reexporta a crate; grafo Cargo resolvido com lock, sem compilacao integral.

### Inventario
- libs/drg-authorization/src/lib.rs: unica implementacao.
- libs/drg-authorization/Cargo.toml e Cargo.lock: workspace e lock independentes.
- libs/drg-authorization/examples/lab_http.rs e tests/lab_http.py: homologacao.
- libs/drg-authorization/scripts/: procedimentos Bash preservados.
- Cargo.toml, Cargo.lock, src/lib.rs e src/drg_authorization.rs: integracao estrutural.
- docs/evidencias/: logs de aprovacao v1.4/v1.5.

### Limites
Sem novos testes funcionais, build Windows, build Linux integral ou deploy.
Identidade real, desafio autenticado, integracao HBBS/HBBR e seguranca de producao continuam pendentes. O adaptador HTTP continua restrito ao laboratorio.
Rollback apos checkpoint: git revert do commit de consolidacao, mediante revisao.
MD
# Somente arquivos conhecidos; -f apenas para locks/logs eventualmente ignorados.
files=(Cargo.toml Cargo.lock src/lib.rs src/drg_authorization.rs "$CORE/.gitignore" "$CORE/Cargo.toml" "$CORE/src/lib.rs" "$CORE/examples/lab_http.rs" "$CORE/tests/lab_http.py" docs/MEL023E2-AUTORIZACAO-CLIENTE.md docs/MEL023E2-DECISAO-MODULAR.md docs/MEL023E2-INTEROPERABILIDADE.md "$DOC")
for f in "$CORE"/scripts/DRGinfo-MEL023E2-v1.[1-6]-*.sh; do [[ -f "$f" ]] && files+=("$f"); done
git add -- "${files[@]}"
git add -f -- "$CORE/Cargo.lock" "docs/evidencias/$E4" "docs/evidencias/$E5"
git diff --cached --check
git diff --cached --stat
git commit -m 'feat: MEL023E2 consolidar nucleo modular de autorizacao'
echo '===== MEL023E2 CONSOLIDADA ====='
git log -1 --oneline
git status --short
