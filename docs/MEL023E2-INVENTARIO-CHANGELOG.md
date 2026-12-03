# DRGinfo consultoria & suporte
## MEL023E2 — Inventario e changelog (03/12/2026)

- v1.1–1.3: dependencias nativas e compatibilidade WebM; build Linux integral bloqueado por VCPKG_ROOT.
- v1.4: crate independente compilada (13,95 s); evidencia: evidencias/DRGinfo-MEL023E2-v1.4-20261203T194934Z.log.
- v1.5: interoperabilidade HTTP Rust/Django e Ed25519 aprovada; evidencia: evidencias/DRGinfo-MEL023E2-v1.5-20261203T195426Z.log. Central: f7c1bf2.
- v1.6: dependencia local no manifesto principal; modulo cliente reexporta a crate; grafo Cargo resolvido com lock, sem compilacao integral.

### Inventario
- libs/drg-authorization/src/lib.rs: unica implementacao.
- libs/drg-authorization/Cargo.toml e Cargo.lock: workspace e lock independentes.
- libs/drg-authorization/examples/lab_http.rs e tests/lab_http.py: homologacao.
- libs/drg-authorization/scripts/: procedimentos Bash preservados.
- Cargo.toml, Cargo.lock, src/lib.rs e src/drg_authorization.rs: integracao estrutural.
- docs/evidencias/: logs de aprovacao v1.4/v1.5.

### Limites
Sem novos testes funcionais, build Windows, build Linux integral ou deploy.
Identidade real, desafio autenticado, integracao HBBS/HBBR e seguranca de producao continuam pendentes. O adaptador HTTP continua restrito ao laboratorio.
Rollback apos checkpoint: git revert do commit de consolidacao, mediante revisao.
