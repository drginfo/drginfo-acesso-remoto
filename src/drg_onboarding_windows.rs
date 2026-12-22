//! DRGinfo producao: orquestracao do cliente Windows (LocalSystem).
//! Ordem: identidade -> registro de associacao -> subject -> enrolamento -> verificacao pela ancora.
//! Regras de retomada:
//! - A identidade e verificada ANTES de qualquer criacao. Interrupcao apos provision() retoma a mesma chave.
//! - Nenhuma identidade nova e gerada se a protegida existir, mesmo que o registro falte.
//! - Registro e chave devem corresponder; divergencia encerra com erro (fail-closed).
//! - Operacoes so ocorrem apos a verificacao do vinculo pela ancora.
use crate::drg_enrolment_v2::{decode_association_record, encode_association_record, format_uuid, parse_subject, AssocRecord};
use crate::drg_association_code_windows::discard_code;
use crate::drg_enrolment_v2_windows::{associate, enrol, recover_subject, ANCHOR};
use crate::drg_identity_windows::{create_association_once, load_binding_v2, load_existing, provision, read_association, update_association};

#[allow(dead_code)]
pub(crate) fn ensure_operational(rustdesk_id: &str, code: Option<&str>) -> Result<(), &'static str> {
    let result = ensure_operational_steps(rustdesk_id, code);
    match result {
        Ok(()) => hbb_common::throttled_log!(std::time::Duration::from_secs(300), info, "op=vinculo_garantir resultado=ok codigo_pendente={}", code.is_some()),
        Err(motivo) => hbb_common::throttled_log!(std::time::Duration::from_secs(60), warn, "op=vinculo_garantir resultado=falha motivo={}", motivo),
    }
    result
}

fn ensure_operational_steps(rustdesk_id: &str, code: Option<&str>) -> Result<(), &'static str> {
    // 1. Identidade. Presenca verificada primeiro: a chave ja criada e reaproveitada em qualquer retomada.
    let identity = match load_existing()? {
        Some(identity) => identity,
        None => {
            // Primeira criacao: exige codigo de associacao, para nao gerar chave sem vinculo previsto.
            if code.is_none() { return Err("association_required"); }
            provision()?;
            load_existing()?.ok_or("identity_store_unavailable")?
        }
    };
    let public = identity.public_key();

    // 2. Registro de associacao, criado uma unica vez a partir da identidade existente.
    let mut record = match read_association()? {
        Some(bytes) => decode_association_record(&bytes)?,
        None => {
            let pending = AssocRecord { public, subject: None, rid: rustdesk_id.to_owned() };
            create_association_once(&encode_association_record(&pending)?)?;
            pending
        }
    };

    // 3. Integridade cruzada: registro, identidade protegida e ID do dispositivo devem coincidir.
    if record.public != public { return Err("association_key_mismatch"); }
    if record.rid != rustdesk_id { return Err("association_rustdesk_id_mismatch"); }

    // 4. Subject: codigo novo (primeira associacao) ou recuperacao por prova de posse atual.
    if record.subject.is_none() {
        let subject_text = match code {
            Some(c) => associate(&identity, c, rustdesk_id)?,
            None => recover_subject(&identity, rustdesk_id)?,
        };
        record.subject = Some(parse_subject(&subject_text)?);
        update_association(&encode_association_record(&record)?)?;
    }
    if code.is_some() {
        // Codigo recebido nesta execucao: descartado somente agora, com o subject ja persistido.
        discard_code()?;
    }
    let subject_text = format_uuid(record.subject.as_ref().ok_or("association_missing")?);

    // 5. Vinculo: valido e persistido => retorno sem novo enrolamento. Ausente ou invalido => enrolamento.
    if load_binding_v2(&ANCHOR, rustdesk_id).is_ok() {
        return Ok(());
    }
    enrol(&identity, &subject_text, rustdesk_id)?;
    load_binding_v2(&ANCHOR, rustdesk_id).map(|_| ())
}

/// Renovacao do vinculo vigente antes do vencimento (24 h). Mesmo enrolamento com desafio de uso
/// unico e prova de posse; a Central so renova vinculo ainda vigente, autorizado e nao revogado.
/// Falha nao interrompe o vinculo atual: nova tentativa no proximo ciclo.
pub(crate) fn renew_binding(rustdesk_id: &str) -> Result<(), &'static str> {
    let result = renew_binding_steps(rustdesk_id);
    match result {
        Ok(()) => hbb_common::throttled_log!(std::time::Duration::from_secs(300), info, "op=vinculo_renovar resultado=ok"),
        Err(motivo) => hbb_common::throttled_log!(std::time::Duration::from_secs(60), warn, "op=vinculo_renovar resultado=falha motivo={}", motivo),
    }
    result
}

fn renew_binding_steps(rustdesk_id: &str) -> Result<(), &'static str> {
    let identity = load_existing()?.ok_or("identity_store_unavailable")?;
    let record = decode_association_record(&read_association()?.ok_or("association_missing")?)?;
    if record.public != identity.public_key() { return Err("association_key_mismatch"); }
    if record.rid != rustdesk_id { return Err("association_rustdesk_id_mismatch"); }
    let subject_text = format_uuid(record.subject.as_ref().ok_or("association_missing")?);
    enrol(&identity, &subject_text, rustdesk_id)?;
    load_binding_v2(&ANCHOR, rustdesk_id).map(|_| ())
}
