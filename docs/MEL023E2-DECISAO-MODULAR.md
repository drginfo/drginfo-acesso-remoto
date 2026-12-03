# DRGinfo consultoria & suporte
## MEL023E2 - Decisao modular (03/12/2026)

Nucleo de autorizacao em crate Rust independente, sem dependencias de captura,
GTK, GStreamer ou VCPKG. A integracao definitiva utilizara dependencia local
por caminho, sem duplicacao de implementacao. Ate a validacao inicial, o modulo
original e preservado como mecanismo de recuperacao.

Pendencias: interoperabilidade binaria e criptografica com a Central e HBBS/HBBR,
provisionamento de identidade, integracao ao cliente e compilacao Windows.
Compilacao Linux integral bloqueada por VCPKG_ROOT em scrap; compatibilidade
WebM requer tratamento reproduzivel. Nenhuma alteracao em producao.

Rollback antes da integracao: remover somente a nova crate e este documento.
