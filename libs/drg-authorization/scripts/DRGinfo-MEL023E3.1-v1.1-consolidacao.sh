#!/usr/bin/env bash
# DRGinfo consultoria & suporte | MEL023E3.1 | v1.1 | 03/12/2026
# Consolida exclusivamente a identidade Ed25519 ja homologada.
set -euo pipefail
umask 077
[[ $EUID -ne 0 ]] || { echo 'Execute sem sudo.'; exit 1; }
ROOT="$HOME/projetos/drginfo-rustdesk-fork"
cd "$ROOT"
LOG="$HOME/Downloads/DRGinfo-MEL023E3.1-consolidacao-$(date -u +%Y%m%dT%H%M%SZ).log"
# Registrar inclusive falhas, preservando o status do comando.
main() (
 set -euo pipefail
 trap 'rc=$?; echo "===== FIM: status $rc | LOG: $LOG ====="' EXIT
 [[ $(git rev-parse --short=9 HEAD) == b40346a80 ]]
 [[ $(git branch --show-current) == fix/drginfo-windows-startup-diagnostics ]]
 git diff --cached --quiet || { echo 'ABORTADO: index Git ja contem alteracoes.'; exit 1; }
 evidence=DRGinfo-MEL023E3.1-20261203T200222Z.log
 source_log="$HOME/Downloads/$evidence"
 grep -q 'test result: ok. 1 passed; 0 failed' "$source_log"
 grep -q 'FIM: status 0' "$source_log"
 files=(Cargo.lock libs/drg-authorization/Cargo.toml libs/drg-authorization/src/lib.rs libs/drg-authorization/src/identity.rs docs/MEL023E3.1-IDENTIDADE.md libs/drg-authorization/scripts/DRGinfo-MEL023E3.1-v1.0-identidade.sh)
 for f in "${files[@]}"; do [[ -f "$f" ]]; done
 # Nao sobrescrever evidencias ou scripts diferentes.
 mkdir -p docs/evidencias libs/drg-authorization/scripts
 copy_once() { if [[ -e "$2" ]]; then cmp -s "$1" "$2"; else cp -- "$1" "$2"; fi; }
 copy_once "$source_log" "docs/evidencias/$evidence"
 self_dest=libs/drg-authorization/scripts/DRGinfo-MEL023E3.1-v1.1-consolidacao.sh
 copy_once "$SELF" "$self_dest"
 doc=docs/MEL023E3.1-IDENTIDADE.md
 if ! grep -q '^### Consolidacao da homologacao E3.1$' "$doc"; then
 cat >> "$doc" <<EOF

### Consolidacao da homologacao E3.1

- Data: 03/12/2026.
- Teste: identity::tests::identity_roundtrip_and_rejection (1 aprovado, 0 falhas).
- Evidencia: evidencias/$evidence.
- Scripts: libs/drg-authorization/scripts/DRGinfo-MEL023E3.1-v1.{0,1}-*.sh.
- Baseline: b40346a80.
- Pendente: armazenamento protegido Windows, provisionamento e integracao HBBS/HBBR.
- Nenhuma implantacao em producao; compilacao integral nao validada.
- Recuperacao: reverter o commit desta etapa com git revert, apos revisar dependencias posteriores.
EOF
 fi
 # Se o lockfile independente tambem tiver mudado, preservar a alteracao.
 if ! git diff --quiet -- libs/drg-authorization/Cargo.lock; then
   files+=(libs/drg-authorization/Cargo.lock)
 fi
 git add -- "${files[@]}" "$self_dest"
 git add -f -- "docs/evidencias/$evidence"
 git diff --cached --check
 git diff --cached --stat
 git commit -m 'feat: MEL023E3.1 identidade criptografica Ed25519'
 echo '===== MEL023E3.1 CONSOLIDADA ====='
 git log -1 --oneline
 git status --short
)
SELF=$(realpath -- "$0")
# A subshell conserva errexit; pipefail propaga falhas atraves do tee.
main 2>&1 | tee "$LOG"
