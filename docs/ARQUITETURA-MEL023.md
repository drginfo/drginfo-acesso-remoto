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
| K (handshake bilateral) | Solicitante: identidade do par verificada com `rs_pk` antes do handshake; ID igual ao alvo autorizado; chave negociada igual à identidade verificada; sem fallback. Receptor: handshake seguro obrigatório; login recusado se `my_id` diferir do ID autorizado no comprovante (`expected_peer_id`, `ConnectionMeta`). [local] Sem CI. **Pendente:** prova de posse da chave de identidade do controlador (seção 9, item 2) |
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

- Formato v2, 197 bytes: magic `DRG24DR\0` (8), audiência do HBBR (16), sessão (16), UUIDs de cada extremidade (16+16), porta do HBBR (2, big-endian), expiração (8, big-endian), família do endereço do iniciador (1: 4 ou 6), endereço do iniciador em IPv6, com IPv4 mapeado (16), porta do iniciador (2), SHA-256 do ID RustDesk do iniciador (32), assinatura Ed25519 (64) sobre os 133 bytes anteriores.
- A versão v1 (`DRG23DR`, 146 bytes) foi substituída. Não há cliente implantado com ela, e o magic novo impede que um cliente antigo aceite o formato novo por engano.
- Assinado com `rs_sk` do HBBS, a mesma chave cujo par `rs_pk` o cliente já fixa. Nenhuma âncora nova.
- Transporte: campo desconhecido **1000** da `RelayResponse`. Não altera o `.proto` do upstream. Clientes sem suporte ignoram o campo (proto3).
- Entrega: iniciador (na `RelayResponse` de resposta) e receptor (`RelayResponse` enviada ao `responder_addr`). Servidor: `42aad7d`, `3d92f13`; formato v2 `c0c662e` e a seguir.
- Verificação no cliente: `verify_receipt` (`libs/drg-authorization/src/relay_receipt.rs`) confere magic, tamanho, audiência, sessão, UUIDs na ordem, porta, validade (≤ 20 s) e assinatura com `rs_pk`. Só então decodifica endereço e digest do ID e devolve `Verified { digest, initiator_addr, initiator_id_digest }`. O `digest` é o `receipt_digest` do D1.
- Separação de domínios: o `id_pk` assinado pelo HBBS começa com `0x0a` (tag protobuf); o comprovante começa com `0x44`, que não inicia mensagem protobuf válida.
- Receptor (`accept_receipt`): exige sessão igual ao `RequestRelay` encaminhado; o ID do aviso precisa ter o digest assinado no comprovante; o endereço do aviso precisa coincidir com o endereço assinado. Se qualquer verificação falhar, a admissão não ocorre. O comprovante é de uso único.

### 3.4 D1 — admissão no relay

- `RelayJoin` (crate `relay_join`), desafio de 73 bytes `DRG24D1\0\x03` + nonce + `receipt_digest`. Estados `DRG24D:waiting` e `DRG24D:ready`.
- Cliente: `src/drg_d1_windows.rs::join` (TCP loopback, portas 32000–32999). Entrega o stream admitido por `into_stream`. [local] `b0be98fa6`.
- Solicitante: `lab_relay_start` (`src/client.rs`) chama C2 (`initiate`), `initiator_stream` (D1) e exige handshake vinculado. [local] `9edb5f820`.
- Receptor: `serve_until` recebe a `RelayResponse` com comprovante, valida-o com `accept_receipt` e consome a sessão (uso único). A admissão D1 roda em `spawn_admission` (tarefa própria) e o stream vai a `create_admitted_connection` (`src/server.rs`). [local] `f2f37a886`.
- `conn_type` do comprovante vem do `RequestRelay` autorizado pelo C2 (`expect_receipt`). Só `DEFAULT_CONN` e `FILE_TRANSFER` são aceitos; qualquer outro é recusado.

### 3.5 Endereço e identidade do iniciador no receptor

- O endereço do iniciador e o digest do seu ID RustDesk entram **no corpo assinado do comprovante** (seção 3.3). Ambos vêm do HBBS: o endereço é a origem autenticada do `RelayResponse` do iniciador (`auth.origin.addr`), e o ID é o `auth.target_id` autorizado pelo C2. [local] servidor `c0c662e` e seguinte.
- O cliente do receptor usa esses valores somente depois de verificar a assinatura com `rs_pk`. O campo `socket_addr` e o campo `id` do aviso são apenas conferidos contra o comprovante; divergência recusa a admissão.
- Uso: `create_tcp_connection` (whitelist e limite de conexões não autorizadas) recebe o endereço autenticado. Não há valor padrão nem endereço do relay como substituto.
- Nenhum campo de protocolo novo além do comprovante v2. Porta 0, endereço não especificado ou família inválida são recusados.
- Confiança: a cadeia é a mesma do comprovante (`rs_pk`), sem autoridade nova.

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

1. CI das alterações posteriores a `23e1df23c` (comprovante v2, verificação de endereço e ID, login pelo ID autorizado e lista de testes). Aguarda push autorizado; não compilado no sandbox.
2. **Prova de posse da chave do controlador: não implementada.** Hoje o vínculo é: ID autorizado no comprovante assinado pelo HBBS, login com `my_id` igual a esse ID, e grant por conexão emitido pela Central para o UUID do iniciador. Falta confirmar que a admissão D1 exige prova criptográfica feita com a chave do dispositivo (desafio assinado). Se não exigir, implementar antes de homologar. Não considerar concluído sem essa verificação.
3. Build Windows x64 completo e instalador NSIS rev3 (bloco E). **Não preparado:** o repositório não tem script NSIS nem layout de instalação definido.
4. Homologação na VM win11-teste-01 (bloco F).
5. Bloqueio de WebRTC e demais transportes: mantido por `lab_relay_start` (fail-closed) e pelo `bail!` dos demais caminhos. A conexão direta autorizada continua no escopo final da MEL023.

## Aplicativo de laboratório e instalador de homologação (08/12/2026)

- **Artefato do aplicativo:** workflow `drginfo-mel023-windows-app.yml` gera `rustdesk-unsigned-windows-x86_64` a partir de `de54eb910` (push na branch de laboratório; `workflow_dispatch` só existe quando o arquivo está na branch padrão).
- **Restrição de alvos:** entrada `windows-x64-only` no reutilizável `drginfo-build-windows.yml` (padrão `false`). O wrapper MEL023 passa `true`: ARM64 Windows, Linux e Android não rodam. Nenhum job depende dos jobs Linux e Android.
- **Instalador:** o script `scripts/drg-compilar-instalador-windows-mel023.sh` valida o build, cria `software.zip` com a raiz na pasta do executável, grava o SHA-256 em `Executar-Cliente.ps1` e chama o `makensis`. Não inclui motor 1.5.3, chaves, vínculos nem identidades.
- **Estado persistente:** a identidade e o vínculo ficam em `ProgramData` (`DRGinfo\MEL023\lab`). O desinstalador remove só o diretório de instalação; reinstalar não apaga o estado.
- **Laboratório:** os HBBS/HBBR novos são escolhidos por `MEL_BIN_DIR` no script de etapa A. Sem a variável, o comportamento anterior (`build-etapa-a`) é mantido.
- **Procedimento de homologação:** `claude/homologacao-instalador-mel023-2026-12-08.md` (Project).
- **Instalador de laboratório gerado (08/12/2026):** NSIS v3.13-1 no DRG-002, 38.834.575 bytes, SHA-256 do instalador `a6f1a6f5343ff8608b7105e214fa9a7cef39742bc8838d135a6b2ee37457298b`. O hash do `software.zip` interno (`bca59f94…f934`) é outro valor e não identifica o instalador.
- **Segundo cliente de laboratório:** identidade gerada na própria máquina (LocalSystem, DRG_C1_LAB_PROVISION), chave aprovada fora de banda pelo administrador e vínculo emitido por aprovação MFA. Procedimento em `claude/homologacao-instalador-mel023-2026-12-08.md`, seção 7.
- **Limite do laboratório (08/12/2026, atualizado):** o gate C1 aceita loopback e a lista explícita de IPs de laboratório em `DRG_MEL023C1_SOURCE_IP` (lista separada por vírgula, sem teto de quantidade, cada IP validado na faixa `192.168.122.x`). A etapa A repassa essa lista ao HBBS. Commits `c9effa3`, `cb8695b` e `1a85802`. A exigência de um único IP foi superada pela decisão D-1.
- **Origem dos discos das VMs de teste:** matriz `win11-base-20261206.qcow2` somente leitura; derivados por `qemu-img -b`; rollback por cópia de arquivos, sem duplicar a base.

## Escalabilidade: NAT corporativo e controles de origem (08/12/2026)

Implementacao: servidor `c9effa3`, `7a54bdf`, `cb8695b` (repositorio `drginfo-rustdesk-server`). Compilacao: pendente (uma unica compilacao HBBS/HBBR). Testes automatizados do servidor: pendentes de execucao no DRG-002 (`cargo test`).

Principio: o IP de origem nunca identifica uma maquina. Identidade continua sendo UUID, Ed25519, prova de posse, vinculo assinado e concessao individual. O IP e controle de rede, auditoria e protecao de infraestrutura.

Controles de origem e taxa no registro C1 (HBBS):

| Controle | Chave | Limite | Efeito com NAT |
|---|---|---|---|
| Lista de IPs de laboratorio (`DRG_MEL023C1_SOURCE_IP`) | IP | Lista explicita, sem teto de quantidade, cada IP validado na faixa do laboratorio | Restricao de laboratorio, nao de identidade |
| Teto agregado por IP | IP | 600 registros por 60 s | Limita abuso por IDs falsos sem afetar um NAT legitimo |
| Taxa por dispositivo | IP + ID | 30 registros por 60 s | Maquinas do mesmo NAT nao disputam orcamento |
| IDs distintos por IP/dia | IP | 1000 | Protecao contra enumeracao; nao limita o numero de dispositivos legitimos |
| Memoria | Mapas de taxa e de IPs | Limpeza acima de 50 mil entradas; chaves novas recusadas acima de 200 mil (fail-closed) | Crescimento de memoria limitado |

Controles fora do registro:

- Central, limite por IP (`IP_LIMIT` 600/min) e por agente (`AGENT_LIMIT` 60/min): o primeiro e teto de rede; o segundo e o controle de identidade.
- HBBR, blacklist por IP (`blacklist.txt`): afeta todo o NAT. Pendencia de producao P-10: em producao, bloqueio por dispositivo no Central.
- Central, limite global de login (100 tentativas/15 min): nao depende de IP. Pendencia de producao P-11.

Central (`drginfo-central-acesso-remoto`): `DRG_MEL023_LAB_CLIENT_IP` aceita lista explicita sem teto de quantidade; cada IP validado como IPv4 privado (commit `34f1552`, `1a85802`).

Etapa A (`scripts/mel023/drg-mel023-etapa-a.sh`): sem dependencia circular. Servicos sobem antes de qualquer espera. Dispositivo ausente e cadastrado sem vinculo. A chave publica do cliente entra por arquivo entregue fora de banda; o vinculo so e emitido com operacao 0 do operador (commit `222430b`).

Cenario de IP compartilhado em VM: pendente. Depende de gateway NAT de laboratorio (decisao D-5), que nao sera criado agora. Antes, a homologacao funcional dos dois clientes Windows com a infraestrutura libvirt existente.

## Mobilidade, NAT e autorização: consolidação (08/12/2026)

Princípio: identidade, vínculo e autorização não dependem de IP. O IP entra apenas como controle de rede, auditoria e proteção de infraestrutura.

Independência da rede (verificada no código):

- Registros assinados (vínculo, autorização e concessão) não contêm IP. Campos: ID, chave pública, organização, geração e validade.
- A concessão v2 é emitida pela Central (`issue_v2`), que chama `locked(ids)`. Essa função recusa identidade revogada. Concessão válida por até 30 s.
- O comprovante D1 carrega o endereço do iniciador. Mudança de rede torna o comprovante antigo incompatível: ele não é reaproveitado, e uma nova negociação é obrigatória (requisitos 14 e 15).
- Upstream: mudança de IP com a mesma chave pública não causa `UUID_MISMATCH`. `IP_CHANGES` só registra a mudança, não bloqueia.

Bloqueios, separados por natureza:

| Mecanismo | Escopo | Uso |
|---|---|---|
| Revogação de identidade (`revoke`, `revoked_at`) | Dispositivo | Administrativo. Não grava IP em nenhuma lista. Outros dispositivos do mesmo NAT não são afetados |
| `BLOCKLIST` do HBBR (`blocklist.txt`) | IP | Emergencial, por arquivo. Recusa conexão do IP inteiro. Afeta todo o NAT |
| `BLACKLIST` do HBBR (`blacklist.txt`) | IP | Emergencial, por arquivo. Reduz a velocidade do IP |
| `IP_BLOCKER` do HBBS | IP + ID e IP agregado | Limites de registro (ver abaixo) |
| `IP_LIMIT` e `AGENT_LIMIT` da Central | IP e agente | Teto de rede e controle de identidade por agente |
| Login web | Global e usuário | Não depende de IP. Global: pendência P-11 |
| Restrição de IP no cliente Windows | Laboratório | Somente o host do HBBS de laboratório (`check_lab_hbbs_host`). Nenhuma restrição permanente de IP do cliente |

Limites de registro no HBBS (configuráveis e validados, commit `c660e6f`; compilados e testados no commit corretivo `1547e1305`, ver a seção final):

| Variável | Padrão | Faixa | Efeito |
|---|---|---|---|
| `DRG_MEL023C1_RATE_DEVICE` | 30 | 1 a 1000 | Registros por dispositivo (IP\|ID) na janela de 60 s |
| `DRG_MEL023C1_RATE_IP` | 600 | 1 a 100000 | Registros agregados por IP na janela de 60 s. Limita IDs falsos |
| `DRG_MEL023C1_IDS_PER_IP_DAY` | 1000 | 1 a 1000000 | IDs distintos por IP por dia. Protege contra enumeração |

Valor inválido recusa o registro (fail-closed). Limites de memória (50 mil, 200 mil e 50 mil entradas) são limites de engenharia, não de política.

Lista de IPs de laboratório (`DRG_MEL023C1_SOURCE_IP` e `DRG_MEL023_LAB_CLIENT_IP`): restrição do ambiente experimental, não exigência da arquitetura de produção. Sem teto de quantidade. Cada IP validado.

Pendência de integração: `issue_v2` ainda não tem rota HTTP. O caminho de produção depende de P-02 e P-03.

## Verificação do servidor MEL023 (08/12/2026, commit 1547e1305)

Comprovado por hash no notebook DRG-002:

- **Commit do servidor:** `1547e1305c452d0e804faec17b47bf1464c7dcf6`. É o corretivo sobre `c660e6f`: a listagem administrativa `ip-blocker` lia a forma antiga de `IP_BLOCKER`, o que causava E0609 e E0616 na compilação. A correção muda só essa listagem.
- **Compilação única:** tentativa 1, em 2026-12-08T21:12:07Z, 2 min 28 s, Rust 1.100.1, `cargo build --locked`.
- **Binários** em `build-1547e1305-t1/debug`: HBBS `1d868f9dd9dec187c2353b4f64d564da06f5e46a92fd435f417a13df752c25b5`; HBBR `15a279efe7299f66597657e17519c23c5b437ab81bbff196e59b695bd1a9d544`. `Cargo.lock`: `cc121631f7596d4662a638cccde70b63a403a227d3c68c82da001bd021c83365`.
- **Binários anteriores** preservados: `build-e28f2bbd0-t1`, `build-26d1f69f7-t1` e `build-etapa-a`.

Relatado pelo operador (os logs não estão no ambiente de documentação):

- `reg_rate_tests`: 7 de 7 aprovados.
- `lab_source_tests`: 5 de 5 aprovados.
- Central Django (`DRG_TEST=1`, perfil `settings_mel023v2_lab`): 15 de 15 aprovados.
- Total: 27 testes, zero falhas.

Limite: os testes são de unidade. Não substituem a homologação funcional de C1, C2 e D1 com dois clientes.

**Configuração de laboratório propagada pela etapa A:**

- Central: `DRG_MEL023_LAB_CLIENT_IP` (lista de IPs de cliente).
- HBBS: `DRG_MEL023C1_SOURCE_IP` (mesma lista) e `DRG_MEL023C1_BINDINGS` (pares chave pública→ID, um por dispositivo).

**Segundo cliente:** domínio com overlay novo da matriz, UUID, MAC, NVRAM e TPM próprios, e identidade gerada na própria máquina. Os scripts `preparar-cliente-2.sh` e `subir-laboratorio-dois-clientes.sh` ficam no notebook, fora do repositório (pendência P-12).

**Pendências que continuam abertas:** P-02 (rota HTTP de `issue_v2`), P-03 (enrolamento com prova de posse e MFA), P-10 (bloqueio por IP no HBBR em produção) e P-11 (limite global de login).
