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
