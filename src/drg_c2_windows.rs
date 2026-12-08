//! Transporte C2 TCP loopback experimental. Nao autoriza sessoes de desktop.
//! O chamador futuro deve fornecer o par previamente vinculado pela Central.
#![allow(dead_code)]
use crate::drg_authorization::{directory_v2, grant_v2_wire::{self as wire_v2, BindingRef, GRANT_LEN},
    identity::DeviceIdentity, negotiation::Negotiation, provisioning_v2::BindingV2 as Binding, Operation};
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
/// Deslocamento do grant no quadro C2: cabecalho (73 bytes) + nonce (32 bytes).
const GRANT_AT: usize = 105;

/// Host de laboratorio do C2. Reaproveita DRG_C1_LAB_HBBS_HOST do C1 (padrao loopback),
/// mas aceita somente a lista exata: loopback e 192.168.122.1. Nunca a sub-rede inteira.
fn lab_host() -> Result<std::net::IpAddr> {
    let raw = std::env::var("DRG_C1_LAB_HBBS_HOST").unwrap_or_else(|_| "127.0.0.1".to_owned());
    crate::drg_authorization::lab_endpoint::check_lab_endpoint(&raw).map_err(str::to_owned)
}

async fn exchange(binding: &Binding, identity: &DeviceIdentity, host: std::net::IpAddr, hbbs_port: u16,
    central_port: u16, request: Negotiation, expected_target: BindingRef) -> Result<RendezvousMessage> {
    if !(32000..=32999).contains(&hbbs_port) || !(32000..=32999).contains(&central_port)
        || hbbs_port == central_port { return Err("c2_invalid_lab_ports".into()); }
    binding.check_local(identity, &Config::get_id(), wall()?).map_err(str::to_owned)?;
    let tcp = timeout(WAIT, TcpStream::connect((host, hbbs_port))).await
        .map_err(|_| "c2_connect_timeout".to_owned())?.map_err(|_| "c2_connect".to_owned())?;
    let addr = tcp.local_addr().map_err(|_| "c2_local_addr".to_owned())?;
    let mut stream = Stream::from(tcp, addr);
    send(&mut stream, request.challenge_frame_v2()?).await?;
    let nonce: [u8;32] = decode_token(read(&mut stream).await?, "DRG24C2:")?
        .try_into().map_err(|_| "c2_invalid_nonce_length".to_owned())?;
    let frame = request.authorize_v2_at(host, central_port, nonce, identity, binding).await?;
    let grant = frame.get(GRANT_AT..GRANT_AT + GRANT_LEN).ok_or("c2_invalid_frame")?;
    if wire_v2::grant_target_ref(grant).map_err(str::to_owned)? != Some(expected_target) {
        return Err("c2_target_mismatch".into());
    }
    binding.check_local(identity, &Config::get_id(), wall()?).map_err(str::to_owned)?;
    send(&mut stream, frame).await?;
    read(&mut stream).await
}

/// Preparar solicitacao. O UUID e a referencia do alvo vem do registro de diretorio assinado
/// pela ancora (nunca de configuracao do cliente) e o grant precisa repetir essa referencia.
/// Retorno e apenas sinalizacao do laboratorio, nunca prova de admissao D1.
pub(crate) async fn initiate(binding: &Binding, identity: &DeviceIdentity, anchor: &[u8;32],
    hbbs_port: u16, central_port: u16, target_id: &str,
    msg: RendezvousMessage) -> Result<Initiated> {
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
    let host = lab_host()?;
    let resolved = directory_v2::lookup(host, central_port, anchor, identity, binding, target_id).await?;
    let req = Negotiation::request(binding.hbbs_audience(), binding.subject(), resolved.target_subject, operation, payload)?;
    let reply = exchange(binding, identity, host, hbbs_port, central_port, req, resolved.target_ref).await?;
    // No relay, o comprovante e verificado antes de qualquer admissao. Falha encerra sem fallback.
    let relay = match (&reply.union, session) {
        (Some(rendezvous_message::Union::PunchHoleResponse(_)), None) => None,
        (Some(rendezvous_message::Union::RelayResponse(r)), Some(id))
            if r.uuid == id.to_string() && r.refuse_reason.is_empty() => {
            let hbbr_port = r.relay_server.parse::<std::net::SocketAddr>()
                .map_err(|_| "c2_invalid_relay".to_owned())?.port();
            Some(RelayAdmission {
                session: id, target: resolved.target_subject, hbbr_port,
                receipt_digest: initiator_digest(binding, r, id, resolved.target_subject)?,
            })
        }
        _ => return Err("c2_unexpected_reply".into()),
    };
    Ok(Initiated { reply, relay })
}

/// Resposta de initiate. No relay, traz o comprovante ja verificado com rs_pk.
pub(crate) struct Initiated { pub(crate) reply: RendezvousMessage, pub(crate) relay: Option<RelayAdmission> }

/// Dados da admissao D1 do solicitante. O digest so existe depois da verificacao do comprovante.
pub(crate) struct RelayAdmission {
    pub(crate) session: Uuid, pub(crate) target: Uuid, pub(crate) hbbr_port: u16,
    pub(crate) receipt_digest: [u8; 32],
}

/// Verifica o comprovante da RelayResponse do solicitante: iniciador = este cliente, receptor = alvo.
fn initiator_digest(binding: &Binding, r: &RelayResponse, session: Uuid, target: Uuid) -> Result<[u8; 32]> {
    let rs_pk = crate::common::get_rs_pk(&Config::get_option("key"))
        .ok_or_else(|| "rs_pk_unavailable".to_owned())?.0;
    let relay: std::net::SocketAddr = r.relay_server.parse().map_err(|_| "c2_invalid_relay".to_owned())?;
    let exp = crate::drg_authorization::relay_receipt::ReceiptExpectation {
        audience: binding.hbbr_audience(), session,
        first: binding.subject(), second: target, // iniciador, depois receptor
        port: relay.port(), now: wall()?,
    };
    crate::drg_d1_windows::digest_from_relay_response(r, &rs_pk, &exp)
        .map(|v| v.digest).map_err(|e| e.to_string())
}

/// Admissao D1 bilateral do solicitante, com o digest verificado por initiate. O stream admitido
/// ainda nao e entregue ao motor RustDesk: essa ponte pertence ao bloco C e continua bloqueada.
pub(crate) async fn admit_initiator(binding: &Binding, identity: &DeviceIdentity, central_port: u16,
    target_id: &str, relay: &RelayAdmission, conn_type: ConnType) -> Result<crate::drg_d1_windows::LabAdmission> {
    crate::drg_d1_windows::join(binding, identity, relay.hbbr_port, central_port, relay.target,
        target_id, relay.session, relay.receipt_digest, conn_type).await
}

/// Stream do solicitante admitido no D1, pronto para o fluxo de sessao (substitui create_relay).
pub(crate) async fn initiator_stream(binding: &Binding, identity: &DeviceIdentity, central_port: u16,
    target_id: &str, relay: &RelayAdmission, conn_type: ConnType) -> Result<Stream> {
    Ok(admit_initiator(binding, identity, central_port, target_id, relay, conn_type).await?.into_stream())
}

/// Decodifica encaminhamento C2. Nao confundir ticket com autenticacao do HBBS.
/// So responde a um solicitante esperado pelo chamador confiavel.
/// `peer_ref` e a referencia de vinculo do solicitante, verificada pelo chamador no registro assinado.
pub(crate) async fn respond(binding: &Binding, identity: &DeviceIdentity,
    hbbs_port: u16, central_port: u16, expected_peer: Uuid, peer_ref: BindingRef,
    forwarded: RendezvousMessage, reply: RendezvousMessage) -> Result<()> {
    let raw = decode_token(forwarded, "DRG24C2F:")?;
    if raw.len() <= 48 || raw.len() > LIMIT || raw[..32] == [0;32]
        || expected_peer.is_nil() || &raw[32..48] != expected_peer.as_bytes() {
        return Err("c2_invalid_forward".into());
    }
    let ticket: [u8;32] = raw[..32].try_into().map_err(|_| "c2_invalid_ticket".to_owned())?;
    let original = RendezvousMessage::parse_from_bytes(&raw[48..])
        .map_err(|_| "c2_invalid_forward_protobuf".to_owned())?;
    let operation = match (&original.union, &reply.union) {
        (Some(rendezvous_message::Union::FetchLocalAddr(p)), Some(rendezvous_message::Union::LocalAddr(r)))
            if p.socket_addr == r.socket_addr && r.id == binding.rustdesk_id()
                && p.relay_server == r.relay_server => Operation::PunchHole,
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
    let result = exchange(binding, identity, lab_host()?, hbbs_port, central_port, req, peer_ref).await?;
    match result.union {
        Some(rendezvous_message::Union::Hc(hc)) if hc.token == "DRG24C2:accepted" => Ok(()),
        _ => Err("c2_response_not_accepted".into()),
    }
}

/// Receptor: resolve o UUID do solicitante pelo encaminhamento DRG24C2F, amarrado ao ticket da negociacao.
/// Devolve o UUID e a referencia de vinculo verificadas no registro assinado pela ancora; `respond` as confere.
pub(crate) async fn resolve_peer(binding: &Binding, identity: &DeviceIdentity, anchor: &[u8;32],
    central_port: u16, forwarded: RendezvousMessage) -> Result<(Uuid, BindingRef)> {
    let raw = decode_token(forwarded, "DRG24C2F:")?;
    if raw.len() <= 48 || raw.len() > LIMIT || raw[..32] == [0;32] { return Err("c2_invalid_forward".into()); }
    let ticket: [u8;32] = raw[..32].try_into().map_err(|_| "c2_invalid_ticket".to_owned())?;
    let peer = Uuid::from_slice(&raw[32..48]).map_err(|_| "c2_invalid_forward".to_owned())?;
    if peer.is_nil() { return Err("c2_invalid_forward".into()); }
    let resolved = directory_v2::lookup_subject(lab_host()?, central_port, anchor, identity, binding, peer, &ticket).await?;
    Ok((peer, resolved.target_ref))
}

/// Receptor: atende um encaminhamento DRG24C2F. Resolve o solicitante pelo registro assinado, monta a
/// resposta que a negociacao exige (mesmo pedido, com o ID deste receptor) e a envia pelo C2.
/// Nao abre punch, relay nem sessao local: isso pertence ao motor de conexao, ainda nao integrado.
pub(crate) async fn serve_forwarded(binding: &Binding, identity: &DeviceIdentity, anchor: &[u8;32],
    hbbs_port: u16, central_port: u16, forwarded: RendezvousMessage) -> Result<()> {
    let raw = decode_token(forwarded.clone(), "DRG24C2F:")?;
    let original = RendezvousMessage::parse_from_bytes(raw.get(48..).ok_or("c2_invalid_forward")?)
        .map_err(|_| "c2_invalid_forward_protobuf".to_owned())?;
    let own = binding.rustdesk_id().to_owned();
    let reply = match original.union {
        Some(rendezvous_message::Union::FetchLocalAddr(p)) => {
            let mut m = RendezvousMessage::new();
            m.set_local_addr(LocalAddr { id: own, socket_addr: p.socket_addr, relay_server: p.relay_server,
                ..Default::default() });
            m
        }
        Some(rendezvous_message::Union::PunchHole(p)) => {
            let mut m = RendezvousMessage::new();
            m.set_punch_hole_sent(PunchHoleSent { id: own, socket_addr: p.socket_addr, relay_server: p.relay_server,
                ..Default::default() });
            m
        }
        Some(rendezvous_message::Union::RequestRelay(p)) => {
            // raw[32..48] e o UUID do solicitante no envelope DRG24C2F (ticket 32 + subject 16).
            let initiator: [u8; 16] = raw.get(32..48).ok_or("c2_invalid_forward")?
                .try_into().map_err(|_| "c2_invalid_forward".to_owned())?;
            // Tipo de conexao autorizado pelo C2 (RequestRelay encaminhado), preservado ate o motor.
            let conn_type = p.conn_type.enum_value().map_err(|_| "c2_invalid_conn_type".to_owned())?;
            crate::drg_c1_windows::expect_receipt(&p.uuid, initiator, conn_type)?;
            let mut r = RelayResponse { socket_addr: p.socket_addr, uuid: p.uuid, relay_server: p.relay_server,
                ..Default::default() };
            r.set_id(own);
            let mut m = RendezvousMessage::new();
            m.set_relay_response(r);
            m
        }
        _ => return Err("c2_invalid_forward".into()),
    };
    let (peer, peer_ref) = resolve_peer(binding, identity, anchor, central_port, forwarded.clone()).await?;
    respond(binding, identity, hbbs_port, central_port, peer, peer_ref, forwarded, reply).await
}

fn wall() -> Result<u64> { Ok(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_err(|_| "invalid_clock")?.as_secs()) }
