//! DRGinfo producao (Windows): gate operacional fail-closed.
//!
//! Substitui o rendezvous upstream no Windows de producao (ver RendezvousMediator::start_all).
//! Ciclo: verifica identidade, associacao, subject e vinculo pela ancora oficial (ensure_operational).
//! Somente com o vinculo verificado inicia o registro C1 autenticado no HBBS oficial, que atende
//! C2/D1 do receptor. Cada operacao remota continua exigindo concessao da Central (aprovacao com
//! MFA, expiracao e revogacao) e admissao D1 no HBBR. Sem vinculo, nada e registrado nem aceito.
use hbb_common::{config::Config, log, tokio};
use std::time::Duration;

/// Intervalo de nova verificacao quando a associacao ou o vinculo nao estao disponiveis.
const CHECK_INTERVAL: Duration = Duration::from_secs(300);
/// Espera antes de restabelecer um registro interrompido (rede, HBBS ou Central).
const RETRY_INTERVAL: Duration = Duration::from_secs(30);

pub(crate) async fn run(server: crate::server::ServerPtr) {
    log::info!("op=producao_iniciar resultado=ok");
    loop {
        // ensure_operational usa Win32 e cliente HTTP bloqueante: roda fora do runtime assincrono.
        let rid = Config::get_id();
        let state = tokio::task::spawn_blocking(move || {
            // Codigo protegido por ACL SYSTEM e DPAPI. Ausente = associacao ainda nao iniciada (fail-closed).
            let code = crate::drg_association_code_windows::load_or_import()?;
            crate::drg_onboarding_windows::ensure_operational(&rid, code.as_deref())
        }).await;
        match state {
            Ok(Ok(())) => {
                log::info!("DRGinfo producao: vinculo verificado; registro autorizado no servidor oficial.");
                let anchor = crate::drg_enrolment_v2_windows::ANCHOR;
                if let Err(code) = crate::drg_c1_windows::run_production(&server, anchor).await {
                    log::warn!("DRGinfo producao: registro interrompido ({code}). Acesso remoto bloqueado ate a reconexao.");
                }
                tokio::time::sleep(RETRY_INTERVAL).await;
                continue;
            }
            Ok(Err(code)) => log::warn!("DRGinfo producao: acesso remoto bloqueado ({code})."),
            Err(_) => log::error!("DRGinfo producao: verificacao interrompida. Acesso remoto bloqueado."),
        }
        tokio::time::sleep(CHECK_INTERVAL).await;
    }
}
