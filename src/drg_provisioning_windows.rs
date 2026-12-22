//! Vinculacao experimental; nao ativada no servico nem no IPC.
use hbb_common::log;
use crate::drg_authorization::{identity::DeviceIdentity, provisioning::Binding};

/// O chamador confiavel fornece o registro assinado e a ancora independente.
/// Sem criacao automatica de identidade, sem fallback.
#[allow(dead_code)]
pub(crate) fn load_bound(raw: &[u8], signature: &[u8;64], anchor: &[u8;32], current_id: &str)
    -> Result<(Binding, DeviceIdentity), &'static str> {
    let binding = Binding::verify_record(raw, signature, anchor)?;
    let identity = crate::drg_identity_windows::load(binding.device_key())?;
    binding.check_local(&identity, current_id)?;
    Ok((binding, identity))
}

/// Instala uma unica vez apos validar assinatura e identidade local.
/// A ancora e o ID devem vir de fontes administrativas confiaveis.
#[allow(dead_code)]
pub(crate) fn install_binding(raw: &[u8], signature: &[u8;64], anchor: &[u8;32], current_id: &str)
    -> Result<(), &'static str> {
    let (binding, _identity) = load_bound(raw, signature, anchor, current_id)?;
    if binding.grant_issuer() == anchor { return Err("binding_key_roles"); }
    let mut data = signature.to_vec();
    data.extend_from_slice(raw);
    crate::drg_identity_windows::write_binding_once(&data)
}

/// Revalida o registro em cada leitura. Sem fallback ou criacao automatica.
#[allow(dead_code)]
pub(crate) fn load_installed_binding(anchor: &[u8;32], current_id: &str)
    -> Result<(Binding, DeviceIdentity), &'static str> {
    let data = crate::drg_identity_windows::read_binding()?;
    let (signature, raw) = data.split_at(64);
    let signature: &[u8;64] = signature.try_into().map_err(|_| "binding_size")?;
    let (binding, identity) = load_bound(raw, signature, anchor, current_id)?;
    if binding.grant_issuer() == anchor { return Err("binding_key_roles"); }
    Ok((binding, identity))
}


// v2 entrypoints deliberately separate from the historical v1 lab.
use crate::drg_authorization::provisioning_v2::BindingV2;
#[allow(dead_code)]
pub(crate) fn install_binding_v2(raw: &[u8], sig: &[u8;64], anchor: &[u8;32], id: &str) -> Result<(), &'static str> {
    crate::drg_identity_windows::install_binding_v2(raw,sig,anchor,id)
}
pub(crate) fn install_recovered_binding_v2(raw: &[u8], sig: &[u8;64], anchor: &[u8;32], id: &str, subject: [u8; 16]) -> Result<(), &'static str> {
    let recebida = crate::drg_authorization::provisioning_v2::BindingV2::verify_record(raw, sig, anchor, crate::drg_provisioning_windows::now_secs())
        .map(|b| b.generation());
    let result = crate::drg_identity_windows::install_recovered_binding_v2(raw,sig,anchor,id,uuid::Uuid::from_bytes(subject));
    match (&result, recebida) {
        (Ok(()), Ok(geracao)) => log::info!("op=vinculo_persistir resultado=ok geracao_recebida={}", geracao),
        (Ok(()), Err(_)) => log::info!("op=vinculo_persistir resultado=ok geracao_recebida=desconhecida"),
        (Err(motivo), Ok(geracao)) => log::warn!("op=vinculo_persistir resultado=falha geracao_recebida={} motivo={}", geracao, motivo),
        (Err(motivo), Err(validacao)) => log::warn!("op=vinculo_persistir resultado=falha motivo={} validacao={}", motivo, validacao),
    }
    result
}

fn now_secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}
#[allow(dead_code)]
pub(crate) fn load_installed_binding_v2(anchor: &[u8;32], id: &str) -> Result<(BindingV2,DeviceIdentity), &'static str> {
    let result = crate::drg_identity_windows::load_binding_v2(anchor,id);
    match &result {
        Ok((binding, _)) => log::trace!("op=vinculo_carregar resultado=ok geracao_local={}", binding.generation()),
        Err(motivo) => hbb_common::throttled_log!(std::time::Duration::from_secs(60), warn, "op=vinculo_carregar resultado=falha motivo={}", motivo),
    }
    result
}
