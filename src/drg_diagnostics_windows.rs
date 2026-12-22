//! Diagnostico operacional persistente do DRGinfo (Windows). Reaproveita o flexi_logger do hbb_common,
//! grava em diretorio padronizado com nome previsivel por componente e limita o tamanho por rotacao.
//! Qualquer falha aqui devolve false e o chamador mantem o logger padrao; a aplicacao nunca depende do log.

use hbb_common::flexi_logger::{detailed_format, Cleanup, Criterion, FileSpec, Logger, LoggerHandle, Naming, WriteMode};
use std::{path::PathBuf, sync::OnceLock};

static HANDLE: OnceLock<LoggerHandle> = OnceLock::new();
const DIR_SUFFIX: &str = r"DRGinfo\Logs";
const MAX_BYTES: u64 = 8 * 1024 * 1024;
const KEEP_FILES: usize = 10;
const FILTER: &str = "info,webrtc=warn,webrtc_ice=warn,webrtc_sctp=warn,hyper_util=warn,reqwest=warn,rustls=warn";

pub(crate) fn log_dir() -> Option<PathBuf> {
    std::env::var_os("ProgramData").map(|p| PathBuf::from(p).join(DIR_SUFFIX))
}

/// Inicia o registro persistente do processo. Retorna false se o diretorio ou o arquivo nao puderem ser usados.
pub(crate) fn init(component: &str) -> bool {
    let Some(dir) = log_dir() else { return false };
    if std::fs::create_dir_all(&dir).is_err() { return false; }
    let name = if component.is_empty() { "principal" } else { component };
    let spec = FileSpec::default().directory(&dir).basename(name).suffix("log");
    let Ok(logger) = Logger::try_with_str(FILTER) else { return false };
    let Ok(handle) = logger
        .log_to_file(spec)
        .write_mode(WriteMode::Direct)
        .format(detailed_format)
        .rotate(Criterion::Size(MAX_BYTES), Naming::Numbers, Cleanup::KeepLogFiles(KEEP_FILES))
        .start() else { return false };
    let _ = HANDLE.set(handle);
    log::info!(
        "inicio componente={} versao={} commit={} pid={}",
        name,
        env!("CARGO_PKG_VERSION"),
        option_env!("DRG_BUILD_COMMIT").unwrap_or("desconhecido"),
        std::process::id()
    );
    true
}
