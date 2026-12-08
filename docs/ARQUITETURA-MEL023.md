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
| J (admissão D1) | Solicitante: `initiator_stream` entregue ao motor pelo `lab_relay_start` (`9edb5f820`). Receptor: admissão em tarefa própria (`spawn_admission`, `f2f37a886`), com `conn_type` e endereço do iniciador do comprovante; entrega por `create_admitted_connection`. [local] Sem CI |
| K (handshake bilateral) | Solicitante: identidade do par verificada com `rs_pk` antes do handshake, ID igual ao alvo autorizado, e chave negociada igual à identidade verificada; sem fallback (`9edb5f820`). Receptor: handshake seguro obrigatório em `create_tcp_connection` (`secure = true`). [local] Sem CI. **Risco residual:** o handshake não identifica o controlador; o vínculo do iniciador vem do D1 (grant e desafio assinado) |
| L (entrega ao motor) | Solicitante e receptor integrados ao motor na build `drg-c1-lab`, somente pelo relay C2+D1. Direto, WebRTC e relay legado seguem com `bail!` (`9edb5f820`, `f2f37a886`). [local] Sem CI |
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
- Cliente: `src/drg_d1_windows.rs::join` (TCP loopback, portas 32000–32999). Entrega o stream admitido por `into_stream`. [local] `b0be98fa6`.
- Solicitante: `lab_relay_start` (`src/client.rs`) chama C2 (`initiate`), `initiator_stream` (D1) e exige handshake vinculado. [local] `9edb5f820`.
- Receptor: `serve_until` recebe a `RelayResponse` com comprovante, valida-o com `accept_receipt` e consome a sessão (uso único). A admissão D1 roda em `spawn_admission` (tarefa própria) e o stream vai a `create_admitted_connection` (`src/server.rs`). [local] `f2f37a886`.
- `conn_type` do comprovante vem do `RequestRelay` autorizado pelo C2 (`expect_receipt`). Só `DEFAULT_CONN` e `FILE_TRANSFER` são aceitos; qualquer outro é recusado.

### 3.5 Endereço do participante (socket_addr)

- Fonte: o HBBS, a partir da origem autenticada do `RelayResponse` do iniciador (`auth.origin.addr`). O servidor envia `socket_addr = AddrMangle(origem)` no aviso ao receptor. Mesmo significado de `socket_addr` no `PunchHoleSent`. [local] servidor `c0c662e`.
- Uso: `create_tcp_connection` (whitelist e limite de conexões não autorizadas) recebe esse endereço. Não há valor padrão nem endereço do relay como substituto. Se o campo estiver vazio, porta 0 ou não especificado, o receptor recusa a admissão.
- Nenhum campo novo de protocolo. O endereço não é coberto pelo comprovante D1 (o comprovante fixa sessão, UUIDs, porta e validade). O aviso chega pelo canal de registro do HBBS, o mesmo que já entrega o `DRG24C2F`. **Risco residual a verificar na homologação:** um agente de rede capaz de falsificar datagramas ao receptor poderia alterar o endereço. Esse risco é aceito até a homologação, mas não é aceito para produção sem verificação.

## 4. Decisões de segurança (sequência)

1. Na build `drg-c1-lab`, `Client::start` libera somente o relay C2+D1 (`lab_relay_start`). Direto, WebRTC e relay legado seguem bloqueados (fail-closed).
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
| Cliente | feature/mel023-windows-lab | `9edb5f820` | [local] solicitante integrado ao motor (`lab_relay_start`); `bail!` mantido nos demais transportes. **Sem CI** |
| Cliente | feature/mel023-windows-lab | `f2f37a886` | [local] receptor: admissão D1 em tarefa própria, `conn_type` e endereço do comprovante, entrega ao motor. **Sem CI** |
| Servidor | feature/mel023-authorization | `42aad7d` | [local] comprovante ao iniciador. **Sem CI** |
| Servidor | feature/mel023-authorization | `3d92f13` | [local] comprovante ao receptor. **Sem CI** |
| Servidor | feature/mel023-authorization | `c0c662e` | [local] aviso ao receptor leva `socket_addr` do iniciador (AddrMangle). **Sem CI** |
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

1. Compilação e CI das alterações `9edb5f820`, `f2f37a886` e `c0c662e`. Push somente após autorização; não compilado no sandbox.
2. Risco residual do endereço do iniciador (seção 3.5) e do handshake do receptor (seção K): validar na VM.
3. Build Windows x64 completo e instalador NSIS rev3 (bloco E). **Não preparado nesta rodada:** o repositório não tem script NSIS nem layout de instalação definido. Depende do modelo de serviço e dos caminhos de instalação, que devem ser definidos antes do script.
4. Homologação na VM win11-teste-01 (bloco F).
5. Bloqueio explícito de WebRTC e demais transportes: mantido por `lab_relay_start` (fail-closed) e pelo `bail!` dos demais caminhos.
