//! DRGinfo: authenticated v2 grant transport, loopback lab only. No legacy fallback.
use crate::{Context, VerifiedGrant, identity::{DeviceIdentity, verify}, grant_v2_wire as wire};
use serde::{Serialize, Deserialize};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use wire::BindingRef;

#[derive(Serialize)]
struct Request {
    audience: String, subject: String, target: String, operation: u8,
    request_hash: String, challenge: String, generation: u64, digest: String,
    request_signature: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Response { grant: String, issuer_signature: String, not_before: u64, expires: u64 }

fn authenticate(raw: Vec<u8>, signature: [u8;64], context: &[u8;113],
    identity: &DeviceIdentity, issuer: &[u8;32], binding: BindingRef,
    now: u64, times: (u64,u64)) -> Result<VerifiedGrant,String> {
    if issuer == &identity.public_key() || *issuer == [0;32] || !verify(issuer,&raw,&signature) {
        return Err("invalid_issuer_signature".into());
    }
    let fields = wire::parse_grant(&raw,context,&identity.public_key(),binding,now)?;
    if (fields.not_before,fields.expires) != times { return Err("response_time_mismatch".into()); }
    let device_signature = identity.sign(&wire::proof_bytes(&raw)?)?;
    Ok(VerifiedGrant { grant:raw, issuer_signature:signature, device_signature,
        not_before:fields.not_before, expires:fields.expires })
}

/// Caller must supply the independently verified binding and issuer, never an HTTP response key.
/// This validates the grant, not a live admission or the persistent provisioned record.
pub async fn request_grant_v2(port:u16, context:&Context, identity:&DeviceIdentity,
    issuer:&[u8;32], binding:BindingRef) -> Result<VerifiedGrant,String> {
    // Producao: a Central e sempre local.
    request_grant_v2_at(std::net::Ipv4Addr::LOCALHOST.into(), port, context, identity, issuer, binding).await
}

/// Igual a request_grant_v2, com host de destino explicito. Uso restrito ao laboratorio:
/// aceita so loopback ou a rede libvirt 192.168.122.0/24.
pub async fn request_grant_v2_at(host:std::net::IpAddr, port:u16, context:&Context, identity:&DeviceIdentity,
    issuer:&[u8;32], binding:BindingRef) -> Result<VerifiedGrant,String> {
    context.validate()?;
    if !(32000..=32999).contains(&port) { return Err("invalid_lab_port".into()); }
    if crate::lab_endpoint::check_lab_endpoint(&host.to_string()).is_err() { return Err("invalid_lab_host".into()); }
    send_grant(&grant_url_v2(host, port), context, identity, issuer, binding).await
}

/// Endereco fixo da Central de producao (Caddy publicado). Nao vem de configuracao nem de rede.
pub const PRODUCTION_GRANT_URL: &str = "https://agentes.drginfo.com.br/api/v2/access/grants";

/// Concessao de producao por HTTPS. Mesmo pedido, mesma resposta e mesma verificacao de
/// `request_grant_v2_at`; muda somente o destino (sem laboratorio, sem HTTP e sem redirecionamento).
pub async fn request_grant_v2_production(context:&Context, identity:&DeviceIdentity,
    issuer:&[u8;32], binding:BindingRef) -> Result<VerifiedGrant,String> {
    context.validate()?;
    send_grant(PRODUCTION_GRANT_URL, context, identity, issuer, binding).await
}

/// Concessao pelo destino explicito: laboratorio (request_grant_v2_at) ou producao (HTTPS fixo).
pub async fn request_grant_v2_via(central:crate::central::Central, context:&Context, identity:&DeviceIdentity,
    issuer:&[u8;32], binding:BindingRef) -> Result<VerifiedGrant,String> {
    match central {
        crate::central::Central::Lab { host, port } => request_grant_v2_at(host, port, context, identity, issuer, binding).await,
        crate::central::Central::Production => request_grant_v2_production(context, identity, issuer, binding).await,
    }
}

/// Envio comum: assina o pedido com a chave do dispositivo, envia JSON e verifica a concessao devolvida.
async fn send_grant(url:&str, context:&Context, identity:&DeviceIdentity,
    issuer:&[u8;32], binding:BindingRef) -> Result<VerifiedGrant,String> {
    let encoded: [u8;113] = context.encode().try_into().map_err(|_| "invalid_context")?;
    let proof = identity.sign(&wire::request_bytes(&encoded,binding)?)?;
    let request = Request { audience:context.audience.to_string(),subject:context.subject.to_string(),
        target:context.target.to_string(),operation:context.operation as u8,
        request_hash:hex::encode(context.request_hash),challenge:hex::encode(context.challenge),
        generation:binding.generation(),digest:hex::encode(binding.digest()),request_signature:hex::encode(proof) };
    let client = reqwest::Client::builder().no_proxy().redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(3)).timeout(Duration::from_secs(5)).build().map_err(|_| "http_client_error")?;
    let mut response = client.post(url)
        .json(&request).send().await.map_err(|_| "central_unavailable")?;
    if response.status().as_u16()!=200 { return Err("authorization_denied".into()); }
    let mut body=Vec::new();
    while let Some(chunk)=response.chunk().await.map_err(|_| "invalid_response")? {
        if chunk.len()>4096-body.len() { return Err("response_too_large".into()); }
        body.extend_from_slice(&chunk);
    }
    let result:Response=serde_json::from_slice(&body).map_err(|_| "invalid_response")?;
    if result.grant.len()!=wire::GRANT_LEN*2 || result.issuer_signature.len()!=128 { return Err("invalid_response_length".into()); }
    let raw=hex::decode(result.grant).map_err(|_| "invalid_grant_encoding")?;
    let sig:[u8;64]=hex::decode(result.issuer_signature).map_err(|_| "invalid_signature")?.try_into().map_err(|_| "invalid_signature_length")?;
    let now=SystemTime::now().duration_since(UNIX_EPOCH).map_err(|_| "invalid_clock")?.as_secs();
    authenticate(raw,sig,&encoded,identity,issuer,binding,now,(result.not_before,result.expires))
}
#[cfg(test)]
mod tests {
    use super::*;
    fn key()->DeviceIdentity { DeviceIdentity::from_pkcs8(DeviceIdentity::generate().unwrap().as_ref()).unwrap() }
    #[test]
    fn signed_grant_boundary() {
        let device=key(); let issuer=key(); let other=key();
        let mut c=[1u8;113]; c[32..48].fill(0); c[48]=1;
        let binding=BindingRef::new(1,[2;32]).unwrap();
        let raw=wire::grant_bytes(&c,&device.public_key(),10,30,binding,None).unwrap();
        let sig=issuer.sign(&raw).unwrap();
        let g=authenticate(raw.clone(),sig,&c,&device,&issuer.public_key(),binding,20,(10,30)).unwrap();
        assert!(verify(&device.public_key(),&wire::proof_bytes(&raw).unwrap(),&g.device_signature));
        assert!(authenticate(raw.clone(),sig,&c,&device,&other.public_key(),binding,20,(10,30)).is_err());
        assert!(authenticate(raw.clone(),sig,&c,&device,&issuer.public_key(),binding,30+crate::CLOCK_SKEW_SECS,(10,30)).is_err());
        assert!(authenticate(raw.clone(),sig,&c,&device,&issuer.public_key(),BindingRef::new(2,[2;32]).unwrap(),20,(10,30)).is_err());
        assert!(authenticate(raw.clone(),sig,&c,&device,&issuer.public_key(),binding,20,(10,29)).is_err());
        let mut bad=raw; *bad.last_mut().unwrap()^=1;
        assert!(authenticate(bad,sig,&c,&device,&issuer.public_key(),binding,20,(10,30)).is_err());
    }
}

/// URL do endpoint de grant v2 para um host e uma porta.
pub(crate) fn grant_url_v2(host:std::net::IpAddr, port:u16) -> String {
    format!("http://{host}:{port}/api/v2/access/grants")
}

#[cfg(test)]
mod grant_url_tests {
    use super::grant_url_v2;
    use std::net::{IpAddr, Ipv4Addr};

    #[test]
    fn url_uses_given_host_and_port() {
        assert_eq!(grant_url_v2(IpAddr::V4(Ipv4Addr::LOCALHOST), 32000), "http://127.0.0.1:32000/api/v2/access/grants");
        assert_eq!(grant_url_v2(IpAddr::V4(Ipv4Addr::new(192,168,122,1)), 32000), "http://192.168.122.1:32000/api/v2/access/grants");
    }
}

#[cfg(test)]
mod production_transport_tests {
    use super::PRODUCTION_GRANT_URL;

    #[test]
    fn production_grant_url_is_fixed_https_on_public_central() {
        assert_eq!(PRODUCTION_GRANT_URL, "https://agentes.drginfo.com.br/api/v2/access/grants");
    }
}
