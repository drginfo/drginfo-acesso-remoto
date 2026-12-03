//! Teste de transporte local; parser protobuf minimo restrito ao fixture.
use drg_authorization::{Operation, identity::DeviceIdentity, registration::Registration};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::Deserialize;
use std::{io::{self, Read}, time::Duration};
use tokio::{net::UdpSocket, time::timeout};
use uuid::Uuid;

#[derive(Deserialize)]
struct Input { central_port: u16, hbbs_port: u16, audience: String, subject: String,
    material: String, issuer: String, payload: String, peer_payload: String, health_field: u64, token_field: u64 }
fn varint(data: &mut &[u8]) -> Option<u64> {
    let mut n = 0u64;
    for i in 0..10 {
        let (&b, rest) = data.split_first()?; *data = rest;
        if i == 9 && b > 1 { return None; }
        n |= ((b & 127) as u64) << (7*i);
        if b & 128 == 0 { return Some(n); }
    }
    None
}
fn single_field(mut data: &[u8], field: u64) -> Option<&[u8]> {
    if varint(&mut data)? != field*8+2 { return None; }
    let len = usize::try_from(varint(&mut data)?).ok()?;
    if len != data.len() { return None; }
    Some(data)
}
fn main() {
    if std::env::args().nth(1).as_deref() == Some("--generate-lab") {
        let m = DeviceIdentity::generate().unwrap();
        let k = DeviceIdentity::from_pkcs8(m.as_ref()).unwrap();
        // Apenas pipe privado do harness; nunca terminal/log/arquivo de evidencia.
        assert!(!std::io::IsTerminal::is_terminal(&io::stdout()));
        println!("{}", serde_json::json!({"material":hex::encode(m.as_ref()),"public":hex::encode(k.public_key())}));
        return;
    }
    let mut raw = String::new(); io::stdin().read_to_string(&mut raw).unwrap();
    let i: Input = serde_json::from_str(&raw).unwrap();
    let identity = DeviceIdentity::from_pkcs8(&hex::decode(i.material).unwrap()).unwrap();
    let issuer: [u8;32] = hex::decode(i.issuer).unwrap().try_into().unwrap();
    assert!((32000..=32997).contains(&i.hbbs_port));
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    rt.block_on(async {
        let sock = UdpSocket::bind(("127.0.0.1",0)).await.unwrap();
        sock.connect(("127.0.0.1",i.hbbs_port)).await.unwrap();
        let mut buf = [0u8;4097];
        let mut replies = Vec::new();
        for (operation, payload) in [(Operation::RegisterPk, &i.payload), (Operation::RegisterPeer, &i.peer_payload)] {
        let registration = Registration::new(Uuid::parse_str(&i.audience).unwrap(),
            Uuid::parse_str(&i.subject).unwrap(), operation, hex::decode(payload).unwrap()).unwrap();
        sock.send(&registration.challenge_frame()).await.unwrap();
        let n = timeout(Duration::from_secs(5),sock.recv(&mut buf)).await.unwrap().unwrap();
        assert!(n <= 4096);
        let token = single_field(single_field(&buf[..n],i.health_field).expect("HealthCheck"),i.token_field).expect("token");
        let nonce: [u8;32] = STANDARD.decode(token.strip_prefix(b"DRG23C1:").expect("C1 prefix")).unwrap().try_into().unwrap();
        let frame = match registration.authorize(i.central_port,nonce,&identity,&issuer).await {
            Ok(frame) => frame,
            Err(e) if e == "authorization_denied" => { println!("{}",serde_json::json!({"denied":true})); return; },
            Err(e) => panic!("authorization failed: {}",e),
        };
        sock.send(&frame).await.unwrap();
        let n = timeout(Duration::from_secs(5),sock.recv(&mut buf)).await.unwrap().unwrap();
        assert!(n <= 4096);
        replies.push(hex::encode(&buf[..n]));
        }
        println!("{}",serde_json::json!({"replies":replies}));
    });
}
