//! DRGinfo MEL023: registro de diretorio assinado (ID RustDesk -> UUID -> BindingRef).
//! Nao e autorizacao. O grant C2 continua exigindo aprovacao, vinculo vigente, D1 e handshake.
//! Assinatura: chave de ancora (provisionamento), usada somente para verificacao aqui.
use crate::{grant_v2_wire::BindingRef, identity::{verify, DeviceIdentity}, provisioning_v2::BindingV2};
use serde::{Deserialize, Serialize};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use uuid::Uuid;

const REQUEST_DOMAIN: &[u8] = b"DRGinfo/MEL023/directory-request/v1\0";
const RECORD_DOMAIN: &[u8] = b"DRGinfo/MEL023/directory/v1\0";
const MAX_TTL: u64 = 60;
const MAX_RECORD: usize = 1024;
const MAX_RESPONSE: usize = 4096;
type Result<T> = std::result::Result<T, String>;

/// Alvo resolvido pela Central para um ID pedido. Vale somente com assinatura valida da ancora.
#[derive(Debug, PartialEq, Eq)]
pub struct Resolved {
    pub target_subject: Uuid,
    pub target_ref: BindingRef,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    version: u8,
    requester: String,
    target_id: String,
    target_subject: String,
    target_generation: u64,
    target_digest: String,
    not_before: u64,
    expires: u64,
}

#[derive(Serialize)]
struct Request {
    subject: String,
    target_id: String,
    generation: u64,
    digest: String,
    request_signature: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Response {
    record: String,
    signature: String,
}

fn uuid(s: &str) -> Result<Uuid> {
    let u = Uuid::parse_str(s).map_err(|_| "invalid_uuid".to_owned())?;
    if u.is_nil() || u.to_string() != s {
        return Err("invalid_uuid".into());
    }
    Ok(u)
}

/// Bytes assinados pelo solicitante: dominio, subject, ID pedido (com tamanho) e binding vigente.
pub fn request_bytes(subject: Uuid, target_id: &str, binding: BindingRef) -> Vec<u8> {
    let tid = target_id.as_bytes();
    let mut out = REQUEST_DOMAIN.to_vec();
    out.extend_from_slice(subject.as_bytes());
    out.extend_from_slice(&(tid.len() as u16).to_be_bytes());
    out.extend_from_slice(tid);
    out.extend_from_slice(&binding.encode());
    out
}

/// Verifica assinatura da ancora, solicitante, ID pedido, validade curta e formato do alvo.
pub fn verify_record(raw: &[u8], signature: &[u8; 64], anchor: &[u8; 32], now: u64,
    requester: Uuid, target_id: &str) -> Result<Resolved> {
    if raw.is_empty() || raw.len() > MAX_RECORD || *anchor == [0; 32] {
        return Err("invalid_directory".into());
    }
    let mut signed = RECORD_DOMAIN.to_vec();
    signed.extend_from_slice(raw);
    if !verify(anchor, &signed, signature) {
        return Err("invalid_directory_signature".into());
    }
    let r: Record = serde_json::from_slice(raw).map_err(|_| "invalid_directory_json".to_owned())?;
    if r.version != 1 || uuid(&r.requester)? != requester || r.target_id != target_id {
        return Err("directory_mismatch".into());
    }
    if r.expires <= r.not_before || r.expires - r.not_before > MAX_TTL || !(r.not_before <= now && now < r.expires) {
        return Err("directory_not_current".into());
    }
    let target_subject = uuid(&r.target_subject)?;
    if target_subject == requester {
        return Err("invalid_directory_target".into());
    }
    let digest: [u8; 32] = hex::decode(&r.target_digest).ok()
        .and_then(|v| v.try_into().ok())
        .ok_or_else(|| "invalid_directory_digest".to_owned())?;
    if hex::encode(digest) != r.target_digest {
        return Err("invalid_directory_digest".into());
    }
    let target_ref = BindingRef::new(r.target_generation, digest).map_err(str::to_owned)?;
    Ok(Resolved { target_subject, target_ref })
}

/// Consulta a Central de laboratorio em host explicito da lista exata (lab_endpoint) e verifica o registro.
pub async fn lookup(host: std::net::IpAddr, port: u16, anchor: &[u8; 32], identity: &DeviceIdentity,
    binding: &BindingV2, target_id: &str) -> Result<Resolved> {
    if !(32000..=32999).contains(&port) {
        return Err("invalid_lab_port".into());
    }
    crate::lab_endpoint::check_lab_endpoint(&host.to_string()).map_err(str::to_owned)?;
    if !(6..=64).contains(&target_id.len()) || !target_id.bytes().all(|b| b.is_ascii_digit()) {
        return Err("invalid_target_id".into());
    }
    let binding_ref = BindingRef::new(binding.generation(), *binding.digest()).map_err(str::to_owned)?;
    let proof = identity.sign(&request_bytes(binding.subject(), target_id, binding_ref))?;
    let request = Request {
        subject: binding.subject().to_string(),
        target_id: target_id.to_owned(),
        generation: binding.generation(),
        digest: hex::encode(binding.digest()),
        request_signature: hex::encode(proof),
    };
    let client = reqwest::Client::builder().no_proxy().redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(3)).timeout(Duration::from_secs(5))
        .build().map_err(|_| "http_client_error".to_owned())?;
    let url = format!("http://{host}:{port}/api/v2/access/directory");
    let mut response = client.post(url).json(&request).send().await
        .map_err(|_| "central_unavailable".to_owned())?;
    if response.status().as_u16() != 200 {
        return Err("directory_denied".into());
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| "invalid_response".to_owned())? {
        if body.len() + chunk.len() > MAX_RESPONSE {
            return Err("response_too_large".into());
        }
        body.extend_from_slice(&chunk);
    }
    let result: Response = serde_json::from_slice(&body).map_err(|_| "invalid_response".to_owned())?;
    let raw = hex::decode(&result.record).map_err(|_| "invalid_directory_encoding".to_owned())?;
    let sig: [u8; 64] = hex::decode(&result.signature).map_err(|_| "invalid_directory_encoding".to_owned())?
        .try_into().map_err(|_| "invalid_directory_signature_length".to_owned())?;
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_err(|_| "invalid_clock".to_owned())?.as_secs();
    verify_record(&raw, &sig, anchor, now, binding.subject(), target_id)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Vetores gerados pelo mesmo formato da Central (directory_v2.py) com chave de teste fixa.
    const REQUEST_HEX: &str = "445247696e666f2f4d454c3032332f6469726563746f72792d726571756573742f76310011111111111111111111111111111111000934303035303036303000000000000000012222222222222222222222222222222222222222222222222222222222222222";
    const RECORD_HEX: &str = "7b2265787069726573223a313830303030303036302c226e6f745f6265666f7265223a313830303030303030302c22726571756573746572223a2231313131313131312d313131312d313131312d313131312d313131313131313131313131222c227461726765745f646967657374223a2234343434343434343434343434343434343434343434343434343434343434343434343434343434343434343434343434343434343434343434343434343434222c227461726765745f67656e65726174696f6e223a372c227461726765745f6964223a22343030353030363030222c227461726765745f7375626a656374223a2233333333333333332d333333332d333333332d333333332d333333333333333333333333222c2276657273696f6e223a317d";
    const SIG_HEX: &str = "56c06f6c039ccaba25a6f9e6ae8893da3d3aad78ac183dd8928615adcfe7c66968ee7928037e17fc61e448a2ecf768eeafb3894b18aab25144799f1255f4520e";
    const ANCHOR_HEX: &str = "2152f8d19b791d24453242e15f2eab6cb7cffa7b6a5ed30097960e069881db12";
    const TARGET: &str = "400500600";

    fn anchor() -> [u8; 32] { hex::decode(ANCHOR_HEX).unwrap().try_into().unwrap() }
    fn sig() -> [u8; 64] { hex::decode(SIG_HEX).unwrap().try_into().unwrap() }
    fn requester() -> Uuid { Uuid::from_bytes([0x11; 16]) }

    #[test]
    fn request_bytes_match_central_vector() {
        let binding = BindingRef::new(1, [0x22; 32]).unwrap();
        assert_eq!(hex::encode(request_bytes(requester(), TARGET, binding)), REQUEST_HEX);
    }

    #[test]
    fn accepts_record_signed_by_anchor_within_window() {
        let raw = hex::decode(RECORD_HEX).unwrap();
        let r = verify_record(&raw, &sig(), &anchor(), 1800000030, requester(), TARGET).unwrap();
        assert_eq!(r.target_subject, Uuid::from_bytes([0x33; 16]));
        assert_eq!(r.target_ref, BindingRef::new(7, [0x44; 32]).unwrap());
    }

    #[test]
    fn rejects_expired_or_future_record() {
        let raw = hex::decode(RECORD_HEX).unwrap();
        assert!(verify_record(&raw, &sig(), &anchor(), 1800000060, requester(), TARGET).is_err());
        assert!(verify_record(&raw, &sig(), &anchor(), 1799999999, requester(), TARGET).is_err());
    }

    #[test]
    fn rejects_other_requester_or_other_id() {
        let raw = hex::decode(RECORD_HEX).unwrap();
        let other = Uuid::from_bytes([0x55; 16]);
        assert!(verify_record(&raw, &sig(), &anchor(), 1800000030, other, TARGET).is_err());
        assert!(verify_record(&raw, &sig(), &anchor(), 1800000030, requester(), "400500601").is_err());
    }

    #[test]
    fn rejects_tampered_record_or_wrong_anchor() {
        let mut raw = hex::decode(RECORD_HEX).unwrap();
        let last = raw.len() - 1;
        raw[last] ^= 1;
        assert!(verify_record(&raw, &sig(), &anchor(), 1800000030, requester(), TARGET).is_err());
        let raw = hex::decode(RECORD_HEX).unwrap();
        assert!(verify_record(&raw, &sig(), &[0; 32], 1800000030, requester(), TARGET).is_err());
        assert!(verify_record(&raw, &sig(), &[1; 32], 1800000030, requester(), TARGET).is_err());
    }
}
