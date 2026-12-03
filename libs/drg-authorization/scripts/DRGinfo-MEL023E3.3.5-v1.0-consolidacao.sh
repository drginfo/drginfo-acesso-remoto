#!/usr/bin/env bash
# DRGinfo consultoria & suporte — MEL023E3.3.5
# Consolida exclusivamente os arquivos homologados da negociacao C2.
set -Eeuo pipefail
umask 077
ROOT="$HOME/projetos/drginfo-rustdesk-fork"
DOWNLOADS="$HOME/Downloads"
STAMP=$(date -u +%Y%m%dT%H%M%SZ)
LOG="$DOWNLOADS/DRGinfo-MEL023E3.3.5-consolidacao-$STAMP.log"
SELF=$(realpath -- "$0")
exec > >(tee "$LOG") 2>&1
trap 'rc=$?; printf "===== FIM: status %s | LOG: %s =====\n" "$rc" "$LOG"' EXIT
fail() { printf 'ABORTADO: %s\n' "$*" >&2; exit 1; }
cd "$ROOT"
[[ $(git branch --show-current) == fix/drginfo-windows-startup-diagnostics ]] || fail 'branch divergente'
[[ $(git rev-parse --short=9 HEAD) == 3b42bc400 ]] || fail 'baseline divergente'
git diff --cached --quiet || fail 'indice Git contem alteracoes previamente preparadas'
BASE=libs/drg-authorization
files=(
 "$BASE/src/lib.rs" "$BASE/src/negotiation.rs"
 docs/MEL023E3.3.1-ADAPTADOR-C2.md
 docs/MEL023E3.3.2-PUNCHHOLE.md
 docs/MEL023E3.3.3-REQUESTRELAY.md
 docs/MEL023E3.3.4-RESPOSTA-C2.md
 "$BASE/examples/lab_c2_punch.rs" "$BASE/examples/lab_c2_relay.rs" "$BASE/examples/lab_c2_response.rs"
 "$BASE/tests/lab_c2_punch.py" "$BASE/tests/lab_c2_relay.py" "$BASE/tests/lab_c2_response.py"
 "$BASE/scripts/DRGinfo-MEL023E3.3.1-v1.0-adaptador.sh"
 "$BASE/scripts/DRGinfo-MEL023E3.3.2-v1.1-punchhole.sh"
 "$BASE/scripts/DRGinfo-MEL023E3.3.3-v1.0-requestrelay.sh"
 "$BASE/scripts/DRGinfo-MEL023E3.3.4-v1.0-resposta.sh"
)
logs=(DRGinfo-MEL023E3.3.1-20261203T201914Z.log DRGinfo-MEL023E3.3.2-v1.1-20261203T202427Z.log DRGinfo-MEL023E3.3.3-v1.0-20261203T202643Z.log DRGinfo-MEL023E3.3.4-v1.0-20261203T202841Z.log)
markers=('MEL023E3.3.1 ADAPTADOR C2 APROVADO EM TESTE ISOLADO' 'MEL023E3.3.2 INICIACAO PUNCHHOLE APROVADA EM LABORATORIO' 'MEL023E3.3.3 INICIACAO REQUESTRELAY APROVADA EM LABORATORIO' 'MEL023E3.3.4 RESPOSTA REQUESTRELAY APROVADA EM LABORATORIO')
for f in "${files[@]}"; do [[ -f $f && ! -L $f ]] || fail "arquivo ausente ou nao regular: $f"; done
# Nao incorporar alteracoes rastreadas alheias a esta etapa.
while IFS= read -r -d '' f; do [[ $f == "$BASE/src/lib.rs" ]] || fail "alteracao rastreada inesperada: $f"; done < <(git diff --name-only -z)
for i in "${!logs[@]}"; do
 f="$DOWNLOADS/${logs[$i]}"
 [[ -f $f && ! -L $f ]] || fail "evidencia ausente: $f"
 grep -Fq -- "${markers[$i]}" "$f" || fail "marcador de aprovacao ausente: $f"
 grep -Fq -- 'FIM: status 0' "$f" || fail "status de homologacao invalido: $f"
 [[ ! -e docs/evidencias/${logs[$i]} && ! -L docs/evidencias/${logs[$i]} ]] || fail "evidencia de destino ja existe: ${logs[$i]}"
done
DOC=docs/MEL023E3.3-INVENTARIO-CHANGELOG.md
SCRIPT="$BASE/scripts/DRGinfo-MEL023E3.3.5-v1.0-consolidacao.sh"
for f in "$DOC" "$SCRIPT"; do [[ ! -e $f && ! -L $f ]] || fail "destino ja existe: $f"; done
mkdir -p docs/evidencias
# Preserva logs originais e copia o proprio aplicador.
for f in "${logs[@]}"; do install -m 0644 "$DOWNLOADS/$f" "docs/evidencias/$f"; files+=("docs/evidencias/$f"); done
install -m 0644 "$SELF" "$SCRIPT"
cat > "$DOC" <<'MD'
# DRGinfo consultoria & suporte — MEL023E3.3

## Changelog — 03/12/2026
- E3.3.1: adaptador C2, contrato binario homologado em teste unitario.
- E3.3.2: iniciacao PunchHole homologada com HBBS e Central HTTP reais (v1.1).
- E3.3.3: iniciacao RequestRelay homologada, UUID da sessao e endereco HBBR conferidos.
- E3.3.4: resposta RequestRelay autenticada, entrega ao iniciador e comprovante HBBS Ed25519 conferidos.
- E3.3.5: consolidacao seletiva de codigo, scripts, documentos e evidencias, sem novos testes.

## Inventario
MD
printf '\n' >> "$DOC"
for f in "${files[@]}" "$SCRIPT" "$DOC"; do printf -- '- `%s`\n' "$f" >> "$DOC"; done
cat >> "$DOC" <<'MD'

## Limites e pendencias
Homologacao exclusivamente em laboratorio loopback. O transporte dos exemplos utiliza o harness Python; a autorizacao criptografica utiliza Rust. Resposta PunchHole, ingresso bilateral HBBR pelo cliente, transferencia de dados, integracao ao mediador RustDesk, armazenamento protegido de chaves e provisionamento definitivo continuam pendentes. Sem implantacao, push, compilacao integral ou alteracao na VPS.

## Recuperacao
Revisar o diff e reverter exclusivamente o commit desta etapa, quando necessario. Nao utilizar reset --hard nem clean global. Os arquivos particulares nao rastreados permanecem intocados.
MD
files+=("$DOC" "$SCRIPT")
# Indice inicialmente vazio; em falha, desfaz apenas o staging desta etapa.
if ! git add -- "${files[@]}"; then git restore --staged -- "${files[@]}" || true; fail 'git add falhou'; fi
if ! git diff --cached --check; then git restore --staged -- "${files[@]}"; fail 'git diff --check falhou; arquivos preservados para revisao'; fi
git diff --cached --stat
if ! git commit -m 'feat: MEL023E3.3 negociacao autenticada HBBS C2'; then git restore --staged -- "${files[@]}"; fail 'commit falhou; arquivos preservados para revisao'; fi
printf '===== MEL023E3.3 CONSOLIDADA =====\n'
git log -1 --oneline
git status --short
