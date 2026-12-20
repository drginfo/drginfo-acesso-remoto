//! D1: admissao bilateral no HBBR com comprovante verificado e concessao RelayJoin.
//! Laboratorio: HBBR e Central em loopback. Producao: HBBR oficial (porta 21117) e Central HTTPS.
//! O chamador confiavel fornece identidade remota e digest do comprovante validado.
#![allow(dead_code)]
use crate::drg_authorization::{identity::DeviceIdentity, provisioning_v2::BindingV2 as Binding, relay_join::RelayJoin};
use hbb_common::{config::Config, protobuf::{Message as _, UnknownValueRef}, rendezvous_proto::*,
    tokio::{net::TcpStream, time::timeout}, Stream};
use std::time::Duration;
use uuid::Uuid;
type Result<T> = std::result::Result<T, String>;
const WAIT: Duration = Duration::from_secs(5);
const READY_WAIT: Duration = Duration::from_secs(20);

async fn read(stream: &mut Stream, wait: Duration) -> Result<Vec<u8>> {
    let bytes = timeout(wait, stream.next()).await.map_err(|_| "d1_timeout".to_owned())?
        .ok_or("d1_closed")?.map_err(|_| "d1_receive".to_owned())?;
    if bytes.is_empty() || bytes.len() > 4096 { return Err("d1_invalid_size".into()); }
    Ok(bytes.to_vec())
}
async fn send(stream: &mut Stream, frame: Vec<u8>) -> Result<()> {
    timeout(WAIT, stream.send_bytes(frame.into())).await
        .map_err(|_| "d1_send_timeout".to_owned())?.map_err(|_| "d1_send".to_owned())
}

/// Mantem o stream vivo apenas para um futuro teste de laboratorio.
/// Nao possui metodo publico de extracao nem libera acesso remoto.
pub(crate) struct LabAdmission { _stream: Stream }
impl LabAdmission {
    /// Entrega o stream admitido (ambas as pontas em ready). Usado so pelo caminho de sessao integrado.
    pub(crate) fn into_stream(self) -> Stream { self._stream }
}

/// `receipt_digest` deve ser obtido de comprovante HBBS previamente autenticado,
/// com audiencia, sessao, participantes, porta e validade conferidos.
/// Nao usar o digest recebido do proprio HBBR como ancora independente.
pub(crate) async fn join(binding: &Binding, identity: &DeviceIdentity,
    ep: &crate::drg_c1_windows::Endpoints, relay_server: &str, hbbr_port: u16, target: Uuid, target_id: &str,
    session: Uuid, receipt_digest: [u8;32], conn_type: ConnType) -> Result<LabAdmission> {
    use crate::drg_authorization::central::Central;
    // Laboratorio: HBBR em loopback e relay_server canonico; producao: HBBR oficial e o relay
    // anunciado pelo HBBS (o HBBR confere). A porta vem do comprovante verificado.
    let (relay_server, ports_ok) = match ep.central {
        Central::Lab { port, .. } => (format!("127.0.0.1:{hbbr_port}"),
            (32000..=32999).contains(&hbbr_port) && (32000..=32999).contains(&port) && hbbr_port != port),
        Central::Production => (relay_server.to_owned(), hbbr_port == crate::drg_c1_windows::PRODUCTION_HBBR_PORT
            && relay_server.parse::<std::net::SocketAddr>().map_or(false, |a| a.port() == hbbr_port)),
    };
    if !ports_ok || target_id.is_empty() || target_id == binding.rustdesk_id()
        || receipt_digest == [0;32] { return Err("d1_invalid_parameters".into()); }
    binding.check_local(identity, &Config::get_id(), wall()?).map_err(str::to_owned)?;
    // Mesmo formato de RequestRelay do laboratorio D1 homologado. conn_type vem da sessao.
    let mut msg = RendezvousMessage::new();
    msg.set_request_relay(RequestRelay {
        id: target_id.to_owned(), uuid: session.to_string(),
        relay_server, secure: true,
        conn_type: conn_type.into(), ..Default::default()
    });
    let payload = msg.write_to_bytes().map_err(|_| "d1_encode".to_owned())?;
    let request = RelayJoin::new(binding.hbbr_audience(), binding.subject(), target, session, payload)?;
    let tcp = timeout(WAIT, TcpStream::connect((ep.hbbr_host, hbbr_port))).await
        .map_err(|_| "d1_connect_timeout".to_owned())?.map_err(|_| "d1_connect".to_owned())?;
    tcp.set_nodelay(true).ok();
    let addr = tcp.local_addr().map_err(|_| "d1_local_addr".to_owned())?;
    let mut stream = Stream::from(tcp, addr);
    send(&mut stream, request.challenge_frame_v2()?).await?;
    let challenge = read(&mut stream, WAIT).await?;
    if challenge.len() != 73 || &challenge[..9] != b"DRG24D1\0\x03"
        || challenge[9..41] == [0;32] || challenge[41..73] != receipt_digest {
        return Err("d1_invalid_challenge_or_receipt".into());
    }
    let frame = request.authorize_v2_via(ep.central, &challenge, identity, binding).await?;
    binding.check_local(identity, &Config::get_id(), wall()?).map_err(str::to_owned)?;
    send(&mut stream, frame).await?;
    let state = read(&mut stream, WAIT).await?;
    if state.as_slice() == b"DRG24D:waiting" {
        if read(&mut stream, READY_WAIT).await?.as_slice() != b"DRG24D:ready" {
            return Err("d1_not_ready".into());
        }
    } else if state.as_slice() != b"DRG24D:ready" {
        return Err("d1_not_ready".into());
    }
    binding.check_local(identity, &Config::get_id(), wall()?).map_err(str::to_owned)?;
    // Sem troca de socket, sem fallback, sem iniciar protocolo de desktop.
    Ok(LabAdmission { _stream: stream })
}

/// Campo desconhecido da RelayResponse que carrega o comprovante HBBS (ver RECEIPT_FIELD no servidor).
pub(crate) const RECEIPT_FIELD: u32 = 1000;

/// Obtem o receipt_digest somente depois de verificar o comprovante com rs_pk.
/// Nunca aceita um digest informado sem o comprovante correspondente.
pub(crate) fn digest_from_relay_response(rr: &RelayResponse, rs_pk: &[u8; 32],
    exp: &crate::drg_authorization::relay_receipt::ReceiptExpectation)
    -> Result<crate::drg_authorization::relay_receipt::Verified> {
    let receipt = match rr.special_fields.unknown_fields().get(RECEIPT_FIELD) {
        Some(UnknownValueRef::LengthDelimited(bytes)) => bytes,
        _ => return Err("d1_receipt_missing".into()),
    };
    crate::drg_authorization::relay_receipt::verify_receipt(receipt, rs_pk, exp)
        .map_err(|_| "d1_receipt_invalid".to_owned())
}

fn wall() -> Result<u64> { Ok(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_err(|_| "invalid_clock")?.as_secs()) }
