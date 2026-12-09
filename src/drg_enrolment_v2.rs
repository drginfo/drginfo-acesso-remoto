//! DRGinfo producao: enrolamento v2, funcoes puras (sem rede, sem DPAPI, sem Win32).
//! O layout da mensagem assinada e identico ao da Central (backend/access_control/enrolment_v2.py).
//! Nenhuma ancora, URL ou chave padrao fica aqui. A ancora entra no build como parametro obrigatorio.

/// Dominio de separacao da prova de posse. Mesmo valor de ENROL_DOMAIN na Central (inclui o byte nulo final).
pub(crate) const ENROL_DOMAIN: &[u8] = b"DRGinfo/MEL023/enrolment/v2\0";
/// Limite do ID do RustDesk, igual ao validado pela Central (1 a 256 bytes).
pub(crate) const MAX_RUSTDESK_ID: usize = 256;
/// Tamanho do registro assinado devolvido pela Central. Acima disso, recusa (resposta anomala).
pub(crate) const MAX_RECORD: usize = 4096;

/// Converte a ancora hexadecimal (64 caracteres minusculos) em 32 bytes, em tempo de compilacao.
/// Falha de compilacao (panic em const) se o tamanho, os caracteres ou o valor nulo estiverem errados.
/// Nao existe valor padrao: quem chama passa a variavel de build obrigatoria.
pub(crate) const fn parse_anchor_hex(text: &str) -> [u8; 32] {
    let b = text.as_bytes();
    assert!(b.len() == 64, "DRG_PROVISION_ANCHOR_HEX: exige 64 caracteres hexadecimais");
    let mut out = [0u8; 32];
    let mut i = 0;
    while i < 32 {
        out[i] = (nibble(b[2 * i]) << 4) | nibble(b[2 * i + 1]);
        i += 1;
    }
    let mut nonzero = 0u8;
    let mut j = 0;
    while j < 32 {
        nonzero |= out[j];
        j += 1;
    }
    assert!(nonzero != 0, "DRG_PROVISION_ANCHOR_HEX: valor nulo nao e aceito");
    out
}

const fn nibble(c: u8) -> u8 {
    match c {
        b'0'..=b'9' => c - b'0',
        b'a'..=b'f' => c - b'a' + 10,
        _ => panic!("DRG_PROVISION_ANCHOR_HEX: use somente caracteres hexadecimais minusculos"),
    }
}

/// Decodifica hexadecimal de tamanho exato. Recusa comprimento diferente e caracteres fora de 0-9a-fA-F.
pub(crate) fn decode_hex_exact(text: &str, len: usize) -> Result<Vec<u8>, &'static str> {
    if text.len() != len * 2 || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("enrol_hex");
    }
    hex::decode(text).map_err(|_| "enrol_hex")
}

/// Subject do dispositivo: UUID canonico minusculo com hifens (8-4-4-4-12), nao nulo.
/// Mesma regra da Central (canonical_uuid em http_common.py).
pub(crate) fn parse_subject(text: &str) -> Result<[u8; 16], &'static str> {
    let b = text.as_bytes();
    if b.len() != 36 {
        return Err("enrol_subject");
    }
    for (i, c) in b.iter().enumerate() {
        if matches!(i, 8 | 13 | 18 | 23) {
            if *c != b'-' {
                return Err("enrol_subject");
            }
        } else if !(c.is_ascii_digit() || (b'a'..=b'f').contains(c)) {
            return Err("enrol_subject");
        }
    }
    let raw = hex::decode(text.replace('-', "")).map_err(|_| "enrol_subject")?;
    let mut out = [0u8; 16];
    out.copy_from_slice(&raw);
    if out.iter().all(|b| *b == 0) {
        return Err("enrol_subject");
    }
    Ok(out)
}

/// Monta a mensagem assinada: dominio + UUID (16) + comprimento do ID (2, big-endian) + ID + chave (32) + desafio (32).
/// Mesma ordem de enrolment_bytes() na Central, para que a prova seja verificada sem conversao adicional.
pub(crate) fn enrolment_message(
    subject: &[u8; 16],
    rustdesk_id: &str,
    device_key: &[u8; 32],
    challenge: &[u8; 32],
) -> Result<Vec<u8>, &'static str> {
    let rid = rustdesk_id.as_bytes();
    if rid.is_empty() || rid.len() > MAX_RUSTDESK_ID {
        return Err("enrol_rustdesk_id");
    }
    let mut m = Vec::with_capacity(ENROL_DOMAIN.len() + 16 + 2 + rid.len() + 64);
    m.extend_from_slice(ENROL_DOMAIN);
    m.extend_from_slice(subject);
    m.extend_from_slice(&(rid.len() as u16).to_be_bytes());
    m.extend_from_slice(rid);
    m.extend_from_slice(device_key);
    m.extend_from_slice(challenge);
    Ok(m)
}

/// Resposta do desafio: objeto com exatamente o campo "challenge" (32 bytes em hex).
pub(crate) fn parse_challenge(value: &serde_json::Value) -> Result<[u8; 32], &'static str> {
    let obj = value.as_object().ok_or("enrol_json")?;
    if obj.len() != 1 {
        return Err("enrol_json");
    }
    let text = obj.get("challenge").and_then(|v| v.as_str()).ok_or("enrol_json")?;
    let raw = decode_hex_exact(text, 32)?;
    let mut out = [0u8; 32];
    out.copy_from_slice(&raw);
    Ok(out)
}

/// Resposta da emissao/recuperacao: exatamente "record" (hex, 1 a MAX_RECORD bytes) e "signature" (64 bytes).
pub(crate) fn parse_record(value: &serde_json::Value) -> Result<(Vec<u8>, [u8; 64]), &'static str> {
    let obj = value.as_object().ok_or("enrol_json")?;
    if obj.len() != 2 {
        return Err("enrol_json");
    }
    let record_text = obj.get("record").and_then(|v| v.as_str()).ok_or("enrol_json")?;
    let signature_text = obj.get("signature").and_then(|v| v.as_str()).ok_or("enrol_json")?;
    if record_text.is_empty() || record_text.len() > MAX_RECORD * 2 || record_text.len() % 2 != 0 {
        return Err("enrol_record_size");
    }
    let record = decode_hex_exact(record_text, record_text.len() / 2)?;
    let sig_raw = decode_hex_exact(signature_text, 64)?;
    let mut signature = [0u8; 64];
    signature.copy_from_slice(&sig_raw);
    Ok((record, signature))
}

/// Dominio da prova de resgate do codigo de associacao. Mesmo valor de ASSOC_DOMAIN na Central.
pub(crate) const ASSOC_DOMAIN: &[u8] = b"DRGinfo/MEL023/association/v2\0";

/// Normaliza o codigo digitado: maiusculas, sem espacos nem hifens. Somente ASCII (como na Central).
pub(crate) fn normalize_code(code: &str) -> Result<String, &'static str> {
    if !code.is_ascii() || code.is_empty() || code.len() > 128 {
        return Err("assoc_code");
    }
    Ok(code.to_ascii_uppercase().chars().filter(|c| *c != '-' && *c != ' ').collect())
}

/// SHA-256 do codigo normalizado. A Central guarda somente este digest.
pub(crate) fn code_digest(normalized: &str) -> [u8; 32] {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    h.update(normalized.as_bytes());
    h.finalize().into()
}

/// Mensagem da prova de resgate: dominio | digest (32) | comprimento do ID (2, BE) | ID | chave (32).
pub(crate) fn association_message(digest: &[u8; 32], rustdesk_id: &str, device_key: &[u8; 32]) -> Result<Vec<u8>, &'static str> {
    let rid = rustdesk_id.as_bytes();
    if rid.is_empty() || rid.len() > MAX_RUSTDESK_ID {
        return Err("assoc_rustdesk_id");
    }
    let mut m = Vec::with_capacity(ASSOC_DOMAIN.len() + 32 + 2 + rid.len() + 32);
    m.extend_from_slice(ASSOC_DOMAIN);
    m.extend_from_slice(digest);
    m.extend_from_slice(&(rid.len() as u16).to_be_bytes());
    m.extend_from_slice(rid);
    m.extend_from_slice(device_key);
    Ok(m)
}

/// Resposta do resgate: exatamente "subject", UUID canonico validado.
pub(crate) fn parse_subject_response(value: &serde_json::Value) -> Result<String, &'static str> {
    let obj = value.as_object().ok_or("assoc_json")?;
    if obj.len() != 1 {
        return Err("assoc_json");
    }
    let text = obj.get("subject").and_then(|v| v.as_str()).ok_or("assoc_json")?;
    parse_subject(text)?;
    Ok(text.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dominio_tem_28_bytes_com_nulo_final() {
        assert_eq!(ENROL_DOMAIN.len(), 28);
        assert_eq!(*ENROL_DOMAIN.last().unwrap(), 0u8);
    }

    #[test]
    fn mensagem_segue_layout_da_central() {
        let subject = [0x11u8; 16];
        let key = [0x22u8; 32];
        let challenge = [0x33u8; 32];
        let m = enrolment_message(&subject, "123", &key, &challenge).unwrap();
        // dominio | UUID | comprimento 2 bytes BE | ID | chave | desafio
        assert_eq!(m.len(), 28 + 16 + 2 + 3 + 32 + 32);
        assert_eq!(&m[..28], ENROL_DOMAIN);
        assert_eq!(&m[28..44], &subject);
        assert_eq!(&m[44..46], &[0u8, 3u8]);
        assert_eq!(&m[46..49], b"123");
        assert_eq!(&m[49..81], &key);
        assert_eq!(&m[81..113], &challenge);
    }

    #[test]
    fn mensagem_recusa_id_vazio_ou_longo() {
        let s = [1u8; 16];
        let k = [2u8; 32];
        let c = [3u8; 32];
        assert!(enrolment_message(&s, "", &k, &c).is_err());
        assert!(enrolment_message(&s, &"x".repeat(257), &k, &c).is_err());
        assert!(enrolment_message(&s, &"x".repeat(256), &k, &c).is_ok());
    }

    #[test]
    fn subject_aceita_somente_uuid_canonico_minusculo() {
        assert!(parse_subject("69ab0a2f-6bbc-465c-bdee-70ea53c62d68").is_ok());
        assert!(parse_subject("69AB0A2F-6BBC-465C-BDEE-70EA53C62D68").is_err());
        assert!(parse_subject("69ab0a2f6bbc465cbdee70ea53c62d68").is_err());
        assert!(parse_subject("00000000-0000-0000-0000-000000000000").is_err());
    }

    #[test]
    fn ancora_converte_hex_de_64_caracteres() {
        const A: [u8; 32] = parse_anchor_hex("4d23e11e3bed31cd9e169b2f297e873d4f5e41e07fdaef1d80ad11344e0182f6");
        assert_eq!(A[0], 0x4d);
        assert_eq!(A[31], 0xf6);
    }

    #[test]
    fn resposta_do_desafio_e_estrita() {
        let ok = serde_json::json!({"challenge": "33".repeat(32)});
        assert!(parse_challenge(&ok).is_ok());
        let extra = serde_json::json!({"challenge": "33".repeat(32), "x": 1});
        assert!(parse_challenge(&extra).is_err());
        let curto = serde_json::json!({"challenge": "33"});
        assert!(parse_challenge(&curto).is_err());
    }

    #[test]
    fn resposta_do_registro_exige_dois_campos_e_assinatura_de_64_bytes() {
        let ok = serde_json::json!({"record": "00ff", "signature": "11".repeat(64)});
        let (raw, sig) = parse_record(&ok).unwrap();
        assert_eq!(raw, vec![0x00, 0xff]);
        assert_eq!(sig[0], 0x11);
        let sem_assinatura = serde_json::json!({"record": "00ff"});
        assert!(parse_record(&sem_assinatura).is_err());
        let assinatura_curta = serde_json::json!({"record": "00ff", "signature": "11"});
        assert!(parse_record(&assinatura_curta).is_err());
    }
}

/// Dominio da prova de recuperacao do subject. Mesmo valor de ASSOC_RECOVER_DOMAIN na Central.
pub(crate) const RECOVER_DOMAIN: &[u8] = b"DRGinfo/MEL023/association-recover/v2\0";

/// Mensagem da prova de recuperacao: dominio | comprimento do ID (2, BE) | ID | chave (32) | desafio (32).
/// O desafio e de uso unico e emitido pelo servidor: impede reutilizacao de prova capturada.
pub(crate) fn recover_message(rustdesk_id: &str, device_key: &[u8; 32], challenge: &[u8; 32]) -> Result<Vec<u8>, &'static str> {
    let rid = rustdesk_id.as_bytes();
    if rid.is_empty() || rid.len() > MAX_RUSTDESK_ID {
        return Err("recover_rustdesk_id");
    }
    let mut m = Vec::with_capacity(RECOVER_DOMAIN.len() + 2 + rid.len() + 64);
    m.extend_from_slice(RECOVER_DOMAIN);
    m.extend_from_slice(&(rid.len() as u16).to_be_bytes());
    m.extend_from_slice(rid);
    m.extend_from_slice(device_key);
    m.extend_from_slice(challenge);
    Ok(m)
}

/// Formata 16 bytes como UUID canonico minusculo (8-4-4-4-12), o mesmo formato aceito por parse_subject.
pub(crate) fn format_uuid(bytes: &[u8; 16]) -> String {
    let h = hex::encode(bytes);
    format!("{}-{}-{}-{}-{}", &h[0..8], &h[8..12], &h[12..16], &h[16..20], &h[20..32])
}

/// Registro local de associacao. Versao 1. Nao contem segredo: a identidade privada fica no DPAPI.
/// subject = None significa associacao pendente (identidade criada, codigo ainda nao resgatado).
#[derive(Debug, PartialEq)]
pub(crate) struct AssocRecord {
    pub public: [u8; 32],
    pub subject: Option<[u8; 16]>,
    pub rid: String,
}

const ASSOC_VERSION: u8 = 1;

/// Layout: versao (1) | estado (1: 0 pendente, 1 associado) | chave (32) | subject (16, zeros se pendente) | comprimento do ID (2, BE) | ID.
pub(crate) fn encode_association_record(r: &AssocRecord) -> Result<Vec<u8>, &'static str> {
    let rid = r.rid.as_bytes();
    if rid.is_empty() || rid.len() > MAX_RUSTDESK_ID || r.public == [0u8; 32] {
        return Err("assoc_record_invalid");
    }
    let mut out = Vec::with_capacity(52 + rid.len());
    out.push(ASSOC_VERSION);
    out.push(if r.subject.is_some() { 1 } else { 0 });
    out.extend_from_slice(&r.public);
    out.extend_from_slice(&r.subject.unwrap_or([0u8; 16]));
    out.extend_from_slice(&(rid.len() as u16).to_be_bytes());
    out.extend_from_slice(rid);
    Ok(out)
}

/// Decodificacao estrita: versao, estado, tamanho exato e coerencia entre estado e subject.
pub(crate) fn decode_association_record(b: &[u8]) -> Result<AssocRecord, &'static str> {
    if b.len() < 53 || b[0] != ASSOC_VERSION {
        return Err("assoc_record_invalid");
    }
    let mut public = [0u8; 32];
    public.copy_from_slice(&b[2..34]);
    let mut subject_raw = [0u8; 16];
    subject_raw.copy_from_slice(&b[34..50]);
    let len = u16::from_be_bytes([b[50], b[51]]) as usize;
    if len == 0 || len > MAX_RUSTDESK_ID || b.len() != 52 + len || public == [0u8; 32] {
        return Err("assoc_record_invalid");
    }
    let rid = std::str::from_utf8(&b[52..]).map_err(|_| "assoc_record_invalid")?.to_owned();
    let subject = match (b[1], subject_raw == [0u8; 16]) {
        (0, true) => None,
        (1, false) => Some(subject_raw),
        _ => return Err("assoc_record_invalid"),
    };
    Ok(AssocRecord { public, subject, rid })
}

#[cfg(test)]
mod assoc_tests {
    use super::*;

    #[test]
    fn dominio_de_associacao_tem_30_bytes() {
        assert_eq!(ASSOC_DOMAIN.len(), 30);
        assert_eq!(*ASSOC_DOMAIN.last().unwrap(), 0u8);
    }

    #[test]
    fn normalizacao_remove_hifens_e_espacos_e_recusa_nao_ascii() {
        assert_eq!(normalize_code("ab-cd ef").unwrap(), "ABCDEF");
        assert!(normalize_code("ação").is_err());
        assert!(normalize_code("").is_err());
    }

    #[test]
    fn mensagem_de_associacao_segue_layout_da_central() {
        let digest = [0x44u8; 32];
        let key = [0x55u8; 32];
        let m = association_message(&digest, "123", &key).unwrap();
        assert_eq!(m.len(), 30 + 32 + 2 + 3 + 32);
        assert_eq!(&m[..30], ASSOC_DOMAIN);
        assert_eq!(&m[30..62], &digest);
        assert_eq!(&m[62..64], &[0u8, 3u8]);
        assert_eq!(&m[64..67], b"123");
        assert_eq!(&m[67..99], &key);
    }

    #[test]
    fn resposta_do_resgate_e_estrita() {
        let ok = serde_json::json!({"subject": "69ab0a2f-6bbc-465c-bdee-70ea53c62d68"});
        assert!(parse_subject_response(&ok).is_ok());
        let extra = serde_json::json!({"subject": "69ab0a2f-6bbc-465c-bdee-70ea53c62d68", "x": 1});
        assert!(parse_subject_response(&extra).is_err());
    }
}

#[cfg(test)]
mod record_tests {
    use super::*;

    #[test]
    fn registro_pendente_e_associado_fazem_ida_e_volta() {
        let pending = AssocRecord { public: [7u8; 32], subject: None, rid: "123".into() };
        let bytes = encode_association_record(&pending).unwrap();
        assert_eq!(decode_association_record(&bytes).unwrap(), pending);
        let done = AssocRecord { public: [7u8; 32], subject: Some([9u8; 16]), rid: "123".into() };
        let bytes = encode_association_record(&done).unwrap();
        assert_eq!(decode_association_record(&bytes).unwrap(), done);
    }

    #[test]
    fn registro_recusa_versao_tamanho_e_estado_incoerente() {
        let mut bytes = encode_association_record(&AssocRecord { public: [7u8; 32], subject: None, rid: "123".into() }).unwrap();
        let mut versao = bytes.clone(); versao[0] = 2;
        assert!(decode_association_record(&versao).is_err());
        let mut sobra = bytes.clone(); sobra.push(0);
        assert!(decode_association_record(&sobra).is_err());
        bytes[1] = 1; // estado "associado" com subject zerado
        assert!(decode_association_record(&bytes).is_err());
    }

    #[test]
    fn uuid_formatado_volta_pelo_parse_canonico() {
        let raw = [0x69u8, 0xab, 0x0a, 0x2f, 0x6b, 0xbc, 0x46, 0x5c, 0xbd, 0xee, 0x70, 0xea, 0x53, 0xc6, 0x2d, 0x68];
        assert_eq!(format_uuid(&raw), "69ab0a2f-6bbc-465c-bdee-70ea53c62d68");
        assert_eq!(parse_subject(&format_uuid(&raw)).unwrap(), raw);
    }

    #[test]
    fn mensagem_de_recuperacao_segue_layout_da_central() {
        let key = [0x55u8; 32];
        let challenge = [0x66u8; 32];
        let m = recover_message("123", &key, &challenge).unwrap();
        assert_eq!(&m[..RECOVER_DOMAIN.len()], RECOVER_DOMAIN);
        assert_eq!(m.len(), RECOVER_DOMAIN.len() + 2 + 3 + 32 + 32);
        assert_eq!(&m[m.len() - 32..], &challenge);
    }
}
