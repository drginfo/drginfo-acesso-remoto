//! DRGinfo producao (Windows): codigo de associacao de uso unico, entregue ao servico.
//! Entrada: `associacao.pendente`, criada pelo instalador elevado em Program Files (diretorio sem escrita
//! para usuarios comuns) ja com DACL protegida SYSTEM/Administradores. Em repouso: blob DPAPI do LocalSystem em `associacao.dpapi`, ACL SYSTEM.
//! Ciclo: importar (texto -> blob; apaga a entrada) -> usar (ensure_operational) -> descartar (somente
//! depois do subject persistido). Nunca registra o codigo, nunca o recebe por argumento de linha de comando.
use crate::drg_identity_windows::{lock_private_dir, lock_private_file, open_local, seal_local};
use std::io::ErrorKind;

const DIR: &str = r"C:\ProgramData\DRGinfo\Acesso";
const STAGED: &str = r"C:\Program Files\DRGinfo\Associacao\associacao.pendente";
const BLOB: &str = r"C:\ProgramData\DRGinfo\Acesso\associacao.dpapi";
const MIN_LEN: usize = 8;
const MAX_LEN: usize = 128;

/// Formato minimo: ASCII imprimivel sem espacos, com tamanho limitado. A normalizacao canonica e feita pela Central.
fn validate(code: &str) -> Result<(), &'static str> {
    if !(MIN_LEN..=MAX_LEN).contains(&code.len()) || !code.bytes().all(|b| b.is_ascii_graphic()) {
        return Err("association_code_invalid");
    }
    Ok(())
}

/// Importa a entrada do instalador para o blob DPAPI e remove o texto em claro.
fn import_staged() -> Result<(), &'static str> {
    let raw = match std::fs::read(STAGED) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
        Err(_) => return Err("association_staged_unreadable"),
    };
    let text = std::str::from_utf8(&raw).map_err(|_| "association_code_invalid")?.trim();
    validate(text)?;
    lock_private_dir(DIR)?;
    let sealed = seal_local(text.as_bytes())?;
    std::fs::write(BLOB, &sealed).map_err(|_| "association_blob_write_failed")?;
    lock_private_file(BLOB)?;
    // So apaga a entrada depois que o blob protegido existe: o codigo nunca se perde.
    std::fs::remove_file(STAGED).map_err(|_| "association_staged_remove_failed")?;
    Ok(())
}

/// Carrega o codigo pendente: importa a entrada, se houver, e abre o blob. Ok(None) se nao houver codigo.
pub(crate) fn load_or_import() -> Result<Option<String>, &'static str> {
    import_staged()?;
    let sealed = match std::fs::read(BLOB) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err("association_blob_unreadable"),
    };
    let plain = open_local(&sealed)?;
    let code = String::from_utf8(plain).map_err(|_| "association_blob_invalid")?;
    validate(&code)?;
    Ok(Some(code))
}

/// Remove a entrada e o blob. Idempotente. Chamado somente depois do subject persistido.
pub(crate) fn discard_code() -> Result<(), &'static str> {
    for path in [STAGED, BLOB] {
        match std::fs::remove_file(path) {
            Ok(()) => {}
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(_) => return Err("association_discard_failed"),
        }
    }
    Ok(())
}
