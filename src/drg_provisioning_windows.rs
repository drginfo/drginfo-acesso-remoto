//! Vinculacao experimental; nao ativada no servico nem no IPC.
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
