//! DRGinfo producao: cliente HTTP do enrolamento v2 (Windows).
//! HTTPS com validacao de certificado pelo sistema; sem IP como criterio; sem fallback.
//! A ancora publica do emissor e obrigatoria no build: DRG_PROVISION_ANCHOR_HEX (64 caracteres hex).
//! Sem essa variavel a compilacao falha. Nao existe valor padrao nem ancora de laboratorio.
use hbb_common::log;
use crate::drg_authorization::identity::DeviceIdentity;
use crate::drg_enrolment_v2::{association_message, code_digest, enrolment_message, normalize_code, parse_anchor_hex, parse_challenge, parse_record, parse_subject, parse_subject_response, recover_message};
use std::{io::Read, time::Duration};

pub(crate) const ANCHOR: [u8; 32] = parse_anchor_hex(env!("DRG_PROVISION_ANCHOR_HEX"));
const BASE_URL: &str = "https://agentes.drginfo.com.br";
const CHALLENGE_PATH: &str = "/api/v2/access/enrolment/challenge";
const ENROL_PATH: &str = "/api/v2/access/enrolment";
const ASSOCIATE_PATH: &str = "/api/v2/access/association";
const RECOVER_PATH: &str = "/api/v2/access/association/recover";
const RECOVER_CHALLENGE_PATH: &str = "/api/v2/access/association/recover/challenge";
const MAX_RESPONSE: u64 = 16 * 1024;

fn client() -> Result<reqwest::blocking::Client, &'static str> {
    reqwest::blocking::Client::builder()
        .https_only(true)                                   // nunca HTTP simples
        .redirect(reqwest::redirect::Policy::none())        // resposta de redirecionamento nao e seguida
        .timeout(Duration::from_secs(20))
        .build()
        .map_err(|_| "enrol_client")
}

/// POST JSON. Erros de status viram codigos fechados; corpo limitado a MAX_RESPONSE bytes.
fn post(client: &reqwest::blocking::Client, path: &str, body: &serde_json::Value) -> Result<serde_json::Value, &'static str> {
    let response = client
        .post(format!("{BASE_URL}{path}"))
        .json(body)
        .send()
        .map_err(|_| "enrol_transport")?;
    let status = response.status();
    if !status.is_success() {
        return Err(match status.as_u16() {
            400 => "enrol_invalid_request",
            403 => "enrol_denied",
            404 => "enrol_unavailable",
            _ => "enrol_http_status",
        });
    }
    let mut buffer = Vec::new();
    response
        .take(MAX_RESPONSE + 1)
        .read_to_end(&mut buffer)
        .map_err(|_| "enrol_body")?;
    if buffer.len() as u64 > MAX_RESPONSE {
        return Err("enrol_body_size");
    }
    serde_json::from_slice(&buffer).map_err(|_| "enrol_json")
}

/// Enrolamento completo: desafio de uso unico -> prova Ed25519 sobre o desafio -> emissao ou recuperacao
/// -> instalacao do registro somente depois de verificado pela ancora oficial.
/// `identity` e a identidade DPAPI carregada pelo LocalSystem. `subject` e `rustdesk_id` vem de fonte administrativa.
#[allow(dead_code)]
pub(crate) fn enrol(identity: &DeviceIdentity, subject_text: &str, rustdesk_id: &str) -> Result<(), &'static str> {
    let result = enrol_steps(identity, subject_text, rustdesk_id);
    match result {
        Ok(()) => log::info!("op=enrolamento resultado=ok"),
        Err(motivo) => log::warn!("op=enrolamento resultado=falha motivo={}", motivo),
    }
    result
}

fn enrol_steps(identity: &DeviceIdentity, subject_text: &str, rustdesk_id: &str) -> Result<(), &'static str> {
    let subject = parse_subject(subject_text)?;
    let device_key = identity.public_key();
    let key_hex = hex::encode(device_key);
    let http = client()?;

    let challenge_body = serde_json::json!({
        "subject": subject_text,
        "rustdesk_id": rustdesk_id,
        "device_key": key_hex,
    });
    let challenge = parse_challenge(&post(&http, CHALLENGE_PATH, &challenge_body)?)?;

    let message = enrolment_message(&subject, rustdesk_id, &device_key, &challenge)?;
    // DeviceIdentity::sign devolve Result<_, String>; o erro vira codigo fechado do modulo.
    let proof = identity.sign(&message).map_err(|_| "enrol_sign")?;

    let enrol_body = serde_json::json!({
        "subject": subject_text,
        "rustdesk_id": rustdesk_id,
        "device_key": key_hex,
        "challenge": hex::encode(challenge),
        "proof": hex::encode(proof),
    });
    let (raw, signature) = parse_record(&post(&http, ENROL_PATH, &enrol_body)?)?;

    // Verifica assinatura e identidade local pela ancora antes de gravar. Falha fechada.
    crate::drg_provisioning_windows::install_recovered_binding_v2(&raw, &signature, &ANCHOR, rustdesk_id, subject)
}

/// Resgate do codigo de associacao emitido pelo operador (MFA). Devolve o subject canonico.
/// Nao concede operacao: apenas cria a identidade na Central. O enrolamento segue em seguida.
/// Persistencia local do subject: pendente (ver claude/associacao-inicial-2026-12-09.md).
#[allow(dead_code)]
pub(crate) fn associate(identity: &DeviceIdentity, code: &str, rustdesk_id: &str) -> Result<String, &'static str> {
    let normalized = normalize_code(code)?;
    let digest = code_digest(&normalized);
    let device_key = identity.public_key();
    let message = association_message(&digest, rustdesk_id, &device_key)?;
    let proof = identity.sign(&message).map_err(|_| "assoc_sign")?;
    let body = serde_json::json!({
        "code": normalized,
        "rustdesk_id": rustdesk_id,
        "device_key": hex::encode(device_key),
        "proof": hex::encode(proof),
    });
    let http = client()?;
    parse_subject_response(&post(&http, ASSOCIATE_PATH, &body)?)
}

/// Recupera o subject de uma identidade ja associada. Duas etapas: desafio de uso unico do servidor,
/// depois prova de posse sobre o desafio. Nao usa codigo e nao cria identidade.
#[allow(dead_code)]
pub(crate) fn recover_subject(identity: &DeviceIdentity, rustdesk_id: &str) -> Result<String, &'static str> {
    let device_key = identity.public_key();
    let key_hex = hex::encode(device_key);
    let http = client()?;
    let challenge_body = serde_json::json!({ "rustdesk_id": rustdesk_id, "device_key": key_hex });
    let challenge = parse_challenge(&post(&http, RECOVER_CHALLENGE_PATH, &challenge_body)?)?;
    let message = recover_message(rustdesk_id, &device_key, &challenge)?;
    let proof = identity.sign(&message).map_err(|_| "recover_sign")?;
    let body = serde_json::json!({
        "rustdesk_id": rustdesk_id,
        "device_key": key_hex,
        "challenge": hex::encode(challenge),
        "proof": hex::encode(proof),
    });
    parse_subject_response(&post(&http, RECOVER_PATH, &body)?)
}
