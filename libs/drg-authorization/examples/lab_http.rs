use drg_authorization::{request_grant, hash_payload, Context, Operation};
use ring::signature::{Ed25519KeyPair, KeyPair, UnparsedPublicKey, ED25519};
use serde::Deserialize;
use std::io::{self, Read};
use uuid::Uuid;

#[derive(Deserialize)]
struct Input {
    port: u16,
    audience: String,
    subject: String,
    target: String,
    seed: String,
    wrong_seed: String,
    issuer: String,
    challenge: String,
}
fn fixed<const N: usize>(s: &str) -> [u8; N] {
    hex::decode(s).expect("hex").try_into().expect("length")
}
fn main() {
    let mut input = String::new();
    io::stdin().read_to_string(&mut input).expect("stdin");
    let i: Input = serde_json::from_str(&input).expect("fixture");
    let key = Ed25519KeyPair::from_seed_unchecked(&fixed::<32>(&i.seed)).expect("key");
    let wrong = Ed25519KeyPair::from_seed_unchecked(&fixed::<32>(&i.wrong_seed)).expect("key");
    let device: [u8; 32] = key.public_key().as_ref().try_into().unwrap();
    let issuer = fixed::<32>(&i.issuer);
    let ctx = Context {
        audience: Uuid::parse_str(&i.audience).unwrap(),
        subject: Uuid::parse_str(&i.subject).unwrap(),
        target: Uuid::parse_str(&i.target).unwrap(),
        operation: Operation::PunchHole,
        request_hash: hash_payload(b"DRGinfo MEL023E2 HTTP lab"),
        challenge: fixed::<32>(&i.challenge),
    };
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    let sign = |m: &[u8]| Ok(key.sign(m).as_ref().try_into().unwrap());
    let verify = |m: &[u8], s: &[u8;64]| UnparsedPublicKey::new(&ED25519, issuer).verify(m,s).is_ok();
    rt.block_on(async {
        let g = request_grant(i.port, &ctx, &device, sign, verify).await.expect("valid grant");
        let denied = request_grant(i.port, &ctx, &device,
            |m| Ok(wrong.sign(m).as_ref().try_into().unwrap()), verify).await;
        assert!(matches!(denied, Err(ref e) if e == "authorization_denied"));
        let wrong_issuer = request_grant(i.port, &ctx, &device, sign,
            |m,s| UnparsedPublicKey::new(&ED25519, wrong.public_key().as_ref()).verify(m,s).is_ok()).await;
        assert!(matches!(wrong_issuer, Err(ref e) if e == "invalid_issuer_signature"));
        println!("{}", serde_json::json!({
            "grant":hex::encode(g.grant), "issuer_signature":hex::encode(g.issuer_signature),
            "device_signature":hex::encode(g.device_signature),
            "not_before":g.not_before, "expires":g.expires
        }));
    });
}
