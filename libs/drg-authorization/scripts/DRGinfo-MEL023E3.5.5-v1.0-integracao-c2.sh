#!/usr/bin/env bash
# DRGinfo consultoria & suporte - MEL023E3.5.5: adaptador C2 Windows.
set -Eeuo pipefail
umask 077
mkdir -p "$HOME/Downloads"
LOG="$HOME/Downloads/DRGinfo-MEL023E3.5.5-$(date -u +%Y%m%dT%H%M%SZ).log"
exec > >(tee -a "$LOG") 2>&1
fail(){ echo "ABORTADO: $*" >&2; exit 1; }
trap 'rc=$?; echo "===== FIM: status $rc | LOG: $LOG ====="' EXIT
[[ $EUID != 0 ]] || fail 'Execute sem sudo'
cd "$HOME/projetos/drginfo-rustdesk-fork"
[[ $(git rev-parse --short=9 HEAD) == 2fc5cedf5 ]] || fail 'Baseline inesperada'
[[ $(git branch --show-current) == fix/drginfo-windows-startup-diagnostics ]] || fail 'Branch inesperada'
git diff --cached --quiet || fail 'Index ocupado'
[[ $(git diff --name-only) == $'Cargo.toml\nlibs/drg-authorization/src/lib.rs\nsrc/client.rs\nsrc/lib.rs\nsrc/rendezvous_mediator.rs' ]] || fail 'Alteracoes rastreadas inesperadas'
grep -Fq 'drg-c1-lab = []' Cargo.toml || fail 'Feature C1 ausente'
[[ -f src/drg_c1_windows.rs && -f src/drg_provisioning_windows.rs ]] || fail 'Pre-requisitos ausentes'
MOD=src/drg_c2_windows.rs
DOC=docs/MEL023E3.5.5-INTEGRACAO-C2.md
SELF=libs/drg-authorization/scripts/DRGinfo-MEL023E3.5.5-v1.0-integracao-c2.sh
for f in "$MOD" "$DOC" "$SELF"; do [[ ! -e "$f" && ! -L "$f" ]] || fail "Arquivo existente: $f"; done
TMP=$(mktemp -d)
cp -- src/lib.rs "$TMP/lib.rs"
rollback=1
trap 'rc=$?; if ((rollback)); then cp -- "$TMP/lib.rs" src/lib.rs; rm -f -- "$MOD" "$DOC" "$SELF"; echo "Rollback E3.5.5"; fi; rm -rf -- "$TMP"; echo "===== FIM: status $rc | LOG: $LOG ====="' EXIT
cat >> src/lib.rs <<'RS'

// DRGinfo MEL023E3.5.5: negociacao C2 experimental, sem abrir sessoes.
#[cfg(all(target_os = "windows", feature = "drg-c1-lab"))]
mod drg_c2_windows;
RS
cat > "$MOD" <<'RS'
//! Transporte C2 TCP loopback experimental. Nao autoriza sessoes de desktop.
//! O chamador futuro deve fornecer o par previamente vinculado pela Central.
#![allow(dead_code)]
use crate::drg_authorization::{identity::DeviceIdentity, negotiation::Negotiation,
    provisioning::Binding, Operation};
use hbb_common::{config::Config, protobuf::Message as _, rendezvous_proto::*,
    tokio::{net::TcpStream, time::timeout}, Stream};
use std::time::Duration;
use uuid::Uuid;
type Result<T> = std::result::Result<T, String>;
const LIMIT: usize = 4096;
const WAIT: Duration = Duration::from_secs(5);

fn decode_token(msg: RendezvousMessage, prefix: &str) -> Result<Vec<u8>> {
    let token = match msg.union {
        Some(rendezvous_message::Union::Hc(hc)) => hc.token,
        _ => return Err("c2_expected_healthcheck".into()),
    };
    let encoded = token.strip_prefix(prefix).ok_or("c2_invalid_prefix")?;
    if encoded.len() > 4 * ((LIMIT + 2) / 3) { return Err("c2_token_too_large".into()); }
    crate::decode64(encoded).map_err(|_| "c2_invalid_base64".to_owned())
}
async fn read(stream: &mut Stream) -> Result<RendezvousMessage> {
    let bytes = timeout(WAIT, stream.next()).await.map_err(|_| "c2_timeout".to_owned())?
        .ok_or("c2_closed")?.map_err(|_| "c2_receive".to_owned())?;
    if bytes.is_empty() || bytes.len() > LIMIT { return Err("c2_invalid_size".into()); }
    RendezvousMessage::parse_from_bytes(&bytes).map_err(|_| "c2_invalid_protobuf".into())
}
async fn send(stream: &mut Stream, frame: Vec<u8>) -> Result<()> {
    timeout(WAIT, stream.send_bytes(frame.into())).await
        .map_err(|_| "c2_send_timeout".to_owned())?.map_err(|_| "c2_send".to_owned())
}
async fn exchange(binding: &Binding, identity: &DeviceIdentity, hbbs_port: u16,
    central_port: u16, request: Negotiation) -> Result<RendezvousMessage> {
    if !(32000..=32999).contains(&hbbs_port) || !(32000..=32999).contains(&central_port)
        || hbbs_port == central_port { return Err("c2_invalid_lab_ports".into()); }
    binding.check_local(identity, &Config::get_id()).map_err(str::to_owned)?;
    let tcp = timeout(WAIT, TcpStream::connect(("127.0.0.1", hbbs_port))).await
        .map_err(|_| "c2_connect_timeout".to_owned())?.map_err(|_| "c2_connect".to_owned())?;
    let addr = tcp.local_addr().map_err(|_| "c2_local_addr".to_owned())?;
    let mut stream = Stream::from(tcp, addr);
    send(&mut stream, request.challenge_frame()).await?;
    let nonce: [u8;32] = decode_token(read(&mut stream).await?, "DRG23C2:")?
        .try_into().map_err(|_| "c2_invalid_nonce_length".to_owned())?;
    let frame = request.authorize(central_port, nonce, identity, binding.grant_issuer()).await?;
    binding.check_local(identity, &Config::get_id()).map_err(str::to_owned)?;
    send(&mut stream, frame).await?;
    read(&mut stream).await
}

/// Preparar solicitacao. UUID e ID remoto devem vir de cadastro confiavel.
/// Retorno e apenas sinalizacao do laboratorio, nunca prova de admissao D1.
pub(crate) async fn initiate(binding: &Binding, identity: &DeviceIdentity,
    hbbs_port: u16, central_port: u16, target: Uuid, target_id: &str,
    msg: RendezvousMessage) -> Result<RendezvousMessage> {
    if target_id.is_empty() { return Err("c2_empty_target_id".into()); }
    let (operation, session) = match &msg.union {
        Some(rendezvous_message::Union::PunchHoleRequest(p)) if p.id == target_id =>
            (Operation::PunchHole, None),
        Some(rendezvous_message::Union::RequestRelay(r)) if r.id == target_id && r.secure => {
            let id = Uuid::parse_str(&r.uuid).map_err(|_| "c2_invalid_session".to_owned())?;
            if id.is_nil() || id.to_string() != r.uuid { return Err("c2_invalid_session".into()); }
            (Operation::RequestRelay, Some(id))
        }
        _ => return Err("c2_invalid_request".into()),
    };
    let payload = msg.write_to_bytes().map_err(|_| "c2_encode".to_owned())?;
    let req = Negotiation::request(binding.hbbs_audience(), binding.subject(), target, operation, payload)?;
    let reply = exchange(binding, identity, hbbs_port, central_port, req).await?;
    match (&reply.union, session) {
        (Some(rendezvous_message::Union::PunchHoleResponse(_)), None) => Ok(reply),
        (Some(rendezvous_message::Union::RelayResponse(r)), Some(id))
            if r.uuid == id.to_string() && r.refuse_reason.is_empty() => Ok(reply),
        _ => Err("c2_unexpected_reply".into()),
    }
}

/// Decodifica encaminhamento C2. Nao confundir ticket com autenticacao do HBBS.
/// So responde a um solicitante esperado pelo chamador confiavel.
pub(crate) async fn respond(binding: &Binding, identity: &DeviceIdentity,
    hbbs_port: u16, central_port: u16, expected_peer: Uuid,
    forwarded: RendezvousMessage, reply: RendezvousMessage) -> Result<()> {
    let raw = decode_token(forwarded, "DRG23C2F:")?;
    if raw.len() <= 48 || raw.len() > LIMIT || raw[..32] == [0;32]
        || expected_peer.is_nil() || &raw[32..48] != expected_peer.as_bytes() {
        return Err("c2_invalid_forward".into());
    }
    let ticket: [u8;32] = raw[..32].try_into().map_err(|_| "c2_invalid_ticket".to_owned())?;
    let original = RendezvousMessage::parse_from_bytes(&raw[48..])
        .map_err(|_| "c2_invalid_forward_protobuf".to_owned())?;
    let operation = match (&original.union, &reply.union) {
        (Some(rendezvous_message::Union::PunchHole(p)), Some(rendezvous_message::Union::PunchHoleSent(r)))
            if p.socket_addr == r.socket_addr && r.id == binding.rustdesk_id()
                && p.relay_server == r.relay_server => Operation::PunchHole,
        (Some(rendezvous_message::Union::RequestRelay(p)), Some(rendezvous_message::Union::RelayResponse(r)))
            if p.id == binding.rustdesk_id() && p.socket_addr == r.socket_addr && p.uuid == r.uuid
                && p.relay_server == r.relay_server && r.id() == binding.rustdesk_id()
                && p.secure && r.refuse_reason.is_empty() => {
            let id = Uuid::parse_str(&r.uuid).map_err(|_| "c2_invalid_session".to_owned())?;
            if id.is_nil() || id.to_string() != r.uuid { return Err("c2_invalid_session".into()); }
            Operation::RequestRelay
        }
        _ => return Err("c2_response_mismatch".into()),
    };
    let payload = reply.write_to_bytes().map_err(|_| "c2_encode".to_owned())?;
    let req = Negotiation::response(binding.hbbs_audience(), binding.subject(), expected_peer,
        operation, ticket, payload)?;
    let result = exchange(binding, identity, hbbs_port, central_port, req).await?;
    match result.union {
        Some(rendezvous_message::Union::Hc(hc)) if hc.token == "DRG23C2:accepted" => Ok(()),
        _ => Err("c2_response_not_accepted".into()),
    }
}
RS
cat > "$DOC" <<'MD'
# DRGinfo consultoria & suporte — MEL023E3.5.5

## Adaptador C2 Windows experimental

Modulo `src/drg_c2_windows.rs` condicionado a `drg-c1-lab`, reutilizando
Binding, DeviceIdentity e Negotiation. TCP loopback direto, sem proxy, com
framing Stream do hbb_common. Limites de mensagens e tempo, nonce e ticket,
validacao de tipos protobuf, identidade local e correlacao de sessao.
Solicitacoes PunchHoleRequest/RequestRelay e respostas PunchHoleSent/RelayResponse
sao preparadas para um chamador confiavel; nenhuma sessao de desktop e aberta.

## Limites

Nao conecta o modulo a Client::start nem ao ciclo UDP C1 nesta etapa: ambos
continuam fail-closed para sessoes. O bootstrap, a resolucao confiavel UUID/ID
remoto, o despacho de encaminhamentos C2 durante renovacao C1 e D1 sao pendentes.
PunchHoleSent e transporte TCP de resposta ainda nao foram homologados no
servidor; o ACK usado e o contrato observado para RelayResponse. O encaminhamento
C2 e as respostas nao autenticam HBBS criptograficamente. Limite de mensagem
verificado apos leitura pelo Stream; limite de alocacao do codec a revisar.
Nao distribuir ou habilitar em producao. Nenhuma dependencia ou lockfile novo.
Compilacao Windows e testes funcionais pendentes. Nenhuma VPS alterada.

## Inventario e rollback

src/lib.rs, src/drg_c2_windows.rs, este documento e script aplicador.
Rollback local restaura src/lib.rs e remove somente os novos arquivos.
MD
cp -- "$0" "$SELF"
git diff --check -- src/lib.rs
for f in "$MOD" "$DOC" "$SELF"; do if grep -nE '[[:blank:]]+$' "$f"; then fail "Espacos finais: $f"; fi; done
rollback=0
echo '===== MEL023E3.5.5 ADAPTADOR C2 PREPARADO; DESPACHO E WINDOWS PENDENTES ====='
git status --short
