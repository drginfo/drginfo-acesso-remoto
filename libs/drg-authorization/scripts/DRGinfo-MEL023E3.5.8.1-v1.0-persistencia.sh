#!/usr/bin/env bash
# DRGinfo consultoria & suporte - MEL023E3.5.8.1 - preparar homologacao nativa
set -Eeuo pipefail
umask 077
ROOT="$HOME/projetos/drginfo-rustdesk-fork"
mkdir -p "$HOME/Downloads"
LOG="$HOME/Downloads/DRGinfo-MEL023E3.5.8.1-$(date -u +%Y%m%dT%H%M%SZ).log"
exec > >(tee -a "$LOG") 2>&1
fail(){ echo "ABORTADO: $*" >&2; exit 1; }
trap 'rc=$?; echo "===== FIM: status $rc | LOG: $LOG ====="' EXIT
[[ $EUID != 0 ]] || fail 'Execute sem sudo'
cd "$ROOT"
[[ $(git rev-parse --short=9 HEAD) == 62b9be93b ]] || fail 'Baseline inesperada'
[[ $(git branch --show-current) == feature/mel023-windows-lab ]] || fail 'Branch inesperada'
git diff --quiet && git diff --cached --quiet || fail 'Alteracoes rastreadas locais'
mod=src/drg_identity_windows.rs
wf=.github/workflows/drginfo-mel023-windows-lab.yml
doc=docs/MEL023E3.5.8.1-PERSISTENCIA-WINDOWS.md
self=libs/drg-authorization/scripts/DRGinfo-MEL023E3.5.8.1-v1.0-persistencia.sh
for f in "$doc" "$self"; do [[ ! -e $f && ! -L $f ]] || fail "Ja existe: $f"; done
# Verificar ancoras antes de modificar.
grep -q 'fn registry_system_only_roundtrip()' "$mod" || fail 'Modulo inesperado'
grep -q 'Preserve diagnostic evidence (no distribution binary)' "$wf" || fail 'Workflow inesperado'
TMP=$(mktemp -d)
cp "$mod" "$TMP/mod"; cp "$wf" "$TMP/wf"
committed=0
trap 'rc=$?; if (( ! committed )); then git reset --quiet HEAD -- "$mod" "$wf" "$doc" "$self" || true; cp "$TMP/mod" "$mod"; cp "$TMP/wf" "$wf"; rm -f -- "$doc" "$self"; fi; rm -rf -- "$TMP"; echo "===== FIM: status $rc | LOG: $LOG ====="' EXIT
cat >> "$mod" <<'RS'

// Homologacao em VM descartavel, sem tocar na chave operacional STORE.
#[cfg(test)]
mod persistence_lab {
    use super::*;
    #[test]
    #[ignore = "requires isolated Windows VM and explicit phase"]
    fn registry_persistence_phases() {
        let raw = std::env::var("DRG_ID_LAB_UUID").expect("lab UUID required");
        let id = uuid::Uuid::parse_str(&raw).expect("invalid lab UUID");
        assert!(!id.is_nil());
        let path = format!(r"SOFTWARE\DRGinfo-Identity-Lab-{}", id);
        let phase = std::env::var("DRG_ID_LAB_PHASE").expect("phase required");
        if phase == "user-denied" {
            assert!(require_system().is_err(), "must run as non-SYSTEM");
            let mut h = ptr::null_mut();
            let rc = unsafe { RegOpenKeyExW(HKLM, wide(&path).as_ptr(), 0, KEY_READ | VIEW64, &mut h) };
            if rc == 0 { drop(Key(h)); }
            assert_eq!(rc, 5, "expected ERROR_ACCESS_DENIED, not a missing key");
            println!("OK: non-SYSTEM registry read denied");
            return;
        }
        require_system().expect("LocalSystem required");
        if phase == "create" {
            let public = provision_at(&path).unwrap();
            assert_eq!(load_at(&path, &public).unwrap().public_key(), public);
            assert!(matches!(provision_at(&path), Err("identity_store_already_exists")));
            println!("DRG_LAB_PUBLIC={}", hex::encode(public));
            println!("OK: created, ACL validated, duplicate refused");
            return;
        }
        let raw = std::env::var("DRG_ID_LAB_PUBLIC").expect("expected public key required");
        let public: [u8;32] = hex::decode(raw).expect("invalid public hex").try_into().expect("invalid public length");
        let identity = load_at(&path, &public).expect("expected identity and ACL required");
        let msg = b"DRGinfo/MEL023/windows-persistence-lab/v1";
        let sig = identity.sign(msg).unwrap();
        assert!(crate::drg_authorization::identity::verify(&public, msg, &sig));
        let mut wrong = public; wrong[0] ^= 1;
        assert!(matches!(load_at(&path, &wrong), Err("identity_public_key_mismatch")));
        match phase.as_str() {
            "check" => println!("OK: same identity, ACL and signature verified"),
            "cleanup" => {
                assert_eq!(unsafe { RegDeleteKeyExW(HKLM, wide(&path).as_ptr(), VIEW64, 0) }, 0);
                assert!(load_at(&path, &public).is_err());
                println!("OK: only matching lab key removed");
            }
            _ => panic!("invalid phase"),
        }
    }
}
RS
# O CI ja compila o executavel de testes. Copiar somente o binario efetivamente
# executado pelo Cargo, identificado no log; nenhuma segunda compilacao.
awk '
/^[ ]*- name: Preserve diagnostic evidence \(no distribution binary\)/ && !done {
print "      - name: Export exact native test executable for isolated VM"
print "        shell: pwsh"
print "        run: |"
print "          $line = Select-String -Path mel023-windows.log -Pattern '\''Running unittests src.lib[.]rs \\((.+\\.exe)\\)'\'' | Select-Object -Last 1"
print "          if (-not $line) { throw '\''Native test executable not identified'\'' }"
print "          $exe = $line.Matches[0].Groups[1].Value"
print "          if (-not (Test-Path -LiteralPath $exe -PathType Leaf)) { throw '\''Native test executable missing'\'' }"
print "          New-Item -ItemType Directory -Path mel023-vm -Force | Out-Null"
print "          Copy-Item -LiteralPath $exe -Destination mel023-vm/identity-lab.exe"
print "          (Get-FileHash mel023-vm/identity-lab.exe -Algorithm SHA256).Hash | Set-Content mel023-vm/identity-lab.sha256"
print "      - name: Preserve VM test artifact (not a distribution binary)"
print "        uses: actions/upload-artifact@043fb46d1a93c77aae656e7c1c64a875d1fc6a0a"
print "        with:"
print "          name: DRGinfo-MEL023-Identity-VM-${{ github.run_id }}"
print "          path: mel023-vm/"
print "          if-no-files-found: error"
 done=1
}
{print}
END {if (!done) exit 1}
' "$TMP/wf" > "$wf"
cat > "$doc" <<'MD'
# DRGinfo consultoria & suporte - MEL023E3.5.8.1

## Preparacao do artefato de homologacao

Branch experimental; nenhuma alteracao na VPS ou na chave operacional.
O CI exporta o executavel de testes nativo ja compilado e seu SHA-256.
O artefato nao e instalador, nao deve ser distribuido e pode exigir DLLs
nativas presentes no runner, mas ausentes na VM. O teste anterior DPAPI
continua como gate da build; nao e evidencia de persistencia.

## Contrato do teste em fases

Executar exclusivamente em VM Windows descartavel com snapshot e console.
Teste exato: `drg_identity_windows::persistence_lab::registry_persistence_phases`.
Argumentos do executavel: nome do teste, `--exact --ignored --nocapture`.
Variaveis de ambiente: `DRG_ID_LAB_UUID` (UUID novo e fixo para todas as fases),
`DRG_ID_LAB_PHASE` (`create`, `check`, `user-denied`, `cleanup`) e
`DRG_ID_LAB_PUBLIC` (hex da chave publica registrada na fase create).
Create/check/cleanup exigem LocalSystem sem impersonacao. User-denied exige
conta comum e verifica erro Win32 5 na leitura real de HKLM.
Registrar boot anterior e posterior, executar check somente depois de reiniciar,
conservar a mesma chave publica esperada em arquivo administrativo protegido.
Cleanup exige correspondencia da chave publica e ACL, remove somente chave
com prefixo de laboratorio; se falhar, usar snapshot da VM. Nunca executar
contra a chave operacional. Nao registrar blob ou material privado.

## Pendencias

A compilacao e exportacao no CI ainda nao foram verificadas. A execucao sob
LocalSystem, reinicio, conta comum, alteracao de ACL/blob e recuperacao ainda
precisam ser homologados. Nenhuma ativacao do cliente ou mudanca de protocolo.
MD
cp -- "$(realpath "$0")" "$self"
if command -v rustfmt >/dev/null; then rustfmt --edition 2021 --emit stdout "$mod" >/dev/null; echo 'OK: parse Rust'; fi
for f in "$doc" "$self"; do ! grep -nE '[[:blank:]]+$' "$f" || fail "Espacos excedentes: $f"; done
git add -- "$mod" "$wf" "$doc" "$self"
git diff --cached --check
git commit -m 'test: MEL023E3.5.8.1 preparar persistencia Windows em VM'
committed=1
git log -1 --oneline
git status --short
echo '===== MEL023E3.5.8.1 ARTEFATO VM PREPARADO; CI PENDENTE ====='
echo 'Para iniciar CI: git push origin feature/mel023-windows-lab'
