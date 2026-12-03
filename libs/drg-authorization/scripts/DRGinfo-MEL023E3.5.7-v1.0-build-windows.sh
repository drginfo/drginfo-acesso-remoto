#!/usr/bin/env bash
# DRGinfo consultoria & suporte — checkpoint e CI experimental Windows x64.
set -Eeuo pipefail
umask 077
mkdir -p "$HOME/Downloads"
LOG="$HOME/Downloads/DRGinfo-MEL023E3.5.7-$(date -u +%Y%m%dT%H%M%SZ).log"
exec > >(tee -a "$LOG") 2>&1
fail(){ echo "ABORTADO: $*" >&2; exit 1; }
trap 'rc=$?; echo "===== FIM: status $rc | LOG: $LOG ====="' EXIT
[[ $EUID != 0 ]] || fail 'Execute sem sudo'
cd "$HOME/projetos/drginfo-rustdesk-fork"
base=fix/drginfo-windows-startup-diagnostics
branch=feature/mel023-windows-lab
[[ $(git branch --show-current) == "$base" ]] || fail 'Branch inesperada'
[[ $(git rev-parse --short=9 HEAD) == 2fc5cedf5 ]] || fail 'Baseline inesperada'
git diff --cached --quiet || fail 'Index ocupado'
[[ $(git diff --name-only) == $'Cargo.toml\nlibs/drg-authorization/src/lib.rs\nsrc/client.rs\nsrc/lib.rs\nsrc/rendezvous_mediator.rs' ]] || fail 'Alteracoes rastreadas inesperadas'
! git show-ref --verify --quiet "refs/heads/$branch" || fail 'Branch experimental ja existe'
old=.github/workflows/drginfo-diagnostico-windows-x64.yml
# Reutilizar a revisao vcpkg do pipeline existente, sem modificar o original.
rev=$(sed -nE 's/^[[:space:]]*VCPKG_COMMIT_ID:[[:space:]]*["\x27]?([a-f0-9]{40}).*$/\1/p' "$old")
[[ $rev =~ ^[a-f0-9]{40}$ ]] || fail 'Revisao vcpkg nao localizada de forma inequivoca'
[[ -f vcpkg.json && -f Cargo.lock ]] || fail 'Manifesto vcpkg ou lock ausente'
grep -Fxq 'drg-c1-lab = []' Cargo.toml || fail 'Feature ausente'
tracked=(Cargo.toml libs/drg-authorization/src/lib.rs src/client.rs src/lib.rs src/rendezvous_mediator.rs)
new=(libs/drg-authorization/src/provisioning.rs src/drg_identity_windows.rs src/drg_provisioning_windows.rs src/drg_c1_windows.rs src/drg_c2_windows.rs src/drg_d1_windows.rs)
for n in 2 3 4 5 6; do
  case $n in 2) suffix=identidade-windows; doc=IDENTIDADE-WINDOWS;; 3) suffix=provisionamento; doc=PROVISIONAMENTO;; 4) suffix=integracao-c1; doc=INTEGRACAO-C1;; 5) suffix=integracao-c2; doc=INTEGRACAO-C2;; 6) suffix=integracao-d1; doc=INTEGRACAO-D1;; esac
  new+=("docs/MEL023E3.5.$n-$doc.md" "libs/drg-authorization/scripts/DRGinfo-MEL023E3.5.$n-v1.0-$suffix.sh")
done
for f in "${new[@]}"; do [[ -f $f && ! -L $f ]] || fail "Ausente: $f"; done
for f in "${new[@]}"; do case $f in *.sh) bash -n "$f";; esac; done
# Parse Rust sem reformatar, se rustfmt estiver instalado. Nao compila nem instala.
if command -v rustfmt >/dev/null; then
 for f in "${new[@]}"; do case $f in *.rs) rustfmt --edition 2021 --emit stdout "$f" >/dev/null;; esac; done
 echo 'OK: parse rustfmt dos novos modulos'
else echo 'AVISO: rustfmt indisponivel; parse Rust delegado ao CI'; fi
wf=.github/workflows/drginfo-mel023-windows-lab.yml
doc=docs/MEL023E3.5.7-BUILD-WINDOWS.md
self=libs/drg-authorization/scripts/DRGinfo-MEL023E3.5.7-v1.0-build-windows.sh
for f in "$wf" "$doc" "$self"; do [[ ! -e $f && ! -L $f ]] || fail "Ja existe: $f"; done
# Criar ramo separado; nao tocar na branch operacional nem fazer push automatico.
git switch -c "$branch"
committed=0
trap 'rc=$?; if (( ! committed )); then git reset --quiet HEAD -- "${tracked[@]}" "${new[@]}" "$wf" "$doc" "$self"; rm -f -- "$wf" "$doc" "$self"; git switch "$base" || true; git branch -d "$branch" || true; fi; echo "===== FIM: status $rc | LOG: $LOG ====="' EXIT
cat > "$wf" <<'YAML'
name: DRGinfo MEL023 Windows x64 LAB
on:
  push:
    branches: [feature/mel023-windows-lab]
  workflow_dispatch:
permissions:
  contents: read
jobs:
  native-lab:
    if: github.ref == 'refs/heads/feature/mel023-windows-lab'
    runs-on: windows-2022
    timeout-minutes: 120
    env:
      CARGO_TERM_COLOR: never
      VCPKG_DEFAULT_HOST_TRIPLET: x64-windows-static
      VCPKG_DEFAULT_TRIPLET: x64-windows-static
      VCPKG_COMMIT_ID: __VCPKG_REV__
    steps:
      - uses: actions/checkout@v4
        with:
          submodules: recursive
          persist-credentials: false
      - name: Toolchain and lockfile
        shell: pwsh
        run: |
          rustup target add x86_64-pc-windows-msvc
          if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
          rustc -Vv
          cargo metadata --locked --format-version 1 --filter-platform x86_64-pc-windows-msvc > $null
          if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
      - name: Setup vcpkg (same revision as diagnostic pipeline)
        uses: lukka/run-vcpkg@b1a0dd252f06b9e25b3c022a9a03bd7a427fb6a2
        with:
          vcpkgDirectory: C:\vcpkg
          vcpkgGitCommitId: ${{ env.VCPKG_COMMIT_ID }}
      - name: Install native dependencies
        shell: bash
        run: |
          "$VCPKG_ROOT/vcpkg" install --triplet x64-windows-static --x-install-root="$VCPKG_ROOT/installed"
      - name: Compile experimental library and run current-account DPAPI test
        shell: pwsh
        run: |
          cargo test --locked --target x86_64-pc-windows-msvc --lib --features drg-c1-lab drg_identity_windows::tests::dpapi_roundtrip_current_account -- --exact --nocapture 2>&1 | Tee-Object -FilePath mel023-windows.log
          if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
          if (-not (Select-String -Path mel023-windows.log -Pattern '1 passed; 0 failed' -Quiet)) { throw 'Expected DPAPI test did not pass' }
      - name: Preserve diagnostic evidence (no distribution binary)
        if: always()
        uses: actions/upload-artifact@043fb46d1a93c77aae656e7c1c64a875d1fc6a0a
        with:
          name: DRGinfo-MEL023-Windows-LAB-${{ github.run_id }}
          path: mel023-windows.log
          if-no-files-found: warn
YAML
sed -i "s/__VCPKG_REV__/$rev/" "$wf"
cat > "$doc" <<'MD'
# DRGinfo consultoria & suporte — MEL023E3.5.7

Checkpoint experimental em feature/mel023-windows-lab, separado da branch operacional.
CI Windows x64 usa revisao vcpkg do pipeline existente e feature drg-c1-lab.
Cargo.lock principal verificado com --locked; se divergente, corrigir explicitamente antes de nova build.
Teste DPAPI da conta corrente e compilacao da biblioteca principal; nao e instalador nem release.
Teste HKLM/ACL ignorado por padrao: executar em VM descartavel sob LocalSystem na homologacao.
Sem push automatico, sem VPS, sem publicacao de binarios, sem ativacao de sessoes.
O pipeline novo nao foi executado localmente; dependencias nativas e compilacao ainda pendentes.
MD
cp -- "$(realpath "$0")" "$self"
# Selecao explicita; arquivos particulares nao entram no checkpoint.
git add -- "${tracked[@]}" "${new[@]}" "$wf" "$doc" "$self"
git diff --cached --check
git diff --cached --stat
git commit -m 'feat: MEL023E3.5 checkpoint Windows experimental e CI nativo'
committed=1
git log -1 --oneline
git status --short
echo '===== MEL023E3.5.7 CHECKPOINT PREPARADO; CI PENDENTE ====='
echo "Para iniciar CI: git push -u origin $branch"
