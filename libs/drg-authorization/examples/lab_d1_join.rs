//! Adaptador Rust real; o harness conserva o transporte TCP/WS/UDP.
use drg_authorization::{Operation,identity::DeviceIdentity,registration::Registration,negotiation::Negotiation,relay_join::RelayJoin};
use serde::Deserialize;
use std::io::{self,Read};
use uuid::Uuid;
#[derive(Deserialize)]
struct Input { central_port:u16, audience:String, subject:String, target:String,
    material:String, issuer:String, payload:String, nonce:Option<String>, ticket:Option<String>, c2:bool, session:Option<String>, d1_challenge:Option<String> }
fn main(){
    assert!(!std::io::IsTerminal::is_terminal(&io::stdout()));
    if std::env::args().nth(1).as_deref()==Some("--generate-lab"){
        let m=DeviceIdentity::generate().unwrap();
        let k=DeviceIdentity::from_pkcs8(m.as_ref()).unwrap();
        println!("{}",serde_json::json!({"material":hex::encode(m.as_ref()),"public":hex::encode(k.public_key())}));return;
    }
    let mut raw=String::new();io::stdin().read_to_string(&mut raw).unwrap();
    let i:Input=serde_json::from_str(&raw).unwrap();
    let key=DeviceIdentity::from_pkcs8(&hex::decode(i.material).unwrap()).unwrap();
    let issuer:[u8;32]=hex::decode(i.issuer).unwrap().try_into().unwrap();
    let nonce=i.nonce.map(|n| -> [u8;32] {hex::decode(n).unwrap().try_into().unwrap()});
    let payload=hex::decode(i.payload).unwrap();
    let audience=Uuid::parse_str(&i.audience).unwrap();let subject=Uuid::parse_str(&i.subject).unwrap();let target=Uuid::parse_str(&i.target).unwrap();
    let rt=tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    let frame=rt.block_on(async {
        if let Some(session)=i.session {
            let a=RelayJoin::new(audience,subject,target,Uuid::parse_str(&session).unwrap(),payload).unwrap();
            match i.d1_challenge {None=>a.challenge_frame(),Some(c)=>a.authorize(i.central_port,&hex::decode(c).unwrap(),&key,&issuer).await.expect("D1 authorization")}
        } else if i.c2 {
            let a=match i.ticket { Some(t)=>Negotiation::response(audience,subject,target,Operation::RequestRelay,hex::decode(t).unwrap().try_into().unwrap(),payload), None=>Negotiation::request(audience,subject,target,Operation::RequestRelay,payload) }.unwrap();
            match nonce {None=>a.challenge_frame(),Some(n)=>a.authorize(i.central_port,n,&key,&issuer).await.expect("C2 authorization")}
        }else{
            let a=Registration::new(audience,subject,Operation::RegisterPk,payload).unwrap();
            match nonce {None=>a.challenge_frame(),Some(n)=>a.authorize(i.central_port,n,&key,&issuer).await.expect("C1 authorization")}
        }
    });
    println!("{}",serde_json::json!({"frame":hex::encode(frame)}));
}
