# DRGinfo — Arquitetura MEL023 (referência única)

Documento de referência para desenvolvedores e assistentes. Descreve o que está implementado, o que está pendente e onde cada parte vive. Os detalhes de cada contrato continuam nos documentos `docs/MEL023E3.*`, que este texto cita sem repetir.

Estado em 08/12/2026. Legenda: **[impl]** implementado e compilado no CI; **[local]** implementado e commitado localmente, sem CI; **[pend]** pendente.

## 1. Responsabilidades

| Componente | Responsabilidade | Repositório |
|---|---|---|
| Central Django | Política de acesso, identidade, provisionamento, aprovação, revogação, auditoria e emissão de grants | `drginfo-central-acesso-remoto` |
| HBBS (rendezvous) | Registro (C1), negociação (C2) e emissão do comprovante D1 assinado com `rs_sk` | `drginfo-rustdesk-server` |
| HBBR (relay) | Admissão bilateral D1 e transporte relay | `drginfo-rustdesk-server` |
| Cliente DRGinfo | Valida autorizações (`rs_pk`, âncora, grants), integra C2/D1 ao motor de conexão | `drginfo-rustdesk-fork` |
| Motor RustDesk | Sessão, vídeo, áudio, clipboard, controle e transferência de arquivos. Não é reconstruído | `drginfo-rustdesk-fork` (núcleo original) |

## 2. Fluxo completo

```mermaid
flowchart TD
    A[Instalação do cliente] --> B[Identidade criptográfica persistente]
    B --> C[Provisionamento autorizado pela Central]
    C --> D[Registro autenticado C1 no HBBS]
    D --> E[Resolução autenticada de UUID dos participantes]
    E --> F[Negociação autorizada C2]
    F --> G{Transporte}
    G -->|direto| H[Punch autenticado C2]
    G -->|relay| I[Comprovante HBBS campo 1000]
    I --> J[Admissão bilateral D1 no HBBR]
    H --> K[Handshake criptográfico vinculado à autorização]
    J --> K
    K --> L[Entrega ao motor RustDesk]
    L --> M[Sessão remota normal]
```

Estado por etapa:

| Etapa | Estado |
|---|---|
| A–E (provisionamento até resolução de UUID) | [impl] com CI aprovado (CI #14, `c7a669191`) |
| F (negociação C2 pelo HBBS) | [impl] no servidor; integração no solicitante [pend] |
| G (seleção de transporte) | [pend] |
| H (punch direto autenticado) | [pend] |
| I (comprovante campo 1000) | Servidor: [local] `42aad7d` (iniciador) e `3d92f13` (receptor). Cliente: [local] `a1bd813fc` (verificação) e `113d2959d` (receptor verifica antes de aceitar) |
| J (admissão D1) | [local] `drg_d1_windows::join` recebe `conn_type` da sessão e entrega o stream (`into_stream`, `b0be98fa6`). Solicitante: `initiator_stream` pronto. Receptor: `admit_responder` pronto, para tarefa própria. **Ainda não chamado pelo motor** [pend] |
| K (handshake bilateral) | [pend] |
| L (entrega ao motor) | [pend]. `Client::start` recusa toda sessão de saída na build `drg-c1-lab`; o stream do D1 ainda não substitui `create_relay` |
| M (sessão remota) | [pend] |

## 3. Contratos

### 3.1 C1 — registro de diretório (ID → UUID)

- Registro assinado pela âncora (`anchor.pub`, Ed25519, domínio `DRGinfo/MEL023/directory/v1\0`). TTL ≤ 60 s.
- v1 por ID RustDesk; v2 por UUID do par com ticket (`directory-subject-request/v1`).
- Código: Central `access_control/directory_v2.py`; cliente `libs/drg-authorization/src/directory_v2.rs`. [impl]

### 3.2 C2 — negociação (quadro DRG24C2)

- Tokens: `DRG24C2:` (desafio com nonce), `DRG24C2F:` (encaminhamento: ticket 32 + UUID do solicitante 16 + protobuf), `DRG24C2:accepted`.
- O grant C2 é emitido pela Central. Cabeçalho de 73 bytes; grant de 265 bytes no offset 105.
- O HBBS encaminha `RequestRelay` ao receptor e confere as duas mensagens antes de publicar o comprovante.
- Código: servidor `src/drg_hbbs_negotiation.rs`, `src/rendezvous_server.rs` (`c2_finish`); cliente `src/drg_c2_windows.rs`. [impl] no receptor; [pend] no solicitante.

### 3.3 Comprovante D1 (campo 1000)

- Formato existente, 146 bytes: magic `DRG23DR\0` (8), audiência do HBBR (16), sessão (16), UUIDs de cada extremidade (16+16), porta do HBBR (2, big-endian), expiração (8, big-endian), assinatura Ed25519 (64) sobre os 82 bytes anteriores.
- Assinado com `rs_sk` do HBBS, a mesma chave cujo par `rs_pk` o cliente já fixa. Nenhuma âncora nova.
- Transporte: campo desconhecido **1000** da `RelayResponse`. Não altera o `.proto` do upstream. Clientes sem suporte ignoram o campo (proto3).
- Entrega: iniciador (na `RelayResponse` de resposta) e receptor (`RelayResponse` enviada ao `responder_addr`). Ambas no servidor. [local] `42aad7d`, `3d92f13`.
- Verificação no cliente: `verify_receipt` (`libs/drg-authorization/src/relay_receipt.rs`) confere magic, tamanho, audiência, sessão, UUIDs na ordem, porta, validade (≤ 20 s) e assinatura com `rs_pk`. Devolve o SHA-256 dos 146 bytes, que é o `receipt_digest` do D1. [local] `a1bd813fc`.
- Separação de domínios: o `id_pk` assinado pelo HBBS começa com `0x0a` (tag protobuf); o comprovante começa com `0x44`, que não inicia mensagem protobuf válida.
- Receptor: `serve_until` aceita a `RelayResponse` com comprovante somente se a sessão coincidir com o `RequestRelay` encaminhado e o comprovante verificar com `rs_pk`. Digest disponível por `verified_digest` (commit `113d2959d`). [local]
- **Pendente:** ligar o digest ao D1 do receptor e do solicitante ao fluxo de relay.

### 3.4 D1 — admissão no relay

- `RelayJoin` (crate `relay_join`), desafio de 73 bytes `DRG24D1\0\x03` + nonce + `receipt_digest`. Estados `DRG24D:waiting` e `DRG24D:ready`.
- Cliente: `src/drg_d1_windows.rs::join` (TCP loopback, portas 32000–32999, sem entrega de stream ao motor). [local]

## 4. Decisões de segurança (sequência)

1. Nenhum transporte não autorizado é liberado. `Client::start` mantém `bail!` na build `drg-c1-lab` até C2 e D1 estarem integrados ao motor.
2. Relay exige D1 bilateral. Uma autorização C2 não substitui o D1.
3. Comprovante só é publicado depois que as duas mensagens C2 casam. Recusa não gera comprovante.
4. O cliente só usa um digest depois de verificá-lo com `rs_pk`. Nunca aceita digest informado sem comprovante.
5. Falha em qualquer etapa encerra a negociação. Não há fallback para o caminho legado.
6. Chave privada `rs_sk` só no servidor.
7. Nenhuma alteração de produção, nenhum merge na branch principal, nenhum force-push, nenhuma release pública.

## 5. Estado real dos commits

| Repositório | Branch | Commit | Estado |
|---|---|---|---|
| Cliente | feature/mel023-windows-lab | `c7a669191` | [impl] CI #14 aprovado (21 min 26 s). Publicado |
| Cliente | feature/mel023-windows-lab | `a0dc2b42c` | [local] documentação de continuidade |
| Cliente | feature/mel023-windows-lab | `a1bd813fc` | [local] verificação do comprovante. **Sem CI** |
| Cliente | feature/mel023-windows-lab | `113d2959d` | [local] receptor verifica o comprovante recebido com rs_pk. **Sem CI** |
| Cliente | feature/mel023-windows-lab | (commit seguinte) | [local] testes de `relay_receipt` na lista obrigatória do CI |
| Cliente | feature/mel023-windows-lab | `3096d4b59`, `b0be98fa6` | [local] solicitante verifica comprovante antes do D1; D1 entrega o stream e aceita `conn_type` da sessão. **Sem CI** |
| Servidor | feature/mel023-authorization | `42aad7d` | [local] comprovante ao iniciador. **Sem CI** |
| Servidor | feature/mel023-authorization | `3d92f13` | [local] comprovante ao receptor. **Sem CI** |
| Central | feature/mel023-central-authorization | `fe22ae6` | [local] sem push, por decisão |

Nota: a aprovação de CI não equivale a homologação funcional. Nenhum cenário foi executado na VM win11-teste-01.

## 6. Ambientes

| Ambiente | Uso |
|---|---|
| Notebook DRG-002 (Debian, Python 3.14) | Testes Django da Central, push, execução dos cenários de laboratório |
| Venv oficial | `/home/daniel/projetos/drginfo-central-acesso-remoto/.venv-mel023e` |
| Sandbox do assistente | Edição, commits locais e documentação. Não compila Rust nem executa testes Django |
| VM win11-teste-01 (IP 192.168.122.60) | Homologação funcional. Execução pelo operador |

Remotos: o `origin` do cliente aponta para `drginfo/drginfo-acesso-remoto` e é o destino de publicação. O `origin` do servidor ainda aponta para o upstream do RustDesk: **não publicar nele**. Central sem push.

## 7. Critérios de aceite

- CI verde do workflow `DRGinfo MEL023 Windows x64 LAB` no commit a ser homologado.
- Testes unitários de `relay_receipt` incluídos na lista obrigatória do job `authorization-crate` (pendente).
- Cenários da VM: instalação limpa, provisionamento, registro e reconexão após reinício, acesso direto autorizado, acesso relay autorizado, recusa de não autorizado, revogação, transferência de arquivos, atualização e rollback.
- Nenhum cenário marcado como homologado sem evidência de execução.

## 8. Compilação, homologação e rollback

- Compilação: commit local; push pelo notebook; CI no GitHub Actions. Não repetir a execução de um commit já aprovado.
- Homologação: operador na VM, com scripts a preparar (bloco C/F da diretriz).
- Rollback: reverter somente os commits da etapa, sem `reset --hard` nem `clean` global. Locks do git são movidos para quarentena em `.git/`, nunca apagados.

## 9. Pendências abertas

2. Ligar `digest_from_relay_response` e `join` ao fluxo de relay do solicitante.
3. Integrar `drg_c2_windows` ao `Client::start` (bloco C) e ao motor de conexão, mantendo o bloqueio até lá.
4. Handshake criptográfico bilateral vinculado à autorização (bloco K).
5. Bloqueio explícito de WebRTC e demais transportes não integrados.
6. ~~Incluir testes de `relay_receipt` na lista obrigatória do CI~~ (feito, commit seguinte a `113d2959d`).
7. Build Windows x64 completo e instalador NSIS rev3 (bloco E).
8. Homologação na VM (bloco F).
