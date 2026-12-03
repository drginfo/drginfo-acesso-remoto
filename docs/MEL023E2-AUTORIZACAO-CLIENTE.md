# DRGinfo consultoria & suporte
## MEL023E2 - Autorizacao do cliente Rust

Data: 03/12/2026.

### Implementacao

- Contexto binario conforme MEL023A/B.
- Operacoes de registro, negociacao e relay.
- Hashes SHA-256 conforme C1, C2 e D.
- Adaptador HTTP para Central MEL023E1.
- Validacao de contexto, assinatura e expiracao.
- Sem redirecionamento HTTP ou proxy.
- Resposta limitada a 4096 bytes.
- Sem dependencia nova no Cargo.

### Arquivos

- src/drg_authorization.rs
- src/lib.rs
- docs/MEL023E2-AUTORIZACAO-CLIENTE.md

### Restricoes

Modulo experimental, exclusivamente loopback.

O assinador do dispositivo e o verificador da Central
devem ser fornecidos pela camada de identidade confiavel.

Provisionamento de chaves, armazenamento seguro,
integracao aos sockets HBBS/HBBR e homologacao
fim a fim permanecem pendentes.

Nenhum fluxo existente de conexao foi alterado.
Nenhuma implantacao em producao.

### Recuperacao

Baseline Git: 8a00dd145.
Reverter exclusivamente os arquivos desta etapa.
