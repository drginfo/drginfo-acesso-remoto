//! DRGinfo MEL023E2 - Autorizacao do cliente.
//! Adaptador HTTP exclusivo de laboratorio.
//! Nao altera os fluxos de conexao existentes.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use uuid::Uuid;

const REQUEST_DOMAIN: &[u8] =
    b"DRGinfo/MEL023/issue-request/v1\0";

const GRANT_DOMAIN: &[u8] =
    b"DRGinfo/MEL023/grant/v1\0";

const PROOF_DOMAIN: &[u8] =
    b"DRGinfo/MEL023/device-proof/v1\0";

const MAX_RESPONSE: usize = 4096;

/// Tolerancia do relogio local SOMENTE para o inicio da validade de artefatos emitidos pela Central,
/// HBBS ou HBBR (concessoes, diretorio, comprovantes e vinculo): o servidor marca not_before com o
/// proprio relogio, e o Windows levemente atrasado (inclusive por fracao de segundo, pelo truncamento
/// em segundos) recusaria um artefato recem-emitido. A expiracao continua estrita no cliente, e os
/// servidores aplicam a validade exata; assinaturas, nonces de uso unico e vinculos inalterados.
pub const CLOCK_SKEW_SECS: u64 = 5;

/// Inicio com tolerancia de CLOCK_SKEW_SECS; expiracao estrita.
pub fn current_with_skew(not_before: u64, expires: u64, now: u64) -> bool {
    not_before <= now.saturating_add(CLOCK_SKEW_SECS) && now < expires
}
const MAX_GRANT_TTL: u64 = 30;

type Result<T> = std::result::Result<T, String>;

#[derive(Clone, Copy, Debug)]
#[repr(u8)]
pub enum Operation {
    RegisterPeer = 1,
    RegisterPk = 2,
    PunchHole = 3,
    RequestRelay = 4,
    RelayJoin = 5,
}

#[derive(Clone)]
pub struct Context {
    pub audience: Uuid,
    pub subject: Uuid,
    pub target: Uuid,
    pub operation: Operation,
    pub request_hash: [u8; 32],
    pub challenge: [u8; 32],
}

impl Context {
    pub fn validate(&self) -> Result<()> {
        if self.audience.is_nil() || self.subject.is_nil() {
            return Err("invalid_identity".into());
        }

        match self.operation {
            Operation::RegisterPeer | Operation::RegisterPk => {
                if !self.target.is_nil() {
                    return Err("invalid_registration_target".into());
                }
            }
            _ => {
                if self.target.is_nil() || self.target == self.subject {
                    return Err("invalid_connection_target".into());
                }
            }
        }

        Ok(())
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut data = Vec::with_capacity(113);

        data.extend_from_slice(self.audience.as_bytes());
        data.extend_from_slice(self.subject.as_bytes());
        data.extend_from_slice(self.target.as_bytes());
        data.push(self.operation as u8);
        data.extend_from_slice(&self.request_hash);
        data.extend_from_slice(&self.challenge);

        data
    }

    pub fn request_bytes(&self) -> Vec<u8> {
        let mut data = REQUEST_DOMAIN.to_vec();
        data.extend_from_slice(&self.encode());
        data
    }
}

#[derive(Serialize)]
struct GrantRequest {
    audience: String,
    subject: String,
    target: String,
    operation: u8,
    request_hash: String,
    challenge: String,
    request_signature: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GrantResponse {
    grant: String,
    issuer_signature: String,
    not_before: u64,
    expires: u64,
}

pub struct VerifiedGrant {
    pub grant: Vec<u8>,
    pub issuer_signature: [u8; 64],
    pub device_signature: [u8; 64],
    pub not_before: u64,
    pub expires: u64,
}

pub fn hash_payload(payload: &[u8]) -> [u8; 32] {
    Sha256::digest(payload).into()
}

pub fn hash_c2(
    ticket: &[u8; 32],
    payload: &[u8],
) -> [u8; 32] {
    let mut hash = Sha256::new();

    hash.update(b"DRGinfo/MEL023/C2/request/v1\0");
    hash.update(ticket);
    hash.update(payload);

    hash.finalize().into()
}

pub fn hash_relay_join(
    receipt_digest: &[u8; 32],
    payload: &[u8],
) -> [u8; 32] {
    let mut hash = Sha256::new();

    hash.update(b"DRGinfo/MEL023/D/relay-join/v1\0");
    hash.update(receipt_digest);
    hash.update(payload);

    hash.finalize().into()
}

fn grant_bytes(
    context: &Context,
    device_key: &[u8; 32],
    not_before: u64,
    expires: u64,
) -> Vec<u8> {
    let mut data = GRANT_DOMAIN.to_vec();

    data.extend_from_slice(&context.encode());
    data.extend_from_slice(device_key);
    data.extend_from_slice(&not_before.to_be_bytes());
    data.extend_from_slice(&expires.to_be_bytes());

    data
}

/// Solicita concessao usando identidade individual do dispositivo.
///
/// O assinador deve utilizar a chave privada local.
/// O verificador deve utilizar exclusivamente a chave publica
/// confiavel da Central, previamente provisionada.
///
/// Nenhuma chave privada e transmitida pela API.
pub async fn request_grant<S, V>(
    port: u16,
    context: &Context,
    device_key: &[u8; 32],
    sign_device: S,
    verify_issuer: V,
) -> Result<VerifiedGrant>
where
    S: Fn(&[u8]) -> Result<[u8; 64]>,
    V: Fn(&[u8], &[u8; 64]) -> bool,
{
    context.validate()?;

    // Exclusivamente portas de laboratorio.
    if !(32000..=32999).contains(&port) {
        return Err("invalid_lab_port".into());
    }

    let signature = sign_device(&context.request_bytes())?;

    let request = GrantRequest {
        audience: context.audience.to_string(),
        subject: context.subject.to_string(),
        target: context.target.to_string(),
        operation: context.operation as u8,
        request_hash: hex::encode(context.request_hash),
        challenge: hex::encode(context.challenge),
        request_signature: hex::encode(signature),
    };

    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(3))
        .timeout(Duration::from_secs(5))
        .build()
        .map_err(|_| "http_client_error".to_string())?;

    let url = format!(
        "http://127.0.0.1:{port}/api/v1/access/grants"
    );

    let mut response = client
        .post(url)
        .json(&request)
        .send()
        .await
        .map_err(|_| "central_unavailable".to_string())?;

    if response.status().as_u16() != 200 {
        return Err("authorization_denied".into());
    }

    let mut body = Vec::new();

    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| "invalid_response".to_string())?
    {
        if chunk.len() > MAX_RESPONSE - body.len() {
            return Err("response_too_large".into());
        }

        body.extend_from_slice(&chunk);
    }

    let result: GrantResponse = serde_json::from_slice(&body)
        .map_err(|_| "invalid_response".to_string())?;

    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| "invalid_clock".to_string())?
        .as_secs();

    let ttl = result.expires
        .checked_sub(result.not_before)
        .ok_or_else(|| "invalid_grant_time".to_string())?;

    if ttl == 0
        || ttl > MAX_GRANT_TTL
        || result.not_before > now
        || result.expires <= now
    {
        return Err("expired_or_invalid_grant".into());
    }

    let grant = hex::decode(result.grant)
        .map_err(|_| "invalid_grant_encoding".to_string())?;

    let issuer_signature: [u8; 64] =
        hex::decode(result.issuer_signature)
            .map_err(|_| "invalid_signature".to_string())?
            .try_into()
            .map_err(|_| "invalid_signature_length".to_string())?;

    let expected = grant_bytes(
        context,
        device_key,
        result.not_before,
        result.expires,
    );

    if grant != expected {
        return Err("grant_context_mismatch".into());
    }

    if !verify_issuer(&grant, &issuer_signature) {
        return Err("invalid_issuer_signature".into());
    }

    let mut proof = PROOF_DOMAIN.to_vec();
    proof.extend_from_slice(&grant);

    let device_signature = sign_device(&proof)?;

    Ok(VerifiedGrant {
        grant,
        issuer_signature,
        device_signature,
        not_before: result.not_before,
        expires: result.expires,
    })
}

/// Identidade criptografica individual DRGinfo.
pub mod identity;

/// Registro autenticado C1, sem dependencia do motor RustDesk.
pub mod registration;

/// Negociacao autenticada C2, independente do transporte.
pub mod negotiation;

/// Admissao autenticada D1, independente do transporte.
pub mod relay_join;
pub mod relay_receipt;

/// Contrato de provisionamento administrativo.
pub mod provisioning;

/// DRGinfo: codec v2, sem ativacao operacional.
pub mod grant_v2_wire;

pub mod transport_v2;

/// DRGinfo: signed provisioning v2; lab only.
pub mod provisioning_v2;
pub mod audit_v2;
pub mod directory_v2;
pub mod lab_endpoint;
pub mod central;
