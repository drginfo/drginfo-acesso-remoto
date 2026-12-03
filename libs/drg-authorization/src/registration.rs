//! Envelope UDP C1. O chamador conserva o mesmo socket e os bytes protobuf.
//! Exclusivo de laboratorio; nenhuma ativacao automatica no cliente.
use crate::{Context, Operation, hash_payload, request_grant, identity::{DeviceIdentity, verify}};
use uuid::Uuid;

const MAGIC: &[u8; 8] = b"DRG23C1\0";
const MAX_PAYLOAD: usize = 4096 - 233;

pub struct Registration {
    audience: Uuid,
    subject: Uuid,
    operation: Operation,
    payload: Vec<u8>,
}
impl Registration {
    pub fn new(audience: Uuid, subject: Uuid, operation: Operation, payload: Vec<u8>) -> Result<Self, String> {
        if audience.is_nil() || subject.is_nil() || payload.is_empty() || payload.len() > MAX_PAYLOAD
            || !matches!(operation, Operation::RegisterPeer | Operation::RegisterPk) {
            return Err("invalid_registration".into());
        }
        Ok(Self { audience, subject, operation, payload })
    }
    fn header(&self, kind: u8) -> Vec<u8> {
        let mut out = MAGIC.to_vec();
        out.push(kind);
        out.extend_from_slice(self.subject.as_bytes());
        out
    }
    pub fn challenge_frame(&self) -> Vec<u8> {
        let mut out = self.header(1);
        out.extend_from_slice(&[0; 64]);
        out.extend_from_slice(&self.payload);
        out
    }
    /// Usar nonce do HealthCheck C1 recebido no mesmo socket UDP.
    /// Consome a tentativa: o chamador nao deve reenviar grants nem usar fallback.
    pub async fn authorize(self, central_port: u16, nonce: [u8; 32], identity: &DeviceIdentity,
                           issuer: &[u8; 32]) -> Result<Vec<u8>, String> {
        let context = Context { audience: self.audience, subject: self.subject,
            target: Uuid::nil(), operation: self.operation,
            request_hash: hash_payload(&self.payload), challenge: nonce };
        let public = identity.public_key();
        let grant = request_grant(central_port, &context, &public,
            |m| identity.sign(m), |m,s| verify(issuer,m,s)).await?;
        let mut out = self.header(2);
        out.extend_from_slice(&nonce);
        out.extend_from_slice(&public);
        out.extend_from_slice(&grant.not_before.to_be_bytes());
        out.extend_from_slice(&grant.expires.to_be_bytes());
        out.extend_from_slice(&grant.issuer_signature);
        out.extend_from_slice(&grant.device_signature);
        out.extend_from_slice(&self.payload);
        Ok(out)
    }
}
