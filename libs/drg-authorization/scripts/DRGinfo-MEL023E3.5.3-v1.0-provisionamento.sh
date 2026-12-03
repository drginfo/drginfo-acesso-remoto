#!/usr/bin/env bash
# DRGinfo consultoria & suporte — MEL023E3.5.3 — contrato de provisionamento
set -Eeuo pipefail
umask 077
ROOT="$HOME/projetos/drginfo-rustdesk-fork"
mkdir -p "$HOME/Downloads"
LOG="$HOME/Downloads/DRGinfo-MEL023E3.5.3-$(date -u +%Y%m%dT%H%M%SZ).log"
exec > >(tee -a "$LOG") 2>&1
fail(){ echo "ABORTADO: $*" >&2; exit 1; }
trap 'rc=$?; echo "===== FIM: status $rc | LOG: $LOG ====="' EXIT
[[ $EUID != 0 ]] || fail 'Execute sem sudo'
cd "$ROOT"
[[ $(git rev-parse --short=9 HEAD) == 2fc5cedf5 ]] || fail 'Baseline inesperada'
[[ $(git branch --show-current) == fix/drginfo-windows-startup-diagnostics ]] || fail 'Branch inesperada'
git diff --cached --quiet || fail 'Index ocupado'
[[ $(git diff --name-only) == src/lib.rs ]] || fail 'Alteracoes rastreadas inesperadas'
[[ -f src/drg_identity_windows.rs ]] || fail 'E3.5.2 ausente'
MOD=libs/drg-authorization/src/provisioning.rs
LIB=libs/drg-authorization/src/lib.rs
WIN=src/drg_provisioning_windows.rs
DOC=docs/MEL023E3.5.3-PROVISIONAMENTO.md
SELF=libs/drg-authorization/scripts/DRGinfo-MEL023E3.5.3-v1.0-provisionamento.sh
for f in "$MOD" "$WIN" "$DOC" "$SELF"; do [[ ! -e "$f" && ! -L "$f" ]] || fail "Arquivo existente: $f"; done
TMP=$(mktemp -d)
cp "$LIB" "$TMP/auth.rs"; cp src/lib.rs "$TMP/app.rs"
rollback=1
trap 'rc=$?; if ((rollback)); then cp "$TMP/auth.rs" "$LIB"; cp "$TMP/app.rs" src/lib.rs; rm -f -- "$MOD" "$WIN" "$DOC" "$SELF"; echo "Rollback local E3.5.3"; fi; rm -rf -- "$TMP"; echo "===== FIM: status $rc | LOG: $LOG ====="' EXIT
cat > "$MOD" <<'RS'
//! Contrato proposto de vinculacao administrativa assinada, nao ativado.
//! A ancora confiavel deve ser fornecida por canal administrativo independente.
use crate::identity::{verify, DeviceIdentity};
use serde::Deserialize;
use uuid::Uuid;

const DOMAIN: &[u8] = b"DRGinfo/MEL023/provisioning/v1\0";
const MAX: usize = 4096;
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    version: u8,
    subject: String,
    rustdesk_id: String,
    hbbs_audience: String,
    hbbr_audience: String,
    device_key: String,
    grant_issuer: String,
}

/// Somente construido apos verificacao de assinatura e parametros.
pub struct Binding {
    subject: Uuid,
    rustdesk_id: String,
    hbbs: Uuid,
    hbbr: Uuid,
    device_key: [u8; 32],
    issuer: [u8; 32],
}
fn uuid(s: &str) -> Result<Uuid, &'static str> {
    let u = Uuid::parse_str(s).map_err(|_| "invalid_uuid")?;
    if u.is_nil() || u.to_string() != s { return Err("invalid_uuid"); }
    Ok(u)
}
fn key(s: &str) -> Result<[u8;32], &'static str> {
    if s.len() != 64 { return Err("invalid_public_key"); }
    let k: [u8;32] = hex::decode(s).map_err(|_| "invalid_public_key")?
        .try_into().map_err(|_| "invalid_public_key")?;
    if k == [0;32] || hex::encode(k) != s { return Err("invalid_public_key"); }
    Ok(k)
}
impl Binding {
    /// Assinatura Ed25519 sobre dominio seguido pelos bytes JSON exatos.
    /// A chave assinante NAO pode ser obtida do JSON.
    pub fn verify_record(raw: &[u8], signature: &[u8;64], anchor: &[u8;32]) -> Result<Self, &'static str> {
        if raw.is_empty() || raw.len() > MAX || *anchor == [0;32] { return Err("invalid_binding"); }
        let mut signed = DOMAIN.to_vec(); signed.extend_from_slice(raw);
        if !verify(anchor, &signed, signature) { return Err("invalid_binding_signature"); }
        let r: Record = serde_json::from_slice(raw).map_err(|_| "invalid_binding_json")?;
        if r.version != 1 || r.rustdesk_id.is_empty() || r.rustdesk_id.len() > 64
            || !r.rustdesk_id.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-') {
            return Err("invalid_binding_fields");
        }
        let subject = uuid(&r.subject)?; let hbbs = uuid(&r.hbbs_audience)?; let hbbr = uuid(&r.hbbr_audience)?;
        if hbbs == hbbr || subject == hbbs || subject == hbbr { return Err("invalid_audiences"); }
        let device_key = key(&r.device_key)?; let issuer = key(&r.grant_issuer)?;
        if device_key == issuer || device_key == *anchor { return Err("invalid_key_roles"); }
        Ok(Self { subject, rustdesk_id: r.rustdesk_id, hbbs, hbbr, device_key, issuer })
    }
    pub fn subject(&self) -> Uuid { self.subject }
    pub fn rustdesk_id(&self) -> &str { &self.rustdesk_id }
    pub fn hbbs_audience(&self) -> Uuid { self.hbbs }
    pub fn hbbr_audience(&self) -> Uuid { self.hbbr }
    pub fn device_key(&self) -> &[u8;32] { &self.device_key }
    pub fn grant_issuer(&self) -> &[u8;32] { &self.issuer }
    pub fn check_local(&self, identity: &DeviceIdentity, current_id: &str) -> Result<(), &'static str> {
        if identity.public_key() != self.device_key || current_id != self.rustdesk_id { return Err("binding_identity_mismatch"); }
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn provisioning_signed_binding() {
        let a = DeviceIdentity::generate().unwrap(); let a = DeviceIdentity::from_pkcs8(a.as_ref()).unwrap();
        let d = DeviceIdentity::generate().unwrap(); let d = DeviceIdentity::from_pkcs8(d.as_ref()).unwrap();
        let other = DeviceIdentity::generate().unwrap(); let other = DeviceIdentity::from_pkcs8(other.as_ref()).unwrap();
        let mut r = serde_json::json!({"version":1,"subject":Uuid::from_bytes([1;16]).to_string(),"rustdesk_id":"123456789","hbbs_audience":Uuid::from_bytes([2;16]).to_string(),"hbbr_audience":Uuid::from_bytes([3;16]).to_string(),"device_key":hex::encode(d.public_key()),"grant_issuer":hex::encode(a.public_key())});
        let sign = |raw: &[u8]| { let mut data = DOMAIN.to_vec(); data.extend_from_slice(raw); a.sign(&data).unwrap() };
        let raw = serde_json::to_vec(&r).unwrap(); let sig = sign(&raw);
        let b = Binding::verify_record(&raw,&sig,&a.public_key()).unwrap();
        assert!(b.check_local(&d,"123456789").is_ok());
        assert!(b.check_local(&other,"123456789").is_err());
        assert!(b.check_local(&d,"987654321").is_err());
        assert!(Binding::verify_record(&raw,&sig,&other.public_key()).is_err());
        r["rustdesk_id"] = serde_json::json!("other"); let changed = serde_json::to_vec(&r).unwrap();
        assert!(Binding::verify_record(&changed,&sig,&a.public_key()).is_err());
        r["hbbr_audience"] = r["hbbs_audience"].clone(); let invalid = serde_json::to_vec(&r).unwrap();
        assert!(Binding::verify_record(&invalid,&sign(&invalid),&a.public_key()).is_err());
        assert!(Binding::verify_record(&vec![0;MAX+1],&sig,&a.public_key()).is_err());
    }
}
RS
printf '\n/// Contrato de provisionamento administrativo.\npub mod provisioning;\n' >> "$LIB"
cat > "$WIN" <<'RS'
//! Vinculacao experimental; nao ativada no servico nem no IPC.
use crate::drg_authorization::{identity::DeviceIdentity, provisioning::Binding};

/// O chamador confiavel fornece o registro assinado e a ancora independente.
/// Sem criacao automatica de identidade, sem fallback.
#[allow(dead_code)]
pub(crate) fn load_bound(raw: &[u8], signature: &[u8;64], anchor: &[u8;32], current_id: &str)
    -> Result<(Binding, DeviceIdentity), &'static str> {
    let binding = Binding::verify_record(raw, signature, anchor)?;
    let identity = crate::drg_identity_windows::load(binding.device_key())?;
    binding.check_local(&identity, current_id)?;
    Ok((binding, identity))
}
RS
printf '\n// DRGinfo MEL023E3.5.3: vinculacao administrativa experimental.\n#[cfg(target_os = "windows")]\nmod drg_provisioning_windows;\n' >> src/lib.rs
cat > "$DOC" <<'MD'
# DRGinfo consultoria & suporte — MEL023E3.5.3

## Contrato proposto (nao ativado)

Registro JSON v1 com version, subject (UUID Central), rustdesk_id, hbbs_audience,
hbbr_audience, device_key e grant_issuer. UUID canonico nao nulo, chaves publicas
hex minusculo de 32 bytes. Audiencias distintas. Assinatura Ed25519 destacada
(64 bytes) sobre `DRGinfo/MEL023/provisioning/v1` + NUL + bytes JSON exatos.
Limite 4096 bytes. Ancora de assinatura fornecida por canal administrativo
independente, nunca aceita a partir do proprio registro. O emissor de grants
pode coincidir com a ancora, mas nao com a chave do dispositivo.

`load_bound` verifica assinatura antes de carregar a identidade DPAPI existente,
confere a chave publica e o ID local. Falha retorna erro, sem gerar chaves.
Nao altera a API de grants nem a identidade RustDesk original.

## Pendencias / limites

Este contrato e novo; a Central ainda nao emite esse registro. Nao ha endpoint
novo, cadastro automatico, persistencia confiavel do registro/ancora, controle
anti-rollback ou rotacao, resolucao ID remoto para UUID, HTTPS de producao nem
ativacao em IPC/servico. Esses itens devem ser implementados e homologados antes
de ativar C1/C2/D1 no aplicativo. A assinatura sozinha nao impede replay de um
registro anteriormente autorizado. A verificacao local nao substitui revogacao
na Central. Nenhum segredo coletado nem gravado. O teste usa chaves efemeras.
O filtro Rust valida apenas este contrato; Windows permanece pendente.

## Rollback e inventario

Remover somente provisioning.rs, drg_provisioning_windows.rs, as duas declaracoes
de modulo, este documento e o script aplicador. Preservar E3.5.2. Sem reset global.
Nenhuma dependencia nova, alteracao de lockfile, VPS ou pipeline.
MD
cp -- "$0" "$SELF"
git diff --check -- "$LIB" src/lib.rs
for f in "$MOD" "$WIN" "$DOC" "$SELF"; do if grep -nE '[[:blank:]]+$' "$f"; then fail "Espacos finais: $f"; fi; done
cargo test --locked --manifest-path libs/drg-authorization/Cargo.toml --lib provisioning::tests::provisioning_signed_binding
rollback=0
echo '===== MEL023E3.5.3 CONTRATO LOCAL VALIDADO; PROVISIONAMENTO OPERACIONAL PENDENTE ====='
git status --short
