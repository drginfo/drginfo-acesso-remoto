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

impl Registration {
    pub fn challenge_frame_v2(&self) -> Result<Vec<u8>,String> {
        if self.payload.len() > 4096 - 25 - 32 - crate::grant_v2_wire::GRANT_LEN - 128 { return Err("v2_payload_too_large".into()); }
        let mut frame=self.challenge_frame(); frame[..8].copy_from_slice(b"DRG24C1\0"); Ok(frame)
    }
    /// Producao: Central local (loopback).
    pub async fn authorize_v2(self, central_port:u16, nonce: [u8;32], identity:&DeviceIdentity, binding:&crate::provisioning_v2::BindingV2) -> Result<Vec<u8>,String> {
        self.authorize_v2_at(std::net::Ipv4Addr::LOCALHOST.into(), central_port, nonce, identity, binding).await
    }
    /// Igual a authorize_v2, com host da Central explicito (laboratorio).
    pub async fn authorize_v2_at(self, central_host:std::net::IpAddr, central_port:u16, nonce: [u8;32], identity:&DeviceIdentity, binding:&crate::provisioning_v2::BindingV2) -> Result<Vec<u8>,String> {
        let ctx=Context { audience: self.audience, subject: self.subject, target: Uuid::nil(), operation: self.operation, request_hash: hash_payload(&self.payload), challenge: nonce };
        let now=std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_err(|_| "invalid_clock")?.as_secs();
        binding.check_time(now)?;
        if ctx.subject!=binding.subject() || ctx.audience!=binding.hbbs_audience() || identity.public_key()!=*binding.device_key() || nonce==[0;32] { return Err("v2_binding_mismatch".into()); }
        if self.payload.len() > 4096 - 25 - 32 - crate::grant_v2_wire::GRANT_LEN - 128 { return Err("v2_payload_too_large".into()); }
        let reference=crate::grant_v2_wire::BindingRef::new(binding.generation(),*binding.digest())?;
        let grant=crate::transport_v2::request_grant_v2_at(central_host,central_port,&ctx,identity,binding.grant_issuer(),reference).await?;
        let mut frame=self.header(2); frame[..8].copy_from_slice(b"DRG24C1\0");
        frame.extend_from_slice(&nonce); frame.extend_from_slice(&grant.grant); frame.extend_from_slice(&grant.issuer_signature); frame.extend_from_slice(&grant.device_signature); frame.extend_from_slice(&self.payload);
        Ok(frame)
    }
}

#[cfg(test)]
mod v2_frame_tests {
    use super::*;
    #[test]
    fn v2_challenge_separation_and_size() {
        let a=Uuid::from_bytes([1;16]); let s=Uuid::from_bytes([2;16]); let t=Uuid::from_bytes([3;16]); let q=Uuid::from_bytes([4;16]);
        let reg=Registration::new(a,s,Operation::RegisterPeer,vec![1]).unwrap();
        assert_eq!(&reg.challenge_frame_v2().unwrap()[..9],b"DRG24C1\0\x01");
        let c2=crate::negotiation::Negotiation::request(a,s,t,Operation::RequestRelay,vec![1]).unwrap();
        assert_eq!(&c2.challenge_frame_v2().unwrap()[..9],b"DRG24C2\0\x01");
        let d1=crate::relay_join::RelayJoin::new(a,s,t,q,vec![1]).unwrap();
        assert_eq!(&d1.challenge_frame_v2().unwrap()[..9],b"DRG24D1\0\x01");
        let large=Registration::new(a,s,Operation::RegisterPeer,vec![1;4096-233]).unwrap();
        assert!(large.challenge_frame_v2().is_err());
    }
}

impl Registration {
    /// Destino explicito da Central: laboratorio (authorize_v2_at) ou producao (authorize_v2_production).
    pub async fn authorize_v2_via(self, central: crate::central::Central, nonce: [u8;32], identity:&DeviceIdentity, binding:&crate::provisioning_v2::BindingV2) -> Result<Vec<u8>,String> {
        match central {
            crate::central::Central::Lab { host, port } => self.authorize_v2_at(host, port, nonce, identity, binding).await,
            crate::central::Central::Production => self.authorize_v2_production(nonce, identity, binding).await,
        }
    }
    /// Producao: concessao pela Central publica por HTTPS. Mesmas validacoes de authorize_v2_at.
    pub async fn authorize_v2_production(self, nonce: [u8;32], identity:&DeviceIdentity, binding:&crate::provisioning_v2::BindingV2) -> Result<Vec<u8>,String> {
        let ctx=Context { audience: self.audience, subject: self.subject, target: Uuid::nil(), operation: self.operation, request_hash: hash_payload(&self.payload), challenge: nonce };
        let now=std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_err(|_| "invalid_clock")?.as_secs();
        binding.check_time(now)?;
        if ctx.subject!=binding.subject() || ctx.audience!=binding.hbbs_audience() || identity.public_key()!=*binding.device_key() || nonce==[0;32] { return Err("v2_binding_mismatch".into()); }
        if self.payload.len() > 4096 - 25 - 32 - crate::grant_v2_wire::GRANT_LEN - 128 { return Err("v2_payload_too_large".into()); }
        let reference=crate::grant_v2_wire::BindingRef::new(binding.generation(),*binding.digest())?;
        let grant=crate::transport_v2::request_grant_v2_production(&ctx,identity,binding.grant_issuer(),reference).await?;
        let mut frame=self.header(2); frame[..8].copy_from_slice(b"DRG24C1\0");
        frame.extend_from_slice(&nonce); frame.extend_from_slice(&grant.grant); frame.extend_from_slice(&grant.issuer_signature); frame.extend_from_slice(&grant.device_signature); frame.extend_from_slice(&self.payload);
        Ok(frame)
    }
}

