//! C1 Windows: registro autenticado no HBBS e atendimento de C2/D1 do receptor. Sem fallback.
//! Laboratorio (feature drg-c1-lab): configuracao por bootstrap_lab. Producao: run_production,
//! chamado pelo gate depois do vinculo verificado, com destinos fixos da infraestrutura DRGinfo.
use crate::drg_authorization::{central::Central, identity::DeviceIdentity,
    provisioning_v2::BindingV2 as Binding, registration::Registration, Operation};
use hbb_common::{config::{Config, REG_INTERVAL}, log, protobuf::Message as _,
    rendezvous_proto::*, tokio::{self, net::{TcpListener, TcpStream, UdpSocket}, time::{timeout, timeout_at, Instant}},
    Stream};
use std::{net::{IpAddr, SocketAddr}, sync::{atomic::{AtomicBool, AtomicUsize, Ordering}, Mutex, OnceLock}, time::Duration};

type Result<T> = std::result::Result<T, String>;

/// Destinos do registro e das sessoes. Laboratorio ou producao; nunca configuraveis pelo usuario.
#[derive(Clone, Copy)]
pub(crate) struct Endpoints {
    pub(crate) hbbs: std::net::SocketAddr,
    /// Host onde o D1 conecta. A porta vem do comprovante verificado.
    pub(crate) hbbr_host: std::net::IpAddr,
    pub(crate) central: Central,
}
impl Endpoints {
    pub(crate) fn is_production(&self) -> bool { self.central == Central::Production }
}

/// Producao: servidores oficiais DRGinfo (mesmos da configuracao embutida em common.rs).
const PRODUCTION_HOST: &str = "drgvps.drginfo.com.br";
pub(crate) const PRODUCTION_HBBS_PORT: u16 = 21116;
pub(crate) const PRODUCTION_HBBR_PORT: u16 = 21117;

struct Settings {
    anchor: [u8; 32],
    endpoints: Endpoints,
}
static SETTINGS: OnceLock<Settings> = OnceLock::new();

/// Sessao RequestRelay encaminhada a este receptor e o UUID do solicitante correspondente.
#[derive(Clone, Copy)]
struct PendingRelay { session: [u8; 16], initiator: [u8; 16], conn_type: ConnType }
/// Comprovante verificado com rs_pk para a sessao. Um slot: nova sessao substitui a anterior.
#[derive(Clone)]
pub(crate) struct VerifiedReceipt {
    pub(crate) session: [u8; 16], pub(crate) digest: [u8; 32],
    pub(crate) initiator: [u8; 16], pub(crate) initiator_id: String, pub(crate) hbbr_port: u16,
    /// relay_server anunciado pelo HBBS; repetido no RequestRelay do D1 (conferido pelo HBBR).
    pub(crate) relay_server: String,
    /// Tipo de conexao autorizado pelo C2 para a sessao (preservado ate o motor).
    pub(crate) conn_type: ConnType,
    /// Endereço do iniciador observado pelo HBBS (AddrMangle em RelayResponse.socket_addr).
    pub(crate) peer_addr: std::net::SocketAddr,
}
static PENDING_RELAY: std::sync::Mutex<Option<PendingRelay>> = std::sync::Mutex::new(None);
static VERIFIED_RECEIPT: std::sync::Mutex<Option<VerifiedReceipt>> = std::sync::Mutex::new(None);

/// Contexto para iniciar sessoes de saida pelo C2 e D1 (somente LocalSystem: identidade protegida).
pub(crate) struct ClientContext {
    pub(crate) binding: Binding,
    pub(crate) identity: DeviceIdentity,
    pub(crate) anchor: [u8; 32],
    pub(crate) endpoints: Endpoints,
}

/// Monta o contexto a partir das configuracoes ativas (laboratorio ou producao) e do vinculo instalado.
pub(crate) fn client_context() -> Result<ClientContext> {
    let s = SETTINGS.get().ok_or("authorization settings not configured")?;
    let (binding, identity) = crate::drg_provisioning_windows::load_installed_binding_v2(
        &s.anchor, &Config::get_id()).map_err(str::to_owned)?;
    Ok(ClientContext { binding, identity, anchor: s.anchor, endpoints: s.endpoints })
}

/// Chamada por serve_forwarded ao receber RequestRelay: registra o solicitante esperado.
pub(crate) fn expect_receipt(session: &str, initiator: [u8; 16], conn_type: ConnType) -> Result<()> {
    let session = uuid::Uuid::parse_str(session).map_err(|_| "c2_invalid_session".to_owned())?;
    if session.is_nil() || initiator == [0; 16] { return Err("c2_invalid_forward".into()); }
    // Fail-closed: somente os tipos liberados no laboratorio entram no caminho de admissao.
    if !matches!(conn_type, ConnType::DEFAULT_CONN | ConnType::FILE_TRANSFER) {
        return Err("c2_conn_type_not_authorized".into());
    }
    *PENDING_RELAY.lock().map_err(|_| "receipt_state".to_owned())? =
        Some(PendingRelay { session: *session.as_bytes(), initiator, conn_type });
    *VERIFIED_RECEIPT.lock().map_err(|_| "receipt_state".to_owned())? = None;
    Ok(())
}

/// Digest do comprovante verificado para a sessao, ou None. Consumido pelo D1 do receptor.
pub(crate) fn verified_digest(session: &[u8; 16]) -> Option<[u8; 32]> {
    let guard = VERIFIED_RECEIPT.lock().ok()?;
    guard.as_ref().filter(|v| &v.session == session).map(|v| v.digest)
}

/// Recebe a RelayResponse do HBBS com o comprovante (campo 1000). Aceita somente se a sessao
/// coincidir com o RequestRelay encaminhado e o comprovante verificar com rs_pk.
fn accept_receipt(rr: &RelayResponse, settings: &Settings) -> Result<VerifiedReceipt> {
    let (binding, _identity) = crate::drg_provisioning_windows::load_installed_binding_v2(
        &settings.anchor, &Config::get_id()).map_err(str::to_owned)?;
    let pending = (*PENDING_RELAY.lock().map_err(|_| "receipt_state".to_owned())?)
        .ok_or_else(|| "receipt_without_request".to_owned())?;
    let session = uuid::Uuid::parse_str(&rr.uuid).map_err(|_| "receipt_session".to_owned())?;
    if *session.as_bytes() != pending.session { return Err("receipt_session_mismatch".into()); }
    let rs_pk = crate::common::get_rs_pk(&Config::get_option("key"))
        .ok_or_else(|| "rs_pk_unavailable".to_owned())?.0;
    let relay: std::net::SocketAddr = rr.relay_server.parse().map_err(|_| "receipt_relay".to_owned())?;
    if settings.endpoints.is_production() && relay.port() != PRODUCTION_HBBR_PORT {
        return Err("receipt_relay_port".into());
    }
    let exp = crate::drg_authorization::relay_receipt::ReceiptExpectation {
        audience: binding.hbbr_audience(), session,
        first: uuid::Uuid::from_bytes(pending.initiator), // iniciador, primeiro UUID do comprovante
        second: binding.subject(),                        // este receptor, segundo UUID
        port: relay.port(), now: wall()?,
    };
    // Campos autenticados pelo HBBS no comprovante (rs_pk): endereco e digest do ID do iniciador.
    let auth = crate::drg_d1_windows::digest_from_relay_response(rr, &rs_pk, &exp)
        .map_err(|e| e.to_string())?;
    let initiator_id = rr.id().to_owned(); // ID do solicitante, enviado pelo HBBS (2f2a57e)
    if initiator_id.is_empty() { return Err("receipt_initiator_id".into()); }
    // Vinculo do controlador: o ID do aviso precisa ser o ID que o HBBS assinou no comprovante.
    if crate::drg_authorization::relay_receipt::initiator_id_digest(&initiator_id) != auth.initiator_id_digest {
        return Err("receipt_initiator_id_mismatch".into());
    }
    // Endereco: o autenticado no comprovante. O campo do aviso precisa coincidir; nao e fonte.
    if rr.socket_addr.is_empty() { return Err("receipt_peer_addr_missing".into()); }
    let notice_addr = hbb_common::AddrMangle::decode(&rr.socket_addr);
    if hbb_common::try_into_v4(notice_addr) != hbb_common::try_into_v4(auth.initiator_addr) {
        return Err("receipt_peer_addr_mismatch".into());
    }
    // Comprovante de uso unico: consumido aqui, uma notificacao repetida nao gera nova admissao.
    *PENDING_RELAY.lock().map_err(|_| "receipt_state".to_owned())? = None;
    let verified = VerifiedReceipt {
        session: pending.session, digest: auth.digest, initiator: pending.initiator, initiator_id,
        hbbr_port: relay.port(), relay_server: rr.relay_server.clone(), conn_type: pending.conn_type,
        peer_addr: auth.initiator_addr,
    };
    *VERIFIED_RECEIPT.lock().map_err(|_| "receipt_state".to_owned())? = Some(verified.clone());
    Ok(verified)
}

/// Comprovante verificado para a sessao, ou None. Usado pela admissao D1 do receptor.
pub(crate) fn verified_receipt(session: &[u8; 16]) -> Option<VerifiedReceipt> {
    let guard = VERIFIED_RECEIPT.lock().ok()?;
    guard.as_ref().filter(|v| &v.session == session).cloned()
}

/// Admissao D1 do receptor com o comprovante verificado. Deve rodar em tarefa propria: a
/// admissao aguarda `ready` no HBBR e nao pode travar o loop de registro (serve_until).
pub(crate) async fn admit_responder(binding: &Binding, identity: &DeviceIdentity, endpoints: &Endpoints,
    verified: &VerifiedReceipt, conn_type: ConnType) -> Result<crate::drg_d1_windows::LabAdmission> {
    crate::drg_d1_windows::join(binding, identity, endpoints, &verified.relay_server, verified.hbbr_port,
        uuid::Uuid::from_bytes(verified.initiator), &verified.initiator_id,
        uuid::Uuid::from_bytes(verified.session), verified.digest, conn_type).await
}

/// Pasta de entrada do laboratorio: binding.bin (registro assinado), binding.sig (assinatura) e anchor.pub (ancora).
#[cfg(feature = "drg-c1-lab")]
const LAB_INPUT_DIR: &str = r"C:\ProgramData\DRGinfo\MEL023\lab";
#[cfg(feature = "drg-c1-lab")]
const LAB_HBBS_PORT: u16 = 32116;
#[cfg(feature = "drg-c1-lab")]
const LAB_CENTRAL_PORT: u16 = 32000;

/// Somente futuro bootstrap confiavel do servico; nao expor ao IPC comum.
/// Nenhum chamador operacional nesta etapa. Nenhuma chave privada recebida.
#[cfg(feature = "drg-c1-lab")]
#[allow(dead_code)]
pub(crate) fn configure_lab(raw: Vec<u8>, signature: [u8; 64], anchor: [u8; 32],
    hbbs_host: std::net::IpAddr, hbbs_port: u16, central_port: u16) -> Result<()> {
    if raw.len() > 4096 || !(32000..=32999).contains(&hbbs_port)
        || !(32000..=32999).contains(&central_port) || hbbs_port == central_port {
        return Err("invalid_lab_settings".into());
    }
    let supplied=Binding::verify_record(&raw, &signature, &anchor, wall()?).map_err(str::to_owned)?;
    let (installed,_)=crate::drg_provisioning_windows::load_installed_binding_v2(&anchor,&Config::get_id()).map_err(str::to_owned)?;
    if supplied.digest()!=installed.digest() { return Err("binding_not_installed".into()); }
    // D1 do laboratorio: HBBR e Central em loopback (comportamento homologado).
    let endpoints = Endpoints {
        hbbs: std::net::SocketAddr::new(hbbs_host, hbbs_port),
        hbbr_host: std::net::Ipv4Addr::LOCALHOST.into(),
        central: Central::Lab { host: hbbs_host, port: central_port },
    };
    SETTINGS.set(Settings { anchor, endpoints })
        .map_err(|_| "lab_settings_already_set".into())
}

async fn send(socket: &UdpSocket, frame: &[u8]) -> Result<()> {
    let n = timeout(Duration::from_secs(5), socket.send(frame)).await
        .map_err(|_| "c1_send_timeout".to_owned())?.map_err(|_| "c1_send".to_owned())?;
    if n != frame.len() { return Err("c1_partial_send".into()); }
    Ok(())
}
async fn register(socket: &UdpSocket, settings: &Settings, server: &crate::server::ServerPtr, binding: &Binding,
    identity: &DeviceIdentity, operation: Operation) -> Result<RendezvousMessage> {
    binding.check_local(identity, &Config::get_id(), wall()?).map_err(str::to_owned)?;
    let mut msg = RendezvousMessage::new();
    match operation {
        Operation::RegisterPk => msg.set_register_pk(RegisterPk {
            id: binding.rustdesk_id().to_owned(), uuid: hbb_common::get_uuid().into(),
            pk: Config::get_key_pair().1.into(), no_register_device: Config::no_register_device(),
            ..Default::default()
        }),
        Operation::RegisterPeer => msg.set_register_peer(RegisterPeer {
            id: binding.rustdesk_id().to_owned(), serial: Config::get_serial(), ..Default::default()
        }),
        _ => return Err("c1_invalid_operation".into()),
    }
    let payload = msg.write_to_bytes().map_err(|_| "c1_encode".to_owned())?;
    let request = Registration::new(binding.hbbs_audience(), binding.subject(), operation, payload)?;
    let challenge_frame = request.challenge_frame_v2()?;
    let response = challenge(socket, server, &challenge_frame).await?;
    let token = match response.union {
        Some(rendezvous_message::Union::Hc(hc)) => hc.token,
        _ => return Err("c1_expected_challenge".into()),
    };
    let encoded = token.strip_prefix("DRG24C1:").ok_or("c1_invalid_prefix")?;
    if encoded.len() != 44 { return Err("c1_invalid_nonce_length".into()); }
    let nonce: [u8; 32] = crate::decode64(encoded).map_err(|_| "c1_invalid_nonce".to_owned())?
        .try_into().map_err(|_| "c1_invalid_nonce_length".to_owned())?;
    let frame = request.authorize_v2_via(settings.endpoints.central, nonce, identity, binding).await?;
    binding.check_local(identity, &Config::get_id(), wall()?).map_err(str::to_owned)?;
    send(socket, &frame).await?;
    receive_reply(socket, server, C1_REPLY_WAIT, true).await
}

const C1_CHALLENGE_ATTEMPTS: u32 = 3;
const C1_CHALLENGE_WAIT: Duration = Duration::from_secs(2);
const C1_REPLY_WAIT: Duration = Duration::from_secs(5);

/// Pedido de desafio com retransmissao: reenvia os mesmos bytes quando a resposta se perde.
/// O HBBS emite um nonce por desafio e so consome o nonce usado; desafios duplicados continuam validos.
async fn challenge(socket: &UdpSocket, server: &crate::server::ServerPtr, frame: &[u8]) -> Result<RendezvousMessage> {
    for attempt in 1..=C1_CHALLENGE_ATTEMPTS {
        send(socket, frame).await?;
        match receive_reply(socket, server, C1_CHALLENGE_WAIT, false).await {
            Err(e) if e == "c1_timeout" && attempt < C1_CHALLENGE_ATTEMPTS => continue,
            other => return other,
        }
    }
    Err("c1_timeout".into())
}

/// Resposta do HBBS ao registro. Encaminhamento DRG24C2F ou comprovante de sessao que chegue no mesmo
/// socket enquanto o registro aguarda e atendido como em serve_until, em tarefa propria, em vez de ser
/// confundido com a resposta (o que derrubaria o registro e perderia a sessao).
async fn receive_reply(socket: &UdpSocket, server: &crate::server::ServerPtr, wait: Duration,
    skip_challenge: bool) -> Result<RendezvousMessage> {
    let deadline = Instant::now() + wait;
    loop {
        let mut buf = [0u8; 4097];
        let n = timeout_at(deadline, socket.recv(&mut buf)).await
            .map_err(|_| "c1_timeout".to_owned())?.map_err(|_| "c1_receive".to_owned())?;
        if n == 0 || n > 4096 { return Err("c1_invalid_size".into()); }
        let msg = RendezvousMessage::parse_from_bytes(&buf[..n]).map_err(|_| "c1_invalid_protobuf".to_owned())?;
        let forwarded = matches!(&msg.union,
            Some(rendezvous_message::Union::Hc(hc)) if hc.token.starts_with("DRG24C2F:"));
        let receipt = matches!(&msg.union, Some(rendezvous_message::Union::RelayResponse(_)));
        if !forwarded && !receipt {
            if skip_challenge && matches!(&msg.union, Some(rendezvous_message::Union::Hc(_))) { continue; }
            return Ok(msg);
        }
        let server = server.clone();
        hbb_common::tokio::spawn(async move {
            let Some(settings) = SETTINGS.get() else { return; };
            if let Some(rendezvous_message::Union::RelayResponse(rr)) = &msg.union {
                match accept_receipt(rr, settings) {
                    Ok(verified) => hold_admission(server, settings.anchor, settings.endpoints, verified),
                    Err(e) => log::trace!("receipt not accepted: {e}"),
                }
                return;
            }
            let attended = async {
                let (binding, identity) = crate::drg_provisioning_windows::load_installed_binding_v2(
                    &settings.anchor, &Config::get_id()).map_err(str::to_owned)?;
                crate::drg_c2_windows::serve_forwarded(&binding, &identity, &settings.anchor,
                    &settings.endpoints, msg).await
            };
            if let Err(e) = attended.await { log::trace!("c2 forward not served: {e}"); }
        });
    }
}
/// Ate o prazo da proxima renovacao, atende encaminhamentos DRG24C2F que chegam no socket registrado.
/// Pacote invalido ou falha de negociacao nao interrompe o registro: sao descartados e registrados em trace.
/// Admissao D1 do receptor em tarefa propria. Ao obter `ready` do HBBR, entrega o stream ao motor
/// (create_admitted_connection, handshake seguro obrigatorio). Falha nao derruba o registro C1.
fn spawn_admission(server: crate::server::ServerPtr, anchor: [u8; 32], endpoints: Endpoints,
    verified: VerifiedReceipt) {
    hbb_common::tokio::spawn(async move {
        let outcome: Result<()> = async move {
            let (binding, identity) = crate::drg_provisioning_windows::load_installed_binding_v2(
                &anchor, &Config::get_id()).map_err(str::to_owned)?;
            let admission = admit_responder(&binding, &identity, &endpoints, &verified,
                verified.conn_type).await?;
            // Sem controle de permissao previo: o acesso segue o login do motor, como no relay normal.
            let meta = crate::server::ConnectionMeta {
                control_permissions: None,
                controlled_context: None,
                expected_peer_id: Some(verified.initiator_id.clone()),
            };
            crate::server::create_admitted_connection(server, admission.into_stream(),
                verified.peer_addr, meta).await.map_err(|e| e.to_string())
        }.await;
        if let Err(e) = outcome { log::warn!("DRGinfo C1: admissao D1 do receptor: {e}"); }
    });
}

async fn serve_until(socket: &UdpSocket, settings: &Settings, server: &crate::server::ServerPtr,
    deadline: Instant) {
    loop {
        let mut buf = [0u8; 4097];
        let n = match timeout_at(deadline, socket.recv(&mut buf)).await {
            Err(_) => return,
            Ok(Ok(n)) => n,
            Ok(Err(_)) => return,
        };
        if n == 0 || n > 4096 { continue; }
        let Ok(msg) = RendezvousMessage::parse_from_bytes(&buf[..n]) else { continue; };
        if let Some(rendezvous_message::Union::RelayResponse(rr)) = &msg.union {
            match accept_receipt(rr, settings) {
                Ok(verified) => hold_admission(server.clone(), settings.anchor, settings.endpoints, verified),
                Err(e) => log::trace!("receipt not accepted: {e}"),
            }
            continue;
        }
        let forwarded = matches!(&msg.union,
            Some(rendezvous_message::Union::Hc(hc)) if hc.token.starts_with("DRG24C2F:"));
        if !forwarded { continue; }
        let attended = async {
            let (binding, identity) = crate::drg_provisioning_windows::load_installed_binding_v2(
                &settings.anchor, &Config::get_id()).map_err(str::to_owned)?;
            crate::drg_c2_windows::serve_forwarded(&binding, &identity, &settings.anchor,
                &settings.endpoints, msg).await
        };
        if let Err(e) = attended.await { log::trace!("c2 forward not served: {e}"); }
    }
}

async fn run_once(settings: &Settings, server: &crate::server::ServerPtr) -> Result<()> {
    let result = run_once_steps(settings, server).await;
    if let Err(motivo) = &result {
        hbb_common::throttled_log!(std::time::Duration::from_secs(60), warn, "op=c1_encerrar resultado=falha motivo={}", motivo);
    }
    result
}

async fn run_once_steps(settings: &Settings, server: &crate::server::ServerPtr) -> Result<()> {
    let loaded = crate::drg_provisioning_windows::load_installed_binding_v2(&settings.anchor, &Config::get_id());
    if matches!(loaded, Err("binding_not_current")) && settings.endpoints.is_production() {
        // Vinculo vencido: pede a recuperacao (aprovacao administrativa na Central) e aguarda antes de nova tentativa.
        let rid = Config::get_id();
        let _ = hbb_common::tokio::task::spawn_blocking(move || crate::drg_onboarding_windows::renew_binding(&rid)).await;
        hbb_common::tokio::time::sleep(RENEW_RETRY).await;
        return Err("binding_recovery_pending".into());
    }
    let (binding, identity) = loaded.map_err(str::to_owned)?;
    // Socket local no mesmo escopo do destino: loopback em producao, interface livre no laboratorio.
    let local = if settings.endpoints.hbbs.ip().is_loopback() { "127.0.0.1" } else { "0.0.0.0" };
    let socket = UdpSocket::bind((local, 0)).await.map_err(|_| "c1_bind".to_owned())?;
    socket.connect(settings.endpoints.hbbs).await.map_err(|_| "c1_connect".to_owned())?;
    let response = register(&socket, settings, server, &binding, &identity, Operation::RegisterPk).await?;
    match response.union {
        Some(rendezvous_message::Union::RegisterPkResponse(r))
            if r.result.enum_value() == Ok(register_pk_response::Result::OK) => log::info!("op=c1_registro_pk resultado=ok"),
        _ => {
            hbb_common::throttled_log!(std::time::Duration::from_secs(60), warn, "op=c1_registro_pk resultado=falha motivo=c1_register_pk_denied");
            return Err("c1_register_pk_denied".into());
        }
    }
    let mut renewal_attempt: Option<Instant> = None;
    loop {
        let (binding, identity) = crate::drg_provisioning_windows::load_installed_binding_v2(&settings.anchor, &Config::get_id()).map_err(str::to_owned)?;
        // Vinculo renovado: recarrega antes do registro (a Central ja exige a nova geracao).
        if settings.endpoints.is_production() && renew_if_due(binding.expires(), &mut renewal_attempt).await {
            continue;
        }
        let started = Instant::now();
        let response = register(&socket, settings, server, &binding, &identity, Operation::RegisterPeer).await?;
        match response.union {
            Some(rendezvous_message::Union::RegisterPeerResponse(r)) if !r.request_pk => {
                hbb_common::throttled_log!(std::time::Duration::from_secs(300), info, "op=c1_registro_peer resultado=ok");
            }
            _ => {
                hbb_common::throttled_log!(std::time::Duration::from_secs(60), warn, "op=c1_registro_peer resultado=falha motivo=c1_register_peer_denied");
                return Err("c1_register_peer_denied".into());
            }
        }
        // Estado lido pela interface (IPC OnlineStatus): registro confirmado = pronto.
        Config::update_latency(&format!("{PRODUCTION_HOST}:{PRODUCTION_HBBS_PORT}"),
            (started.elapsed().as_millis() as i64).max(1));
        serve_until(&socket, settings, server, Instant::now() + Duration::from_millis((REG_INTERVAL as u64).max(3000))).await;
    }
}

#[cfg(feature = "drg-c1-lab")]
/// Substitui o start_all legado somente na feature Windows de laboratorio.
/// Nao abre listener direto, LAN, P2P ou relay. Falha encerra o registro.
fn load_lab_inputs() -> Result<(Vec<u8>, [u8; 64], [u8; 32])> {
    let read = |name: &str| std::fs::read(format!(r"{}\{}", LAB_INPUT_DIR, name))
        .map_err(|_| format!("lab_{}_missing", name));
    let raw = read("binding.bin")?;
    let sig: [u8; 64] = read("binding.sig")?.try_into().map_err(|_| "lab_sig_length".to_owned())?;
    let anchor: [u8; 32] = read("anchor.pub")?.try_into().map_err(|_| "lab_anchor_length".to_owned())?;
    Ok((raw, sig, anchor))
}

#[cfg(feature = "drg-c1-lab")]
/// Bootstrap de laboratorio: instala o vinculo assinado e so depois configura o C1.
pub(crate) fn bootstrap_lab() -> Result<()> {
    let (raw, sig, anchor) = load_lab_inputs()?;
    let id = Config::get_id();
    crate::drg_provisioning_windows::install_binding_v2(&raw, &sig, &anchor, &id).map_err(str::to_owned)?;
    let host = lab_hbbs_host()?;
    configure_lab(raw, sig, anchor, host, LAB_HBBS_PORT, LAB_CENTRAL_PORT)
}

#[cfg(feature = "drg-c1-lab")]
/// Valida o host do HBBS de laboratorio: somente loopback ou a rede libvirt padrao 192.168.122.0/24.
/// Qualquer outro endereco (publico, outra faixa privada, multicast, broadcast) e recusado.
/// Excecao de homologacao MEL023 (aprovada): nao representa autorizacao de acesso.
pub(crate) fn check_lab_hbbs_host(raw: &str) -> Result<std::net::IpAddr> {
    let ip: std::net::Ipv4Addr = raw.parse().map_err(|_| "lab_hbbs_host_invalid".to_owned())?;
    let libvirt = ip.octets()[..3] == [192, 168, 122];
    if !(ip.is_loopback() || libvirt) { return Err("lab_hbbs_host_outside_libvirt".into()); }
    Ok(std::net::IpAddr::V4(ip))
}

#[cfg(feature = "drg-c1-lab")]
/// Le DRG_C1_LAB_HBBS_HOST. Sem a variavel, usa loopback (comportamento original).
fn lab_hbbs_host() -> Result<std::net::IpAddr> {
    let raw = std::env::var("DRG_C1_LAB_HBBS_HOST").unwrap_or_else(|_| "127.0.0.1".to_owned());
    check_lab_hbbs_host(&raw)
}

#[cfg(feature = "drg-c1-lab")]
/// Modo de laboratorio: cria a identidade do cliente e grava a chave publica em identity.pub.
/// Ativado so com DRG_C1_LAB_PROVISION=1. Exige LocalSystem (exigencia do armazenamento).
/// Se a identidade ja existe, o modulo recusa e nada e sobrescrito.
fn lab_provision_identity() -> Result<()> {
    let public = crate::drg_identity_windows::provision()?;
    let hex: String = public.iter().map(|b| format!("{:02x}", b)).collect();
    std::fs::create_dir_all(LAB_INPUT_DIR).map_err(|_| "lab_input_dir_create".to_owned())?;
    std::fs::write(format!(r"{}\identity.pub", LAB_INPUT_DIR), hex.as_bytes())
        .map_err(|_| "lab_identity_pub_write".to_owned())?;
    log::info!("DRGinfo C1: identidade de laboratorio criada; chave publica em identity.pub");
    Ok(())
}

#[cfg(feature = "drg-c1-lab")]
pub(crate) async fn run(server: crate::server::ServerPtr) {
    if std::env::var("DRG_C1_LAB_PROVISION").as_deref() == Ok("1") {
        if let Err(code) = lab_provision_identity() { log::error!("DRGinfo C1: provisionamento de laboratorio: {}", code); }
        return;
    }
    if SETTINGS.get().is_none() {
        if let Err(code) = bootstrap_lab() { log::warn!("DRGinfo C1: bootstrap de laboratorio: {}", code); }
    }
    match SETTINGS.get() {
        Some(settings) => {
            if let Err(code) = run_once(settings, &server).await { log::warn!("DRGinfo C1: {}", code); }
        }
        None => log::warn!("DRGinfo C1: trusted laboratory provisioning unavailable"),
    }
    // Sem retry automatico de grants, sem retorno ao mediador legado.
    std::future::pending::<()>().await;
}

fn wall() -> Result<u64> { Ok(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_err(|_| "invalid_clock")?.as_secs()) }

/// Conexao direta na rede local (P2P): porta fixa do receptor, liberada no firewall da rede privada.
pub(crate) const DIRECT_PORT: u16 = 21118;
const DIRECT_MAGIC: &[u8; 8] = b"DRG24P2P";
const DIRECT_WAIT: Duration = Duration::from_secs(5);
const DIRECT_MAX_INFLIGHT: usize = 16;
static DIRECT_READY: AtomicBool = AtomicBool::new(false);
static DIRECT_INFLIGHT: AtomicUsize = AtomicUsize::new(0);
/// Um unico listener por processo. Liberada ao sair de run_direct (bind falho, termino ou panic).
static DIRECT_RUNNING: AtomicBool = AtomicBool::new(false);
/// Comprovantes verificados aguardando a conexao direta, um por sessao. Cada um e consumido uma vez.
static HELD: Mutex<Vec<VerifiedReceipt>> = Mutex::new(Vec::new());
const DIRECT_HOLD: Duration = Duration::from_secs(2);

/// Endereco anunciado ao iniciador no LocalAddr. Sem escuta, anuncia loopback, que o iniciador
/// recusa como rede local: a sessao segue pelo HBBR sem esperar o prazo do HBBS.
pub(crate) fn direct_local_addr(hbbs: SocketAddr) -> SocketAddr {
    if !DIRECT_READY.load(Ordering::SeqCst) {
        return SocketAddr::new(IpAddr::from([127, 0, 0, 1]), DIRECT_PORT);
    }
    let lan = std::net::UdpSocket::bind("0.0.0.0:0")
        .and_then(|s| s.connect(hbbs).and_then(|_| s.local_addr()))
        .map(|a| a.ip());
    match lan {
        Ok(ip) => SocketAddr::new(ip, DIRECT_PORT),
        Err(_) => SocketAddr::new(IpAddr::from([127, 0, 0, 1]), DIRECT_PORT),
    }
}

struct DirectRelease;

impl Drop for DirectRelease {
    fn drop(&mut self) {
        DIRECT_READY.store(false, Ordering::SeqCst);
        DIRECT_RUNNING.store(false, Ordering::SeqCst);
    }
}

fn start_direct(server: crate::server::ServerPtr) {
    if DIRECT_RUNNING.swap(true, Ordering::SeqCst) { return; }
    tokio::spawn(run_direct(server));
}

pub(crate) fn direct_listening() -> bool { DIRECT_READY.load(Ordering::SeqCst) }

/// Escuta permanente na rede local. Cada conexao precisa apresentar o comprovante HBBS da sessao
/// pendente (mesmo RelayResponse que o HBBR exigiria), verificado com rs_pk e nao reutilizavel.
async fn run_direct(server: crate::server::ServerPtr) {
    let _release = DirectRelease;
    let listener = match TcpListener::bind(("0.0.0.0", DIRECT_PORT)).await {
        Ok(l) => l,
        Err(_) => { log::warn!("DRGinfo P2P: porta {DIRECT_PORT} indisponivel; nova tentativa na proxima reconexao"); return; }
    };
    DIRECT_READY.store(true, Ordering::SeqCst);
    log::info!("DRGinfo P2P: escuta direta ativa na porta {DIRECT_PORT}.");
    loop {
        let Ok((tcp, addr)) = listener.accept().await else { continue; };
        if DIRECT_INFLIGHT.fetch_add(1, Ordering::SeqCst) >= DIRECT_MAX_INFLIGHT {
            DIRECT_INFLIGHT.fetch_sub(1, Ordering::SeqCst);
            continue;
        }
        let server = server.clone();
        tokio::spawn(async move {
            match admit_direct(server, tcp, addr).await {
                Ok(()) => log::info!("DRGinfo P2P: conexao direta admitida."),
                Err(e) => hbb_common::throttled_log!(Duration::from_secs(60), warn, "DRGinfo P2P: admissao direta recusada ({e})"),
            }
            DIRECT_INFLIGHT.fetch_sub(1, Ordering::SeqCst);
        });
    }
}

async fn admit_direct(server: crate::server::ServerPtr, tcp: TcpStream, addr: SocketAddr) -> Result<()> {
    tcp.set_nodelay(true).ok();
    let mut stream = Stream::from(tcp, addr);
    let frame = timeout(DIRECT_WAIT, stream.next()).await.map_err(|_| "p2p_timeout".to_owned())?
        .ok_or("p2p_closed")?.map_err(|_| "p2p_receive".to_owned())?;
    if frame.len() < DIRECT_MAGIC.len() || &frame[..DIRECT_MAGIC.len()] != DIRECT_MAGIC {
        return Err("p2p_magic".into());
    }
    let rr = match RendezvousMessage::parse_from_bytes(&frame[DIRECT_MAGIC.len()..])
        .map_err(|_| "p2p_protobuf".to_owned())?.union {
        Some(rendezvous_message::Union::RelayResponse(rr)) => rr,
        _ => return Err("p2p_not_receipt".into()),
    };
    let session = uuid::Uuid::parse_str(&rr.uuid).map_err(|_| "p2p_session".to_owned())?;
    let held = HELD.lock().map_err(|_| "receipt_state".to_owned())?
        .iter().find(|v| &v.session == session.as_bytes()).cloned().ok_or("p2p_no_receipt")?;
    let settings = SETTINGS.get().ok_or("p2p_settings")?;
    let (binding, _identity) = crate::drg_provisioning_windows::load_installed_binding_v2(
        &settings.anchor, &Config::get_id()).map_err(str::to_owned)?;
    let rs_pk = crate::common::get_rs_pk(&Config::get_option("key"))
        .ok_or_else(|| "rs_pk_unavailable".to_owned())?.0;
    let exp = crate::drg_authorization::relay_receipt::ReceiptExpectation {
        audience: binding.hbbr_audience(), session,
        first: uuid::Uuid::from_bytes(held.initiator), second: binding.subject(),
        port: held.hbbr_port, now: wall()?,
    };
    let auth = crate::drg_d1_windows::digest_from_relay_response(&rr, &rs_pk, &exp).map_err(|e| e.to_string())?;
    if auth.digest != held.digest { return Err("p2p_receipt_mismatch".into()); }
    {
        let mut slots = HELD.lock().map_err(|_| "receipt_state".to_owned())?;
        let pos = slots.iter().position(|v| v.session == held.session).ok_or("p2p_receipt_consumed")?;
        slots.swap_remove(pos);
    }
    stream.send_bytes(vec![1u8].into()).await.map_err(|_| "p2p_ack".to_owned())?;
    let meta = crate::server::ConnectionMeta {
        control_permissions: None, controlled_context: None, expected_peer_id: Some(held.initiator_id),
    };
    crate::server::create_admitted_connection(server, stream, addr, meta).await.map_err(|e| e.to_string())
}

/// Com a escuta ativa, o comprovante espera DIRECT_HOLD pela conexao direta antes do HBBR.
fn hold_admission(server: crate::server::ServerPtr, anchor: [u8; 32], endpoints: Endpoints,
    verified: VerifiedReceipt) {
    if !DIRECT_READY.load(Ordering::SeqCst) {
        spawn_admission(server, anchor, endpoints, verified);
        return;
    }
    let session = verified.session;
    if let Ok(mut slots) = HELD.lock() { slots.push(verified); }
    hbb_common::tokio::spawn(async move {
        tokio::time::sleep(DIRECT_HOLD).await;
        let taken = HELD.lock().ok().and_then(|mut slots| {
            let pos = slots.iter().position(|v| v.session == session)?;
            Some(slots.swap_remove(pos))
        });
        if let Some(verified) = taken { spawn_admission(server, anchor, endpoints, verified); }
    });
}

/// Producao: resolve o servidor oficial. Somente IPv4 (mesma familia do HBBS publicado).
async fn production_endpoints() -> Result<Endpoints> {
    let ip = hbb_common::tokio::net::lookup_host((PRODUCTION_HOST, PRODUCTION_HBBS_PORT)).await
        .map_err(|_| "production_dns".to_owned())?
        .find(|a| a.is_ipv4()).ok_or_else(|| "production_dns_ipv4".to_owned())?.ip();
    Ok(Endpoints {
        hbbs: std::net::SocketAddr::new(ip, PRODUCTION_HBBS_PORT),
        hbbr_host: ip,
        central: Central::Production,
    })
}

/// Producao: registro C1 e atendimento C2/D1 com o vinculo ja verificado pela ancora oficial.
/// Configura os destinos uma vez por processo; retorna Err quando o registro cai (o gate repete).
pub(crate) async fn run_production(server: &crate::server::ServerPtr, anchor: [u8; 32]) -> Result<()> {
    if SETTINGS.get().is_none() {
        let endpoints = production_endpoints().await?;
        let _ = SETTINGS.set(Settings { anchor, endpoints });
    }
    let settings = SETTINGS.get().ok_or_else(|| "authorization settings not configured".to_owned())?;
    if !settings.endpoints.is_production() || settings.anchor != anchor {
        return Err("settings_not_production".into());
    }
    start_direct(server.clone());
    log::info!("op=c1_transicao resultado=iniciado");
    let result = run_once(settings, server).await;
    // Registro interrompido: a interface volta a "Conectando".
    Config::reset_online();
    result
}

/// Renovar o vinculo na reconexao quando faltarem 25 dias ou menos (nova geracao de 30 dias). Igual a RENEW_WINDOW da Central.
const RENEW_BEFORE_SECS: u64 = 25 * 86400;
/// Intervalo minimo entre tentativas de renovacao (Central indisponivel nao gera trafego continuo).
const RENEW_RETRY: Duration = Duration::from_secs(300);

async fn renew_if_due(expires: u64, last: &mut Option<Instant>) -> bool {
    let Ok(now) = wall() else { return false; };
    if expires.saturating_sub(now) > RENEW_BEFORE_SECS || last.is_some_and(|t| t.elapsed() < RENEW_RETRY) {
        return false;
    }
    *last = Some(Instant::now());
    let rid = Config::get_id();
    match hbb_common::tokio::task::spawn_blocking(move || crate::drg_onboarding_windows::renew_binding(&rid)).await {
        Ok(Ok(())) => { log::info!("DRGinfo producao: vinculo renovado."); true }
        Ok(Err(code)) => { log::warn!("DRGinfo producao: renovacao do vinculo recusada ({code}); vinculo atual mantido."); false }
        Err(_) => { log::warn!("DRGinfo producao: renovacao do vinculo interrompida; vinculo atual mantido."); false }
    }
}

#[cfg(all(test, feature = "drg-c1-lab"))]
mod lab_tests {
    use super::*;

    /// Executado pelo exe de testes exportado pelo CI, como LocalSystem, na VM isolada.
    /// Exige DRG_C1_LAB_PROVISION=1 para nao criar identidade por acidente.
    #[test]
    #[ignore = "requires isolated Windows VM, LocalSystem and DRG_C1_LAB_PROVISION=1"]
    fn client_store_provision() {
        assert_eq!(std::env::var("DRG_C1_LAB_PROVISION").as_deref(), Ok("1"), "explicit lab flag required");
        lab_provision_identity().expect("lab identity provisioning failed");
    }

    /// Executado como LocalSystem na VM isolada. Instala o vinculo de laboratorio, configura o C1
    /// e mantem o registro ativo por 30 s. Sucesso = o loop nao retorna erro durante a janela.
    /// Exige DRG_C1_LAB_REGISTER=1 e DRG_C1_LAB_ID (ID do vinculo); o ID do perfil deve ser igual.
    #[test]
    fn lab_hbbs_host_policy() {
        assert!(check_lab_hbbs_host("127.0.0.1").is_ok());
        assert!(check_lab_hbbs_host("192.168.122.1").is_ok());
        assert!(check_lab_hbbs_host("192.168.122.60").is_ok());
        assert!(check_lab_hbbs_host("10.0.0.5").is_err());
        assert!(check_lab_hbbs_host("192.168.1.1").is_err());
        assert!(check_lab_hbbs_host("8.8.8.8").is_err());
        assert!(check_lab_hbbs_host("255.255.255.255").is_err());
        assert!(check_lab_hbbs_host("224.0.0.1").is_err());
        assert!(check_lab_hbbs_host("host.exemplo").is_err());
    }

    #[test]
    #[ignore = "requires isolated Windows VM, LocalSystem, DRG_C1_LAB_REGISTER=1 and DRG_C1_LAB_ID"]
    fn client_lab_register() {
        assert_eq!(std::env::var("DRG_C1_LAB_REGISTER").as_deref(), Ok("1"), "explicit lab flag required");
        let expected = std::env::var("DRG_C1_LAB_ID").expect("DRG_C1_LAB_ID required");
        assert_eq!(Config::get_id(), expected, "ID do perfil SYSTEM diverge do ID do vinculo");
        bootstrap_lab().expect("lab bootstrap failed");
        let runtime = hbb_common::tokio::runtime::Runtime::new().expect("runtime");
        let settings = SETTINGS.get().expect("lab settings not configured");
        let outcome = runtime.block_on(async {
            hbb_common::tokio::time::timeout(Duration::from_secs(30), run_once(settings, &crate::server::new())).await
        });
        match outcome {
            Err(_elapsed) => println!("OK: registro C1 ativo por 30 s sem erro"),
            Ok(Err(code)) => panic!("registro C1 falhou: {}", code),
            Ok(Ok(())) => panic!("registro C1 encerrou sem erro inesperadamente"),
        }
    }
}
