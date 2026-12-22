//! DRGinfo MEL023: auditoria v2 do dispositivo (conn, file, alarm), assinada pela chave do dispositivo.
//! Mensagem e dominio espelham a Central (access_control/audit_v2.py). Somente campos minimos.

use ring::digest::{digest, SHA256};
use serde_json::{json, Map, Value};
use uuid::Uuid;

use crate::{grant_v2_wire::BindingRef, identity::{verify, DeviceIdentity}};

pub const AUDIT_DOMAIN: &[u8] = b"DRGinfo/MEL023/audit/v1\0";
pub const PRODUCTION_AUDIT_URL: &str = "https://agentes.drginfo.com.br/api/v2/access/audit";

pub fn message(subject: Uuid, binding: BindingRef, nonce: Uuid, occurred: u64, kind: &str, payload: &str) -> Vec<u8> {
    let mut out = AUDIT_DOMAIN.to_vec();
    out.extend_from_slice(subject.as_bytes());
    out.extend_from_slice(&binding.encode());
    out.extend_from_slice(nonce.as_bytes());
    out.extend_from_slice(&occurred.to_be_bytes());
    out.push(kind.len() as u8);
    out.extend_from_slice(kind.as_bytes());
    out.extend_from_slice(digest(&SHA256, payload.as_bytes()).as_ref());
    out
}

/// Campos permitidos por tipo. Nomes de operador, IP, caminhos e nomes de arquivos nunca saem do cliente.
fn allowed(kind: &str) -> Option<&'static [&'static str]> {
    match kind {
        "conn" => Some(&["action", "conn_id", "session_id", "conn_audit_ref"]),
        "file" => Some(&["type", "is_file", "num", "total_bytes", "conn_id"]),
        "alarm" => Some(&["typ", "conn_id", "conn_audit_ref"]),
        _ => None,
    }
}

pub fn sanitize(kind: &str, record: &Value) -> Result<Map<String, Value>, &'static str> {
    let keys = allowed(kind).ok_or("audit_kind")?;
    let source = record.as_object().ok_or("audit_record")?;
    Ok(keys.iter().filter_map(|k| source.get(*k).map(|v| ((*k).to_owned(), v.clone()))).collect())
}

/// Corpo enviado a /api/v2/access/audit. O payload vai como texto JSON, assinado exatamente como enviado.
pub fn envelope(identity: &DeviceIdentity, subject: Uuid, binding: BindingRef, nonce: Uuid,
    occurred: u64, kind: &str, record: &Value) -> Result<Value, String> {
    let payload = Value::Object(sanitize(kind, record).map_err(str::to_owned)?).to_string();
    let signature = identity.sign(&message(subject, binding, nonce, occurred, kind, &payload))?;
    Ok(json!({
        "subject": subject.to_string(),
        "binding_generation": binding.generation(),
        "binding_digest": hex::encode(binding.digest()),
        "nonce": nonce.to_string(),
        "occurred_at": occurred,
        "kind": kind,
        "payload": payload,
        "signature": hex::encode(signature),
    }))
}

pub fn check_own_signature(identity: &DeviceIdentity, subject: Uuid, binding: BindingRef, body: &Value) -> bool {
    let (Some(payload), Some(kind), Some(nonce), Some(occurred), Some(sig)) = (
        body["payload"].as_str(), body["kind"].as_str(), body["nonce"].as_str(),
        body["occurred_at"].as_u64(), body["signature"].as_str(),
    ) else { return false };
    let (Ok(nonce), Ok(sig)) = (Uuid::parse_str(nonce), hex::decode(sig)) else { return false };
    let Ok(sig) = <[u8; 64]>::try_from(sig.as_slice()) else { return false };
    verify(&identity.public_key(), &message(subject, binding, nonce, occurred, kind, payload), &sig)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PKCS8: &str = "3053020101300506032b6570042204200707070707070707070707070707070707070707070707070707070707070707a123032100ea4a6c63e29c520abef5507b132ec5f9954776aebebe7b92421eea691446d22c";
    const SIG: &str = "6f54538a12d02eb67d9e9594a27763c3879e9f008285c3fbb7d569525890a2f57ae364676dea34f5431fb35f5f2fbc4665bf9e260815be22216b78b86cea2b09";

    fn fixture() -> (DeviceIdentity, Uuid, BindingRef, Uuid) {
        let identity = DeviceIdentity::from_pkcs8(&hex::decode(PKCS8).unwrap()).unwrap();
        let subject = Uuid::parse_str("6f1c2e3a-4b5d-4e6f-8a9b-0c1d2e3f4a5b").unwrap();
        let binding = BindingRef::new(3, [0x11; 32]).unwrap();
        let nonce = Uuid::parse_str("0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d").unwrap();
        (identity, subject, binding, nonce)
    }

    #[test]
    fn signature_matches_central_vector() {
        let (identity, subject, binding, nonce) = fixture();
        let msg = message(subject, binding, nonce, 1766400000, "conn", r#"{"action":"new","conn_id":7}"#);
        assert_eq!(msg.len(), 141);
        assert_eq!(hex::encode(identity.sign(&msg).unwrap()), SIG);
    }

    #[test]
    fn envelope_is_signed_and_sanitized() {
        let (identity, subject, binding, nonce) = fixture();
        let record = json!({"action": "new", "conn_id": 7, "ip": "10.0.0.5", "name": "operador", "path": "C:\\x"});
        let body = envelope(&identity, subject, binding, nonce, 1766400000, "conn", &record).unwrap();
        assert_eq!(body["payload"], r#"{"action":"new","conn_id":7}"#);
        assert!(check_own_signature(&identity, subject, binding, &body));
        let mut tampered = body.clone();
        tampered["payload"] = json!(r#"{"action":"close","conn_id":7}"#);
        assert!(!check_own_signature(&identity, subject, binding, &tampered));
    }

    #[test]
    fn file_record_keeps_counts_not_names() {
        let record = json!({"type": 1, "is_file": false, "num": 2, "total_bytes": 300, "conn_id": 4,
            "path": "C:\\secreto", "files": [["segredo.doc", 100]], "info": "{\"name\":\"x\"}"});
        let kept = sanitize("file", &record).unwrap();
        assert_eq!(kept.len(), 5);
        assert!(!kept.contains_key("files") && !kept.contains_key("path") && !kept.contains_key("info"));
    }

    #[test]
    fn unknown_kind_is_rejected() {
        assert_eq!(sanitize("outro", &json!({})).err(), Some("audit_kind"));
    }
}
