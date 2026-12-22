//! DRGinfo MEL023 v2: immutable signed binding primitive, not connected to service.
use crate::identity::{verify, DeviceIdentity};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use uuid::Uuid;

const DOMAIN: &[u8] = b"DRGinfo/MEL023/provisioning/v2\0";
const MAX: u64 = i64::MAX as u64;
const TTL: u64 = 30 * 86400;
type Result<T> = std::result::Result<T, &'static str>;
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    version: u8, subject: String, rustdesk_id: String, hbbs_audience: String,
    hbbr_audience: String, device_key: String, grant_issuer: String,
    generation: u64, issued_at: u64, not_before: u64, expires: u64,
}
pub struct BindingV2 {
    subject: Uuid, rustdesk_id: String, hbbs: Uuid, hbbr: Uuid,
    device_key: [u8;32], issuer: [u8;32], generation: u64,
    not_before: u64, expires: u64, digest: [u8;32],
}
fn uuid(s: &str) -> Result<Uuid> {
    let u = Uuid::parse_str(s).map_err(|_| "invalid_uuid")?;
    if u.is_nil() || u.to_string() != s { return Err("invalid_uuid"); }
    Ok(u)
}
fn key(s: &str) -> Result<[u8;32]> {
    if s.len() != 64 { return Err("invalid_key"); }
    let k: [u8;32] = hex::decode(s).map_err(|_| "invalid_key")?.try_into().map_err(|_| "invalid_key")?;
    if k == [0;32] || hex::encode(k) != s { return Err("invalid_key"); }
    Ok(k)
}
impl BindingV2 {
    pub fn verify_record(raw: &[u8], signature: &[u8;64], anchor: &[u8;32], now: u64) -> Result<Self> {
        if raw.is_empty() || raw.len() > 4096 || *anchor == [0;32] { return Err("invalid_binding"); }
        let mut signed = DOMAIN.to_vec(); signed.extend_from_slice(raw);
        if !verify(anchor, &signed, signature) { return Err("invalid_signature"); }
        let r: Record = serde_json::from_slice(raw).map_err(|_| "invalid_json")?;
        if r.version != 2 || r.generation == 0 || r.generation > MAX || r.expires > MAX
            || r.issued_at > r.not_before || r.not_before >= r.expires
            || r.expires - r.issued_at > TTL { return Err("invalid_fields"); }
        if !(6..=64).contains(&r.rustdesk_id.len()) || !r.rustdesk_id.bytes().all(|b| b.is_ascii_digit()) { return Err("invalid_id"); }
        let subject = uuid(&r.subject)?; let hbbs = uuid(&r.hbbs_audience)?; let hbbr = uuid(&r.hbbr_audience)?;
        if subject == hbbs || subject == hbbr || hbbs == hbbr { return Err("invalid_audiences"); }
        let device_key = key(&r.device_key)?; let issuer = key(&r.grant_issuer)?;
        if device_key == issuer || device_key == *anchor || issuer == *anchor { return Err("invalid_key_roles"); }
        let b = Self { subject, rustdesk_id: r.rustdesk_id, hbbs, hbbr, device_key, issuer,
            generation: r.generation, not_before: r.not_before, expires: r.expires, digest: Sha256::digest(raw).into() };
        b.check_time(now)?; Ok(b)
    }
    pub fn check_time(&self, now: u64) -> Result<()> {
        if !crate::current_with_skew(self.not_before, self.expires, now) { return Err("binding_not_current"); }
        Ok(())
    }
    pub fn check_local(&self, identity: &DeviceIdentity, current_id: &str, now: u64) -> Result<()> {
        self.check_time(now)?;
        if identity.public_key() != self.device_key || current_id != self.rustdesk_id { return Err("binding_identity_mismatch"); }
        Ok(())
    }
    pub fn subject(&self) -> Uuid { self.subject }
    pub fn rustdesk_id(&self) -> &str { &self.rustdesk_id }
    pub fn hbbs_audience(&self) -> Uuid { self.hbbs }
    pub fn hbbr_audience(&self) -> Uuid { self.hbbr }
    pub fn generation(&self) -> u64 { self.generation }
    pub fn expires(&self) -> u64 { self.expires }
    pub fn device_key(&self) -> &[u8;32] { &self.device_key }
    pub fn grant_issuer(&self) -> &[u8;32] { &self.issuer }
    pub fn digest(&self) -> &[u8;32] { &self.digest }
    /// Compare only to authoritative state retrieved through authenticated channel.
    pub fn require_current(&self, generation: u64, digest: &[u8;32], revoked: bool, now: u64) -> Result<()> {
        self.check_time(now)?;
        if revoked || generation != self.generation || digest != &self.digest { return Err("binding_not_authoritative"); }
        Ok(())
    }
}
/// Instalacao inicial (sem registro local) aceita somente a geracao 1. A recuperacao autenticada
/// (enrolamento com desafio de uso unico, prova de posse e HTTPS validado) aceita a geracao vigente
/// devolvida pela Central, somente para o subject esperado. Com registro local, o rollback continua
/// sendo verificado por quem chama.
pub fn check_install(record: &BindingV2, recovered_subject: Option<Uuid>) -> Result<()> {
    match recovered_subject {
        None if record.generation() != 1 => Err("binding_v2_initial_generation"),
        None => Ok(()),
        Some(subject) if record.subject() == subject => Ok(()),
        Some(_) => Err("binding_v2_recovery_subject"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn python_signed_v2_vector() {
        let raw = hex::decode("7b226465766963655f6b6579223a2238313339373730656138376431373566353661333534363663333463376563636362386438613931623465653337613235646636306635623866633962333934222c2265787069726573223a313830303038363430302c2267656e65726174696f6e223a372c226772616e745f697373756572223a2265643439323863363238643163326336656165393033333839303539393536313239353932373361356336336639333633366331343631346163383733376431222c22686262725f61756469656e6365223a2230333033303330332d303330332d303330332d303330332d303330333033303330333033222c22686262735f61756469656e6365223a2230323032303230322d303230322d303230322d303230322d303230323032303230323032222c226973737565645f6174223a313830303030303030302c226e6f745f6265666f7265223a313830303030303030302c22727573746465736b5f6964223a22313233343536373839222c227375626a656374223a2230313031303130312d303130312d303130312d303130312d303130313031303130313031222c2276657273696f6e223a327d").unwrap();
        let sig: [u8;64] = hex::decode("90e19d7d66e10f5f91d6bebc6caa5f1ada86ba6b53770327b17a2c4d8cf26b2b4854bc52cb4d7ec3f6e97a146a85191ecc51a994d44475ab219930cea7c5e108").unwrap().try_into().unwrap();
        let anchor: [u8;32] = hex::decode("8a88e3dd7409f195fd52db2d3cba5d72ca6709bf1d94121bf3748801b40f6f5c").unwrap().try_into().unwrap();
        let now = 1800000000;
        let b = BindingV2::verify_record(&raw, &sig, &anchor, now).unwrap();
        assert_eq!(b.generation(), 7);
        assert!(b.require_current(7, b.digest(), false, now).is_ok());
        assert!(b.require_current(8, b.digest(), false, now).is_err());
        assert!(b.require_current(7, b.digest(), true, now).is_err());
        assert!(b.require_current(7, &[0;32], false, now).is_err());
        assert!(BindingV2::verify_record(&raw, &sig, &anchor, now-crate::CLOCK_SKEW_SECS-1).is_err());
        assert!(BindingV2::verify_record(&raw, &sig, &anchor, now+86400).is_err());
        assert!(BindingV2::verify_record(&raw, &sig, &[3;32], now).is_err());
        let mut tampered = raw.clone(); tampered.push(b' ');
        assert!(BindingV2::verify_record(&tampered, &sig, &anchor, now).is_err());
    }
    #[test]
    fn install_rule_separates_initial_install_from_authenticated_recovery() {
        let raw = hex::decode("7b226465766963655f6b6579223a2238313339373730656138376431373566353661333534363663333463376563636362386438613931623465653337613235646636306635623866633962333934222c2265787069726573223a313830303038363430302c2267656e65726174696f6e223a372c226772616e745f697373756572223a2265643439323863363238643163326336656165393033333839303539393536313239353932373361356336336639333633366331343631346163383733376431222c22686262725f61756469656e6365223a2230333033303330332d303330332d303330332d303330332d303330333033303330333033222c22686262735f61756469656e6365223a2230323032303230322d303230322d303230322d303230322d303230323032303230323032222c226973737565645f6174223a313830303030303030302c226e6f745f6265666f7265223a313830303030303030302c22727573746465736b5f6964223a22313233343536373839222c227375626a656374223a2230313031303130312d303130312d303130312d303130312d303130313031303130313031222c2276657273696f6e223a327d").unwrap();
        let sig: [u8;64] = hex::decode("90e19d7d66e10f5f91d6bebc6caa5f1ada86ba6b53770327b17a2c4d8cf26b2b4854bc52cb4d7ec3f6e97a146a85191ecc51a994d44475ab219930cea7c5e108").unwrap().try_into().unwrap();
        let anchor: [u8;32] = hex::decode("8a88e3dd7409f195fd52db2d3cba5d72ca6709bf1d94121bf3748801b40f6f5c").unwrap().try_into().unwrap();
        let b = BindingV2::verify_record(&raw, &sig, &anchor, 1800000000).unwrap();
        assert_eq!(b.generation(), 7);
        // Instalacao inicial: somente geracao 1; geracao 7 e recusada sem recuperacao.
        assert!(check_install(&b, None).is_err());
        // Recuperacao autenticada: geracao vigente aceita para o subject esperado.
        assert!(check_install(&b, Some(b.subject())).is_ok());
        // Subject divergente nao usa a recuperacao, mesmo com assinatura valida.
        assert!(check_install(&b, Some(Uuid::nil())).is_err());
    }
}
