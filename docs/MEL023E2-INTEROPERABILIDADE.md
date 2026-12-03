# DRGinfo consultoria & suporte
## MEL023E2 v1.5 - Interoperabilidade HTTP e Ed25519

Data: 03/12/2026. Central f7c1bf2; cliente 8a00dd145 + nucleo v1.4.

Teste isolado do codigo real da crate com Central WSGI em loopback, banco SQLite
em memoria e identidades efemeras. Ring e Tokio sao dependencias de desenvolvimento
nas versoes ja presentes no lock da crate. O lock do cliente nao e modificado.

Arquivos: examples/lab_http.rs, tests/lab_http.py, scripts/DRGinfo-MEL023E2-v1.5-interoperabilidade.sh.
A prova Rust e verificada pelo codec Python e pelo dominio Ed25519 do protocolo.
Chaves privadas temporarias nao sao registradas em logs ou Git. O teste nao
comprova autenticacao de desafio HBBS, consumo anti-replay, integracao ao motor
RustDesk ou seguranca de producao. VCPKG e build Windows continuam pendentes.

Rollback: restaurar Cargo.toml e Cargo.lock da crate conforme baseline v1.4;
remover somente os arquivos de teste, script e este documento. Preservar logs.
