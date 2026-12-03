#!/usr/bin/env bash
# DRGinfo consultoria & suporte — MEL023E3.2 v1.4
# Consolida exclusivamente os arquivos homologados de registro C1.
set -Eeuo pipefail
umask 077
ROOT="$HOME/projetos/drginfo-rustdesk-fork"
DL="$HOME/Downloads"
LOG="$DL/DRGinfo-MEL023E3.2-consolidacao-$(date -u +%Y%m%dT%H%M%SZ).log"
exec > >(tee "$LOG") 2>&1
trap 'rc=$?; printf "===== FIM: status %s | LOG: %s =====\n" "$rc" "$LOG"' EXIT
fail(){ printf 'ABORTADO: %s\n' "$*" >&2; exit 1; }
cd "$ROOT"
[[ $(git branch --show-current) == fix/drginfo-windows-startup-diagnostics ]] || fail 'Branch divergente'
[[ $(git rev-parse --short=9 HEAD) == 99432264d ]] || fail 'Baseline divergente'
git diff --cached --quiet || fail 'Indice Git ja possui alteracoes'
# Evidencias exatas das duas homologacoes aprovadas.
L1=DRGinfo-MEL023E3.2-v1.2-20261203T201226Z.log
L2=DRGinfo-MEL023E3.2-v1.3-20261203T201446Z.log
[[ -f "$DL/$L1" && -f "$DL/$L2" ]] || fail 'Logs de homologacao ausentes em Downloads'
grep -Fq '===== MEL023E3.2 REGISTERPK APROVADO EM LABORATORIO =====' "$DL/$L1" || fail 'Evidencia RegisterPk invalida'
grep -Fq '===== MEL023E3.2 REGISTERPEER APROVADO EM LABORATORIO =====' "$DL/$L2" || fail 'Evidencia RegisterPeer invalida'
for f in "$L1" "$L2"; do grep -Fq '===== FIM: status 0 |' "$DL/$f" || fail "Log sem sucesso: $f"; done
LIB=libs/drg-authorization
DOC=docs/MEL023E3.2-REGISTRO-HBBS.md
INV=docs/MEL023E3.2-INVENTARIO-CHANGELOG.md
SELF="$LIB/scripts/DRGinfo-MEL023E3.2-v1.4-consolidacao.sh"
files=("$LIB/Cargo.lock" "$LIB/Cargo.toml" "$LIB/src/lib.rs" "$LIB/src/registration.rs" "$LIB/examples/lab_c1.rs" "$LIB/examples/lab_c1_peer.rs" "$LIB/tests/lab_c1.py" "$LIB/tests/lab_c1_peer.py" "$LIB/scripts/DRGinfo-MEL023E3.2-v1.2-registro.sh" "$LIB/scripts/DRGinfo-MEL023E3.2-v1.3-registro.sh" "$DOC")
for f in "${files[@]}"; do [[ -f "$f" && ! -L "$f" ]] || fail "Arquivo ausente ou link: $f"; done
for f in "$INV" "$SELF" "docs/evidencias/$L1" "docs/evidencias/$L2"; do [[ ! -e "$f" && ! -L "$f" ]] || fail "Destino ja existente: $f"; done
# Nao altera arquivos funcionais, nem executa Cargo. Somente documentacao e Git.
mkdir -p docs/evidencias
cp -- "$DL/$L1" "docs/evidencias/$L1"
cp -- "$DL/$L2" "docs/evidencias/$L2"
cp -- "${BASH_SOURCE[0]}" "$SELF"
cat > "$INV" <<'MD'
# DRGinfo consultoria & suporte — MEL023E3.2

## Inventario e changelog — 03/12/2026

- v1.2: RegisterPk autenticado via UDP, Central HTTP e HBBS real de laboratorio; identidade revogada recusada sem fallback.
- v1.3: RegisterPeer autenticado no mesmo socket do RegisterPk; HBBS nao solicitou nova chave; duas concessoes emitidas.
- v1.4: consolidacao local Git, sem recompilacao ou repeticao dos testes.

## Inventario

- `libs/drg-authorization/src/registration.rs`: adaptador C1.
- `libs/drg-authorization/src/lib.rs`: exposicao do modulo.
- `libs/drg-authorization/Cargo.toml`, `Cargo.lock`: dependencias da biblioteca.
- `libs/drg-authorization/examples/lab_c1.rs`, `lab_c1_peer.rs`: exemplos de laboratorio.
- `libs/drg-authorization/tests/lab_c1.py`, `lab_c1_peer.py`: homologacao.
- `libs/drg-authorization/scripts/DRGinfo-MEL023E3.2-v1.{2,3,4}-*.sh`: scripts.
- `docs/MEL023E3.2-REGISTRO-HBBS.md`: especificacao tecnica.
- `docs/evidencias/DRGinfo-MEL023E3.2-v1.2-20261203T201226Z.log` e `DRGinfo-MEL023E3.2-v1.3-20261203T201446Z.log`: evidencias.

## Limites e recuperacao

Somente laboratorio loopback homologado. Integracao ao mediador RustDesk, armazenamento protegido Windows, provisionamento, C2 e HBBR no cliente permanecem pendentes. Sem alteracao em VPS ou producao. Reversao futura por git revert do checkpoint, apos revisar dependencias posteriores; nao usar reset --hard ou clean. Arquivos particulares nao rastreados ficam fora do commit.
MD
files+=("$INV" "$SELF" "docs/evidencias/$L1" "docs/evidencias/$L2")
git add -- "${files[@]}"
git diff --cached --stat
git commit -m 'feat: MEL023E3.2 registro autenticado HBBS C1'
printf '===== MEL023E3.2 CONSOLIDADA =====\n'
git log -1 --oneline
git status --short
