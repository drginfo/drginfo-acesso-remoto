#!/usr/bin/env bash
# DRGinfo consultoria & suporte | MEL023E3.1 v1.0 | 03/12/2026
# Identidade Ed25519 independente; armazenamento delegado ao SO.
set -Eeuo pipefail
umask 077
ROOT="$HOME/projetos/drginfo-rustdesk-fork"
CORE=libs/drg-authorization
DL="$HOME/Downloads"
mkdir -p "$DL"
LOG="$DL/DRGinfo-MEL023E3.1-$(date -u +%Y%m%dT%H%M%SZ).log"
exec > >(tee -a "$LOG") 2>&1
fail(){ echo "ABORTADO: $*" >&2; exit 1; }
trap 'rc=$?; echo "===== FIM: status $rc | LOG: $LOG ====="' EXIT
[[ $EUID != 0 ]] || fail 'Execute sem sudo'
cd "$ROOT"
[[ $(git rev-parse --short=9 HEAD) == b40346a80 ]] || fail 'Baseline inesperada'
git diff --quiet -- "$CORE" Cargo.lock || fail 'Alteracoes locais existentes no nucleo ou lock'
git diff --cached --quiet || fail 'Index Git nao esta limpo'
DOC=docs/MEL023E3.1-IDENTIDADE.md
SELF="$CORE/scripts/DRGinfo-MEL023E3.1-v1.0-identidade.sh"
for f in "$CORE/src/identity.rs" "$DOC" "$SELF"; do [[ ! -e "$f" ]] || fail "Arquivo existente: $f"; done
# Ring ja utilizado e fixado nos testes E2. Promover para dependencia normal.
[[ $(grep -cxF 'ring = "=0.17.14"' "$CORE/Cargo.toml") == 1 ]] || fail 'Dependencia Ring inesperada'
grep -qxF '[dependencies]' "$CORE/Cargo.toml" || fail 'Manifesto inesperado'
TMP=$(mktemp -d)
# Backups com nomes distintos para os dois locks.
cp "$CORE/Cargo.toml" "$TMP/core.toml"
cp "$CORE/Cargo.lock" "$TMP/core.lock"
cp "$CORE/src/lib.rs" "$TMP/lib.rs"
cp Cargo.lock "$TMP/root.lock"
rollback=1
trap 'rc=$?; if (( rollback )); then cp "$TMP/core.toml" "$CORE/Cargo.toml"; cp "$TMP/core.lock" "$CORE/Cargo.lock"; cp "$TMP/lib.rs" "$CORE/src/lib.rs"; cp "$TMP/root.lock" Cargo.lock; rm -f -- "$CORE/src/identity.rs" "$DOC" "$SELF"; echo "Rollback da etapa executado"; fi; rm -rf -- "$TMP"; echo "===== FIM: status $rc | LOG: $LOG ====="' EXIT
sed -i '/^ring = "=0.17.14"$/d; /^\[dependencies\]$/a ring = "=0.17.14"' "$CORE/Cargo.toml"
printf '\n/// Identidade criptografica individual DRGinfo.\npub mod identity;\n' >> "$CORE/src/lib.rs"
cat > "$CORE/src/identity.rs" <<'RS'
//! Identidade Ed25519. Nao possui I/O, armazenamento ou provisionamento.
//! O chamador deve proteger o documento PKCS#8 com armazenamento seguro do SO.
use ring::{rand::SystemRandom, signature::{Ed25519KeyPair, KeyPair, UnparsedPublicKey, ED25519}};

/// Nao implementa Debug, Clone ou serializacao da chave privada.
pub struct DeviceIdentity(Ed25519KeyPair);

impl DeviceIdentity {
    /// Gera material privado PKCS#8 com o CSPRNG do sistema.
    /// O documento retornado e secreto; nao registrar em logs.
    pub fn generate() -> Result<ring::pkcs8::Document, &'static str> {
        Ed25519KeyPair::generate_pkcs8(&SystemRandom::new())
            .map_err(|_| "identity_generation_failed")
    }

    /// Restaura a mesma identidade de material privado previamente protegido.
    pub fn from_pkcs8(secret: &[u8]) -> Result<Self, &'static str> {
        Ed25519KeyPair::from_pkcs8(secret).map(Self)
            .map_err(|_| "invalid_private_identity")
    }

    pub fn public_key(&self) -> [u8; 32] {
        self.0.public_key().as_ref().try_into().expect("Ed25519 public key length")
    }

    /// Compativel com o callback de assinatura de request_grant.
    pub fn sign(&self, message: &[u8]) -> Result<[u8; 64], String> {
        self.0.sign(message).as_ref().try_into()
            .map_err(|_| "invalid_signature_length".to_string())
    }
}

/// Verifica assinatura com chave publica previamente confiavel.
pub fn verify(public_key: &[u8; 32], message: &[u8], signature: &[u8; 64]) -> bool {
    UnparsedPublicKey::new(&ED25519, public_key).verify(message, signature).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn identity_roundtrip_and_rejection() {
        let material = DeviceIdentity::generate().unwrap();
        let a = DeviceIdentity::from_pkcs8(material.as_ref()).unwrap();
        let restored = DeviceIdentity::from_pkcs8(material.as_ref()).unwrap();
        let other_material = DeviceIdentity::generate().unwrap();
        let other = DeviceIdentity::from_pkcs8(other_material.as_ref()).unwrap();
        assert_eq!(a.public_key(), restored.public_key());
        assert_ne!(a.public_key(), other.public_key());
        let message = b"DRGinfo/MEL023/identity-test/v1";
        let sig = a.sign(message).unwrap();
        assert!(verify(&restored.public_key(), message, &sig));
        assert!(!verify(&other.public_key(), message, &sig));
        assert!(!verify(&a.public_key(), b"altered", &sig));
        assert!(DeviceIdentity::from_pkcs8(b"invalid").is_err());
    }
}
RS
# Resolver somente a alteracao de dependencia, sem compilar o cliente completo.
cargo metadata --offline --format-version 1 --manifest-path "$CORE/Cargo.toml" --filter-platform x86_64-unknown-linux-gnu > "$TMP/core.json"
cargo metadata --offline --format-version 1 --filter-platform x86_64-unknown-linux-gnu > "$TMP/root.json"
# Evitar alteracoes de versoes ou fontes previamente fixadas.
packages(){ awk '/^\[\[package\]\]/{if(n!="")print n,v,s;n=v=s="";next} /^name = /{n=$0} /^version = /{if(n!="")v=$0} /^source = /{s=$0} END{if(n!="")print n,v,s}' "$1" | LC_ALL=C sort -u; }
for pair in core root; do
  if [[ $pair == core ]]; then new="$CORE/Cargo.lock"; else new=Cargo.lock; fi
  packages "$TMP/$pair.lock" > "$TMP/old"
  packages "$new" > "$TMP/new"
  cmp -s "$TMP/old" "$TMP/new" || fail "Versoes/fontes alteradas: $pair"
done
# Executar exclusivamente o novo teste de identidade.
echo '===== TESTE ISOLADO DE IDENTIDADE ====='
cargo test --locked --offline --manifest-path "$CORE/Cargo.toml" --lib identity::tests::identity_roundtrip_and_rejection
cat > "$DOC" <<'MD'
# DRGinfo consultoria & suporte
## MEL023E3.1 — Identidade criptografica (03/12/2026)

- Baseline: b40346a80.
- Ring 0.17.14 promovido de dependencia de teste para dependencia normal.
- Geracao Ed25519 com CSPRNG do SO; importacao PKCS#8; assinatura e verificacao.
- Identidade restauravel a partir do mesmo material privado; nenhuma chave gravada em disco nesta etapa.
- O material PKCS#8 e secreto e deve ser protegido pelo chamador. Nao ha garantia de apagamento seguro de memoria nesta etapa.
- Persistencia Windows, ACL/DPAPI, vinculo UUID, aprovacao e revogacao operacional permanecem pendentes.
- Teste novo: restauracao, assinatura, chave errada, mensagem adulterada e material invalido.
- Nenhuma alteracao em sockets, cliente completo ou VPS.
- Rollback: restaurar manifesto, locks e lib.rs e remover os novos arquivos desta etapa; script faz isso em caso de falha antes da conclusao.
MD
cp -- "$(realpath "$0")" "$SELF"
rollback=0
printf '\n===== MEL023E3.1 IDENTIDADE CRIPTOGRAFICA APROVADA =====\n'
git status --short
