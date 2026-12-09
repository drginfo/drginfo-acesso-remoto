//! Envelope C2 de laboratorio. Nao abre sockets nem interpreta protobuf.
//! O chamador deve vincular operacao ao tipo protobuf e conservar o transporte.
use crate::{Context, Operation, request_grant, identity::{DeviceIdentity, verify}};
use sha2::{Digest, Sha256};
use uuid::Uuid;
const MAGIC: &[u8;8] = b"DRG23C2\0";
const MAX_PAYLOAD: usize = 4096 - 281;

pub struct Negotiation {
    audience: Uuid, subject: Uuid, target: Uuid, operation: Operation,
    ticket: [u8;32], payload: Vec<u8>,
}
impl Negotiation {
    pub fn request(audience: Uuid, subject: Uuid, target: Uuid, operation: Operation, payload: Vec<u8>) -> Result<Self,String> {
        Self::new(audience,subject,target,operation,[0;32],payload)
    }
    /// subject e o respondente; target e o solicitante original.
    pub fn response(audience: Uuid, subject: Uuid, target: Uuid, operation: Operation, ticket: [u8;32], payload: Vec<u8>) -> Result<Self,String> {
        if ticket == [0;32] { return Err("invalid_response_ticket".into()); }
        Self::new(audience,subject,target,operation,ticket,payload)
    }
    fn new(audience: Uuid, subject: Uuid, target: Uuid, operation: Operation, ticket: [u8;32], payload: Vec<u8>) -> Result<Self,String> {
        if audience.is_nil() || subject.is_nil() || target.is_nil() || subject == target || payload.is_empty() || payload.len()>MAX_PAYLOAD || !matches!(operation,Operation::PunchHole|Operation::RequestRelay) {
            return Err("invalid_negotiation".into());
        }
        Ok(Self { audience,subject,target,operation,ticket,payload })
    }
    fn header(&self, kind:u8)->Vec<u8>{
        let mut out=MAGIC.to_vec(); out.push(kind);
        out.extend_from_slice(self.subject.as_bytes()); out.extend_from_slice(self.target.as_bytes());
        out.extend_from_slice(&self.ticket); out
    }
    fn context(&self, nonce:[u8;32])->Context {
        let mut hash=Sha256::new(); hash.update(b"DRGinfo/MEL023/C2/request/v1\0"); hash.update(self.ticket); hash.update(&self.payload);
        Context { audience:self.audience, subject:self.subject, target:self.target, operation:self.operation, request_hash:hash.finalize().into(), challenge:nonce }
    }
    pub fn challenge_frame(&self)->Vec<u8>{
        let mut out=self.header(1); out.extend_from_slice(&[0;64]); out.extend_from_slice(&self.payload); out
    }
    /// Consome a tentativa. Sem fallback; nonce do mesmo transporte.
    pub async fn authorize(self, central_port:u16, nonce:[u8;32], identity:&DeviceIdentity, issuer:&[u8;32])->Result<Vec<u8>,String>{
        let ctx=self.context(nonce); let public=identity.public_key();
        let grant=request_grant(central_port,&ctx,&public,|m|identity.sign(m),|m,s|verify(issuer,m,s)).await?;
        Ok(self.grant_frame(nonce,public,grant.not_before,grant.expires,grant.issuer_signature,grant.device_signature))
    }
    fn grant_frame(&self,nonce:[u8;32],public:[u8;32],start:u64,end:u64,issuer:[u8;64],proof:[u8;64])->Vec<u8>{
        let mut out=self.header(2); out.extend_from_slice(&nonce); out.extend_from_slice(&public);
        out.extend_from_slice(&start.to_be_bytes()); out.extend_from_slice(&end.to_be_bytes());
        out.extend_from_slice(&issuer); out.extend_from_slice(&proof); out.extend_from_slice(&self.payload); out
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn c2_wire_contract(){
        let a=Uuid::from_bytes([1;16]); let s=Uuid::from_bytes([2;16]); let t=Uuid::from_bytes([3;16]);
        let p=vec![0x92,1,0];
        let n=Negotiation::request(a,s,t,Operation::RequestRelay,p.clone()).unwrap();
        let f=n.challenge_frame();
        assert_eq!(&f[..9],b"DRG23C2\0\x01"); assert_eq!(&f[9..25],s.as_bytes()); assert_eq!(&f[25..41],t.as_bytes()); assert_eq!(&f[41..137],&[0;96]); assert_eq!(&f[137..],p.as_slice());
        let c=n.context([7;32]); assert_eq!(hex::encode(c.request_hash),"3a1f5d019844735e7022561c990c696b384782f2b41a80f1fa6edfd41771a295");
        let g=n.grant_frame([7;32],[8;32],100,130,[9;64],[10;64]);
        assert_eq!(&g[..9],b"DRG23C2\0\x02"); assert_eq!(&g[73..105],&[7;32]); assert_eq!(&g[105..137],&[8;32]); assert_eq!(&g[137..145],&100u64.to_be_bytes()); assert_eq!(&g[145..153],&130u64.to_be_bytes()); assert_eq!(&g[153..217],&[9;64]); assert_eq!(&g[217..281],&[10;64]); assert_eq!(&g[281..],p.as_slice());
        let r=Negotiation::response(a,t,s,Operation::RequestRelay,[6;32],p.clone()).unwrap();
        assert_eq!(&r.challenge_frame()[41..73],&[6;32]); assert_ne!(r.context([7;32]).request_hash,c.request_hash);
        assert!(Negotiation::response(a,t,s,Operation::PunchHole,[0;32],p.clone()).is_err());
        assert!(Negotiation::request(a,s,s,Operation::PunchHole,p.clone()).is_err());
        assert!(Negotiation::request(a,s,t,Operation::RegisterPeer,p).is_err());
        assert!(Negotiation::request(a,s,t,Operation::PunchHole,vec![1;MAX_PAYLOAD+1]).is_err());
        assert_eq!(Negotiation::request(a,s,t,Operation::PunchHole,vec![1;MAX_PAYLOAD]).unwrap().grant_frame([7;32],[8;32],100,130,[9;64],[10;64]).len(),4096);
    }
}

impl Negotiation {
    pub fn challenge_frame_v2(&self) -> Result<Vec<u8>,String> {
        if self.payload.len() > 4096 - 73 - 32 - crate::grant_v2_wire::GRANT_LEN - 128 { return Err("v2_payload_too_large".into()); }
        let mut frame=self.challenge_frame(); frame[..8].copy_from_slice(b"DRG24C2\0"); Ok(frame)
    }
    pub async fn authorize_v2(self, central_port:u16, nonce: [u8;32], identity:&DeviceIdentity, binding:&crate::provisioning_v2::BindingV2) -> Result<Vec<u8>,String> {
        let ctx=self.context(nonce);
        let now=std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_err(|_| "invalid_clock")?.as_secs();
        binding.check_time(now)?;
        if ctx.subject!=binding.subject() || ctx.audience!=binding.hbbs_audience() || identity.public_key()!=*binding.device_key() || nonce==[0;32] { return Err("v2_binding_mismatch".into()); }
        if self.payload.len() > 4096 - 73 - 32 - crate::grant_v2_wire::GRANT_LEN - 128 { return Err("v2_payload_too_large".into()); }
        let reference=crate::grant_v2_wire::BindingRef::new(binding.generation(),*binding.digest())?;
        let grant=crate::transport_v2::request_grant_v2(central_port,&ctx,identity,binding.grant_issuer(),reference).await?;
        let mut frame=self.header(2); frame[..8].copy_from_slice(b"DRG24C2\0");
        frame.extend_from_slice(&nonce); frame.extend_from_slice(&grant.grant); frame.extend_from_slice(&grant.issuer_signature); frame.extend_from_slice(&grant.device_signature); frame.extend_from_slice(&self.payload);
        Ok(frame)
    }
    /// Igual a authorize_v2, com a Central em host explicito da lista exata de laboratorio.
    /// authorize_v2 permanece inalterado (loopback).
    pub async fn authorize_v2_at(self, host: std::net::IpAddr, central_port: u16, nonce: [u8; 32], identity:&DeviceIdentity, binding:&crate::provisioning_v2::BindingV2) -> Result<Vec<u8>,String> {
        let ctx=self.context(nonce);
        let now=std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_err(|_| "invalid_clock")?.as_secs();
        binding.check_time(now)?;
        if ctx.subject!=binding.subject() || ctx.audience!=binding.hbbs_audience() || identity.public_key()!=*binding.device_key() || nonce==[0;32] { return Err("v2_binding_mismatch".into()); }
        if self.payload.len() > 4096 - 73 - 32 - crate::grant_v2_wire::GRANT_LEN - 128 { return Err("v2_payload_too_large".into()); }
        let reference=crate::grant_v2_wire::BindingRef::new(binding.generation(),*binding.digest())?;
        let grant=crate::transport_v2::request_grant_v2_at(host,central_port,&ctx,identity,binding.grant_issuer(),reference).await?;
        let mut frame=self.header(2); frame[..8].copy_from_slice(b"DRG24C2\0");
        frame.extend_from_slice(&nonce); frame.extend_from_slice(&grant.grant); frame.extend_from_slice(&grant.issuer_signature); frame.extend_from_slice(&grant.device_signature); frame.extend_from_slice(&self.payload);
        Ok(frame)
    }
}

impl Negotiation {
    /// Destino explicito da Central: laboratorio (authorize_v2_at) ou producao (authorize_v2_production).
    pub async fn authorize_v2_via(self, central: crate::central::Central, nonce: [u8;32], identity:&DeviceIdentity, binding:&crate::provisioning_v2::BindingV2) -> Result<Vec<u8>,String> {
        match central {
            crate::central::Central::Lab { host, port } => self.authorize_v2_at(host, port, nonce, identity, binding).await,
            crate::central::Central::Production => self.authorize_v2_production(nonce, identity, binding).await,
        }
    }
    /// Producao: concessao pela Central publica por HTTPS. Mesmas validacoes de authorize_v2_at.
    pub async fn authorize_v2_production(self, nonce: [u8; 32], identity:&DeviceIdentity, binding:&crate::provisioning_v2::BindingV2) -> Result<Vec<u8>,String> {
        let ctx=self.context(nonce);
        let now=std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_err(|_| "invalid_clock")?.as_secs();
        binding.check_time(now)?;
        if ctx.subject!=binding.subject() || ctx.audience!=binding.hbbs_audience() || identity.public_key()!=*binding.device_key() || nonce==[0;32] { return Err("v2_binding_mismatch".into()); }
        if self.payload.len() > 4096 - 73 - 32 - crate::grant_v2_wire::GRANT_LEN - 128 { return Err("v2_payload_too_large".into()); }
        let reference=crate::grant_v2_wire::BindingRef::new(binding.generation(),*binding.digest())?;
        let grant=crate::transport_v2::request_grant_v2_production(&ctx,identity,binding.grant_issuer(),reference).await?;
        let mut frame=self.header(2); frame[..8].copy_from_slice(b"DRG24C2\0");
        frame.extend_from_slice(&nonce); frame.extend_from_slice(&grant.grant); frame.extend_from_slice(&grant.issuer_signature); frame.extend_from_slice(&grant.device_signature); frame.extend_from_slice(&self.payload);
        Ok(frame)
    }
}

