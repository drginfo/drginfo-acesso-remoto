//! DRGinfo MEL023: auditoria v2 do dispositivo. Assina o registro com a chave do dispositivo e o
//! vinculo vigente. Sem vinculo, nao ha envio: fail-closed, sem rota legada.

#[cfg(target_os = "windows")]
pub(crate) fn audit_envelope(kind: &str, record: serde_json::Value) -> Option<(String, serde_json::Value)> {
    use crate::drg_authorization::{audit_v2, grant_v2_wire::BindingRef};
    use hbb_common::config::Config;
    let (binding, identity) = crate::drg_identity_windows::load_binding_v2(
        &crate::drg_enrolment_v2_windows::ANCHOR, &Config::get_id()).ok()?;
    let binding_ref = BindingRef::new(binding.generation(), *binding.digest()).ok()?;
    let occurred = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok()?.as_secs();
    let body = audit_v2::envelope(&identity, binding.subject(), binding_ref, uuid::Uuid::new_v4(),
        occurred, kind, &record).ok()?;
    Some((audit_v2::PRODUCTION_AUDIT_URL.to_owned(), body))
}

#[cfg(not(target_os = "windows"))]
pub(crate) fn audit_envelope(_kind: &str, _record: serde_json::Value) -> Option<(String, serde_json::Value)> {
    None
}
