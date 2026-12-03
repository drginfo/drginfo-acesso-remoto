#!/usr/bin/env bash
# DRGinfo consultoria & suporte — MEL023E3.4.4
# Checkpoint seletivo do protocolo D1; sem build, testes funcionais ou push.
set -Eeuo pipefail
umask 077
ROOT="$HOME/projetos/drginfo-rustdesk-fork"
DOWNLOADS="$HOME/Downloads"
STAMP=$(date -u +%Y%m%dT%H%M%SZ)
LOG="$DOWNLOADS/DRGinfo-MEL023E3.4.4-consolidacao-$STAMP.log"
SELF=$(realpath -- "$0")
exec > >(tee "$LOG") 2>&1
trap 'rc=$?; printf "===== FIM: status %s | LOG: %s =====\n" "$rc" "$LOG"' EXIT
fail() { printf 'ABORTADO: %s\n' "$*" >&2; exit 1; }
cd "$ROOT"
[[ $(git branch --show-current) == fix/drginfo-windows-startup-diagnostics ]] || fail 'branch divergente'
[[ $(git rev-parse --short=9 HEAD) == 9aa66f897 ]] || fail 'baseline divergente'
git diff --cached --quiet || fail 'indice Git contem alteracoes previamente preparadas'
BASE=libs/drg-authorization
files=(
 "$BASE/src/lib.rs" "$BASE/src/relay_join.rs"
 docs/MEL023E3.4.1-ADAPTADOR-D1.md
 docs/MEL023E3.4.2-INGRESSO-HBBR.md
 docs/MEL023E3.4.3-TRANSFERENCIA-HBBR.md
 "$BASE/examples/lab_d1_join.rs"
 "$BASE/tests/lab_d1_join.py" "$BASE/tests/lab_d1_transfer.py"
 "$BASE/scripts/DRGinfo-MEL023E3.4.1-v1.0-adaptador.sh"
 "$BASE/scripts/DRGinfo-MEL023E3.4.2-v1.0-ingresso.sh"
 "$BASE/scripts/DRGinfo-MEL023E3.4.3-v1.0-transferencia.sh"
)
logs=(DRGinfo-MEL023E3.4.1-20261203T203503Z.log DRGinfo-MEL023E3.4.2-v1.0-20261203T203736Z.log DRGinfo-MEL023E3.4.3-v1.0-20261203T204000Z.log)
markers=('MEL023E3.4.1 ADAPTADOR D1 APROVADO EM TESTE ISOLADO' 'MEL023E3.4.2 INGRESSO BILATERAL HBBR APROVADO EM LABORATORIO' 'MEL023E3.4.3 TRANSFERENCIA BIDIRECIONAL HBBR APROVADA EM LABORATORIO')
for f in "${files[@]}"; do [[ -f $f && ! -L $f ]] || fail "arquivo ausente ou nao regular: $f"; done
while IFS= read -r -d '' f; do [[ $f == "$BASE/src/lib.rs" ]] || fail "alteracao rastreada inesperada: $f"; done < <(git diff --name-only -z)
for i in "${!logs[@]}"; do
 f="$DOWNLOADS/${logs[$i]}"
 [[ -f $f && ! -L $f ]] || fail "evidencia ausente: $f"
 grep -Fq -- "${markers[$i]}" "$f" || fail "marcador de aprovacao ausente: $f"
 grep -Fq -- 'FIM: status 0' "$f" || fail "status de homologacao invalido: $f"
 [[ ! -e docs/evidencias/${logs[$i]} && ! -L docs/evidencias/${logs[$i]} ]] || fail "evidencia de destino ja existe: ${logs[$i]}"
done
DOC=docs/MEL023E3.4-INVENTARIO-CHANGELOG.md
SCRIPT="$BASE/scripts/DRGinfo-MEL023E3.4.4-v1.0-consolidacao.sh"
for f in "$DOC" "$SCRIPT"; do [[ ! -e $f && ! -L $f ]] || fail "destino ja existe: $f"; done
# Verificar a formatacao antes de criar qualquer artefato novo. Nao reescrever
# automaticamente codigo aprovado nem evidencias originais.
check_index() {
 if ! git add -- "$@"; then git restore --staged -- "$@" || true; fail 'git add falhou'; fi
 if ! git diff --cached --check; then git restore --staged -- "$@"; fail 'formatacao divergente; arquivos preservados'; fi
}
check_index "${files[@]}"
git restore --staged -- "${files[@]}"
printf 'OK: formatacao preventiva dos arquivos homologados\n'
mkdir -p docs/evidencias
for f in "${logs[@]}"; do install -m 0644 "$DOWNLOADS/$f" "docs/evidencias/$f"; files+=("docs/evidencias/$f"); done
install -m 0644 "$SELF" "$SCRIPT"
cat > "$DOC" <<'MD'
# DRGinfo consultoria & suporte — MEL023E3.4

## Changelog — 03/12/2026
- E3.4.1: adaptador D1, contrato binario homologado em teste unitario.
- E3.4.2: ingresso bilateral HBBR real; terceira identidade recusada, estados waiting/ready e consumo do comprovante confirmados.
- E3.4.3: transferencia TCP/TCP de 393216 bytes e WebSocket/TCP de 3072 bytes integros; reutilizacao das duas sessoes consumidas recusada apos desconexao.
- E3.4.4: consolidacao seletiva, sem alterar codigo funcional ou repetir testes.

## Inventario
MD
printf '\n' >> "$DOC"
for f in "${files[@]}" "$SCRIPT" "$DOC"; do printf -- '- `%s`\n' "$f" >> "$DOC"; done
cat >> "$DOC" <<'MD'

## Limites e pendencias
Homologacao em laboratorio loopback, com autorizacao criptografica em Rust e transporte do harness Python. Nao comprova transferencia de desktop, seguranca em producao nem integracao ao aplicativo RustDesk. Resposta autenticada PunchHole, armazenamento protegido de chaves no Windows, provisionamento definitivo, autenticacao do transporte e integracao ao cliente continuam pendentes. Sem implantacao, push ou alteracao na VPS.

## Recuperacao
Revisar o diff e reverter exclusivamente o commit desta etapa quando necessario. Nao utilizar reset --hard ou clean global. Os arquivos particulares nao rastreados permanecem intocados.
MD
files+=("$DOC" "$SCRIPT")
check_index "${files[@]}"
git diff --cached --stat
if ! git commit -m 'feat: MEL023E3.4 autorizacao bilateral HBBR D1'; then git restore --staged -- "${files[@]}"; fail 'commit falhou; arquivos preservados para revisao'; fi
printf '===== MEL023E3.4 CONSOLIDADA =====\n'
git log -1 --oneline
git status --short
