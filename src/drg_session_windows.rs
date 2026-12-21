//! DRGinfo producao: sessao de saida mediada pelo servico (Windows).
//!
//! A identidade Ed25519 e o vinculo so existem para o LocalSystem (DPAPI + ACL SYSTEM). A interface
//! do usuario, que inicia a sessao, nunca recebe a chave nem assinaturas: pede ao processo do
//! servico (IPC principal, ja autorizado por sessao e executavel) uma sessao autorizada com o par.
//! O servico executa C2 (concessao da Central, aprovacao com MFA) e D1 (comprovante HBBS e
//! concessao RelayJoin) e expoe o fluxo admitido em loopback, uma unica vez, com token aleatorio.
//! O handshake seguro continua ponta a ponta na interface, vinculado a identidade assinada pelo HBBS.
use crate::ipc::Data;
use hbb_common::{
    bail, config::Config, log, rendezvous_proto::*,
    tokio::{self, net::{TcpListener, TcpStream}, time::timeout},
    protobuf::Message as _,
    ResultType, Stream,
};
use std::time::Duration;

const ACCEPT_WAIT: Duration = Duration::from_secs(10);
const TOKEN_WAIT: Duration = Duration::from_secs(5);
/// C2 + D1 completos (Central, HBBS e HBBR) dentro deste prazo.
const SESSION_WAIT_MS: u64 = 60_000;

/// Lado do servico (processo --server, LocalSystem). Nunca devolve chave ou assinatura do dispositivo.
pub(crate) async fn serve(peer: String, file_transfer: bool) -> Data {
    match establish(&peer, file_transfer).await {
        Ok(ready) => ready,
        Err(code) => {
            log::warn!("DRGinfo: sessao de saida recusada ({code})");
            Data::DrgSessionDenied(code)
        }
    }
}

async fn establish(peer: &str, file_transfer: bool) -> Result<Data, String> {
    let conn_type = if file_transfer { ConnType::FILE_TRANSFER } else { ConnType::DEFAULT_CONN };
    let ctx = crate::drg_c1_windows::client_context()?;
    let rs_key = Config::get_option("key");
    let session = uuid::Uuid::new_v4().to_string();
    let mut req = RendezvousMessage::new();
    req.set_request_relay(RequestRelay {
        id: peer.to_owned(),
        uuid: session.clone(),
        secure: true,
        // Chave publica do HBBS (licenca do upstream): o HBBS recusa o pedido sem ela.
        licence_key: rs_key.clone(),
        conn_type: conn_type.into(),
        ..Default::default()
    });
    // Descoberta LAN e RequestRelay em paralelo: sem endereco local, a sessao segue pelo HBBR.
    let lan_probe = async {
        let t = std::time::Instant::now();
        let r = timeout(Duration::from_secs(3), crate::drg_c2_windows::lan_address(
            &ctx.binding, &ctx.identity, &ctx.anchor, &ctx.endpoints, peer)).await;
        (t.elapsed().as_millis(), r)
    };
    let (probe, initiated) = hbb_common::tokio::join!(lan_probe,
        crate::drg_c2_windows::initiate(&ctx.binding, &ctx.identity, &ctx.anchor, &ctx.endpoints, peer, req));
    let (t_lan, lan_result) = probe;
    let lan = match lan_result {
        Ok(Ok(addr)) => {
            log::info!("DRGinfo P2P [{}]: sonda LAN {t_lan} ms, endereco {}.", &session[..8],
                if addr.is_some() { "aceito" } else { "ausente" });
            addr
        }
        Ok(Err(e)) => { log::info!("DRGinfo P2P [{}]: sonda LAN erro ({e}) em {t_lan} ms.", &session[..8]); None }
        Err(_) => { log::info!("DRGinfo P2P [{}]: sonda LAN expirou em {t_lan} ms (limite 3 s).", &session[..8]); None }
    };
    let initiated = initiated?;
    let relay = initiated.relay.as_ref().ok_or_else(|| "c2_relay_missing".to_owned())?;
    let signed_id_pk = match &initiated.reply.union {
        Some(rendezvous_message::Union::RelayResponse(rr)) => rr.pk().to_vec(),
        _ => return Err("c2_reply_without_identity".into()),
    };
    // Mesma verificacao repetida pela interface: ID assinado pelo HBBS igual ao alvo autorizado.
    let rs_pk = crate::common::get_rs_pk(&rs_key).ok_or_else(|| "rs_pk_unavailable".to_owned())?;
    let (id, _) = crate::common::decode_id_pk(&signed_id_pk, &rs_pk).map_err(|_| "peer_identity_invalid".to_owned())?;
    if id != peer {
        return Err("peer_identity_mismatch".into());
    }
    let direct = match lan {
        Some(addr) => {
            let reply = initiated.reply.write_to_bytes().map_err(|_| "p2p_encode".to_owned())?;
            // O receptor so conhece a sessao quando o aviso do HBBS chega: repete a tentativa por ate 2 s.
            let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
            let mut found = None;
            loop {
                let left = deadline.saturating_duration_since(tokio::time::Instant::now());
                if left.is_zero() { break; }
                if let Ok(Ok(stream)) = timeout(left, crate::drg_c2_windows::direct_stream(addr, &reply)).await {
                    found = Some(stream);
                    break;
                }
                tokio::time::sleep(Duration::from_millis(300)).await;
            }
            found
        }
        None => None,
    };
    let stream = match direct {
        Some(stream) => stream,
        None => crate::drg_c2_windows::initiator_stream(&ctx.binding, &ctx.identity, &ctx.endpoints,
            peer, relay, conn_type).await?,
    };
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.map_err(|_| "bridge_bind".to_owned())?;
    let port = listener.local_addr().map_err(|_| "bridge_addr".to_owned())?.port();
    let mut token = [0u8; 32];
    token[..16].copy_from_slice(uuid::Uuid::new_v4().as_bytes());
    token[16..].copy_from_slice(uuid::Uuid::new_v4().as_bytes());
    tokio::spawn(bridge(listener, token, stream));
    Ok(Data::DrgSessionReady { port, token: token.to_vec(), signed_id_pk })
}

/// Aceita uma unica conexao loopback com o token correto e repassa os quadros nos dois sentidos.
/// Fim de qualquer lado (inclusive o encerramento pelo HBBR por expiracao ou revogacao) encerra tudo.
async fn bridge(listener: TcpListener, token: [u8; 32], mut remote: Stream) {
    let accepted = timeout(ACCEPT_WAIT, listener.accept()).await;
    drop(listener);
    let Ok(Ok((tcp, addr))) = accepted else { return; };
    if !addr.ip().is_loopback() { return; }
    tcp.set_nodelay(true).ok();
    let mut local = Stream::from(tcp, addr);
    let first = timeout(TOKEN_WAIT, local.next()).await;
    let Ok(Some(Ok(first))) = first else { return; };
    if !same_token(&first, &token) {
        log::warn!("DRGinfo: ponte de sessao recusou token invalido");
        return;
    }
    loop {
        tokio::select! {
            r = local.next() => match r {
                Some(Ok(bytes)) => if remote.send_bytes(bytes.freeze()).await.is_err() { break; },
                _ => break,
            },
            r = remote.next() => match r {
                Some(Ok(bytes)) => if local.send_bytes(bytes.freeze()).await.is_err() { break; },
                _ => break,
            },
        }
    }
}

fn same_token(received: &[u8], token: &[u8; 32]) -> bool {
    received.len() == token.len() && received.iter().zip(token.iter()).fold(0u8, |acc, (a, b)| acc | (a ^ b)) == 0
}

/// Lado da interface do usuario: pede a sessao ao servico e conecta a ponte loopback.
/// Devolve o fluxo e o `IdPk` assinado pelo HBBS; o chamador verifica e faz o handshake seguro.
pub(crate) async fn open(peer: &str, file_transfer: bool) -> ResultType<(Stream, Vec<u8>)> {
    let mut conn = crate::ipc::connect(1000, "").await?;
    conn.send(&Data::DrgSessionRequest { peer: peer.to_owned(), file_transfer }).await?;
    match conn.next_timeout(SESSION_WAIT_MS).await? {
        Some(Data::DrgSessionReady { port, token, signed_id_pk }) => {
            let tcp = timeout(ACCEPT_WAIT, TcpStream::connect(("127.0.0.1", port))).await??;
            tcp.set_nodelay(true).ok();
            let addr = tcp.local_addr()?;
            let mut stream = Stream::from(tcp, addr);
            stream.send_bytes(token.into()).await?;
            Ok((stream, signed_id_pk))
        }
        Some(Data::DrgSessionDenied(code)) => bail!("DRGinfo: acesso remoto nao autorizado ({code})"),
        _ => bail!("DRGinfo: servico de autorizacao indisponivel"),
    }
}

#[cfg(test)]
mod tests {
    use super::same_token;

    #[test]
    fn token_comparison_requires_exact_match() {
        let token = [7u8; 32];
        assert!(same_token(&token, &token));
        let mut other = token;
        other[31] = 8;
        assert!(!same_token(&other, &token));
        assert!(!same_token(&token[..31], &token));
    }
}
