#!/usr/bin/env bash
# DRGinfo consultoria & suporte | MEL023E3.3.1 | adaptador C2 isolado
set -Eeuo pipefail
umask 077
ROOT="$HOME/projetos/drginfo-rustdesk-fork"
CORE=libs/drg-authorization
mkdir -p "$HOME/Downloads"
LOG="$HOME/Downloads/DRGinfo-MEL023E3.3.1-$(date -u +%Y%m%dT%H%M%SZ).log"
exec > >(tee -a "$LOG") 2>&1
fail(){ echo "ABORTADO: $*" >&2; exit 1; }
trap 'rc=$?; echo "===== FIM: status $rc | LOG: $LOG ====="' EXIT
[[ $EUID != 0 ]] || fail 'Execute sem sudo'
cd "$ROOT"
[[ $(git rev-parse --short=9 HEAD) == 3b42bc400 ]] || fail 'Baseline inesperada'
git diff --quiet -- "$CORE" Cargo.lock Cargo.toml || fail 'Alteracoes locais no nucleo'
git diff --cached --quiet || fail 'Index Git nao esta limpo'
DOC=docs/MEL023E3.3.1-ADAPTADOR-C2.md
SELF="$CORE/scripts/DRGinfo-MEL023E3.3.1-v1.0-adaptador.sh"
MOD="$CORE/src/negotiation.rs"
for f in "$DOC" "$SELF" "$MOD"; do [[ ! -e "$f" && ! -L "$f" ]] || fail "Arquivo existente: $f"; done
TMP=$(mktemp -d)
cp "$CORE/src/lib.rs" "$TMP/lib.rs"
rollback=1
trap 'rc=$?; if (( rollback )); then cp "$TMP/lib.rs" "$CORE/src/lib.rs"; rm -f -- "$DOC" "$SELF" "$MOD"; echo "Rollback local executado"; fi; rm -rf -- "$TMP"; echo "===== FIM: status $rc | LOG: $LOG ====="' EXIT
cat > "$MOD" <<'RS'
//! Envelope C2 de laboratorio. Nao abre sockets nem interpreta protobuf.
//! O chamador deve vincular operacao ao tipo protobuf e conservar o transporte.
use crate::{Context, Operation, request_grant, identity::{DeviceIdentity, verify}};
use sha2::{Digest, Sha256};
use uuid::Uuid;
const MAGIC: &[u8;8] = b"DRG23C2\0";
const MAX_PAYLOAD: usize = 4096 - 281;

pub struct Negotiation {
    audience: Uuid, subject: Uuid, target: Uuid, operation: Operation,
    ticket: [u8;32], payload: Vec<u8>,
}
impl Negotiation {
    pub fn request(audience: Uuid, subject: Uuid, target: Uuid, operation: Operation, payload: Vec<u8>) -> Result<Self,String> {
        Self::new(audience,subject,target,operation,[0;32],payload)
    }
    /// subject e o respondente; target e o solicitante original.
    pub fn response(audience: Uuid, subject: Uuid, target: Uuid, operation: Operation, ticket: [u8;32], payload: Vec<u8>) -> Result<Self,String> {
        if ticket == [0;32] { return Err("invalid_response_ticket".into()); }
        Self::new(audience,subject,target,operation,ticket,payload)
    }
    fn new(audience: Uuid, subject: Uuid, target: Uuid, operation: Operation, ticket: [u8;32], payload: Vec<u8>) -> Result<Self,String> {
        if audience.is_nil() || subject.is_nil() || target.is_nil() || subject == target || payload.is_empty() || payload.len()>MAX_PAYLOAD || !matches!(operation,Operation::PunchHole|Operation::RequestRelay) {
            return Err("invalid_negotiation".into());
        }
        Ok(Self { audience,subject,target,operation,ticket,payload })
    }
    fn header(&self, kind:u8)->Vec<u8>{
        let mut out=MAGIC.to_vec(); out.push(kind);
        out.extend_from_slice(self.subject.as_bytes()); out.extend_from_slice(self.target.as_bytes());
        out.extend_from_slice(&self.ticket); out
    }
    fn context(&self, nonce:[u8;32])->Context {
        let mut hash=Sha256::new(); hash.update(b"DRGinfo/MEL023/C2/request/v1\0"); hash.update(self.ticket); hash.update(&self.payload);
        Context { audience:self.audience, subject:self.subject, target:self.target, operation:self.operation, request_hash:hash.finalize().into(), challenge:nonce }
    }
    pub fn challenge_frame(&self)->Vec<u8>{
        let mut out=self.header(1); out.extend_from_slice(&[0;64]); out.extend_from_slice(&self.payload); out
    }
    /// Consome a tentativa. Sem fallback; nonce do mesmo transporte.
    pub async fn authorize(self, central_port:u16, nonce:[u8;32], identity:&DeviceIdentity, issuer:&[u8;32])->Result<Vec<u8>,String>{
        let ctx=self.context(nonce); let public=identity.public_key();
        let grant=request_grant(central_port,&ctx,&public,|m|identity.sign(m),|m,s|verify(issuer,m,s)).await?;
        Ok(self.grant_frame(nonce,public,grant.not_before,grant.expires,grant.issuer_signature,grant.device_signature))
    }
    fn grant_frame(&self,nonce:[u8;32],public:[u8;32],start:u64,end:u64,issuer:[u8;64],proof:[u8;64])->Vec<u8>{
        let mut out=self.header(2); out.extend_from_slice(&nonce); out.extend_from_slice(&public);
        out.extend_from_slice(&start.to_be_bytes()); out.extend_from_slice(&end.to_be_bytes());
        out.extend_from_slice(&issuer); out.extend_from_slice(&proof); out.extend_from_slice(&self.payload); out
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn c2_wire_contract(){
        let a=Uuid::from_bytes([1;16]); let s=Uuid::from_bytes([2;16]); let t=Uuid::from_bytes([3;16]);
        let p=vec![0x92,1,0];
        let n=Negotiation::request(a,s,t,Operation::RequestRelay,p.clone()).unwrap();
        let f=n.challenge_frame();
        assert_eq!(&f[..9],b"DRG23C2\0\x01"); assert_eq!(&f[9..25],s.as_bytes()); assert_eq!(&f[25..41],t.as_bytes()); assert_eq!(&f[41..137],&[0;96]); assert_eq!(&f[137..],p.as_slice());
        let c=n.context([7;32]); assert_eq!(hex::encode(c.request_hash),"3a1f5d019844735e7022561c990c696b384782f2b41a80f1fa6edfd41771a295");
        let g=n.grant_frame([7;32],[8;32],100,130,[9;64],[10;64]);
        assert_eq!(&g[..9],b"DRG23C2\0\x02"); assert_eq!(&g[73..105],&[7;32]); assert_eq!(&g[105..137],&[8;32]); assert_eq!(&g[137..145],&100u64.to_be_bytes()); assert_eq!(&g[145..153],&130u64.to_be_bytes()); assert_eq!(&g[153..217],&[9;64]); assert_eq!(&g[217..281],&[10;64]); assert_eq!(&g[281..],p.as_slice());
        let r=Negotiation::response(a,t,s,Operation::RequestRelay,[6;32],p.clone()).unwrap();
        assert_eq!(&r.challenge_frame()[41..73],&[6;32]); assert_ne!(r.context([7;32]).request_hash,c.request_hash);
        assert!(Negotiation::response(a,t,s,Operation::PunchHole,[0;32],p.clone()).is_err());
        assert!(Negotiation::request(a,s,s,Operation::PunchHole,p.clone()).is_err());
        assert!(Negotiation::request(a,s,t,Operation::RegisterPeer,p).is_err());
        assert!(Negotiation::request(a,s,t,Operation::PunchHole,vec![1;MAX_PAYLOAD+1]).is_err());
        assert_eq!(Negotiation::request(a,s,t,Operation::PunchHole,vec![1;MAX_PAYLOAD]).unwrap().grant_frame([7;32],[8;32],100,130,[9;64],[10;64]).len(),4096);
    }
}
RS
printf '\n/// Negociacao autenticada C2, independente do transporte.\npub mod negotiation;\n' >> "$CORE/src/lib.rs"
cat > "$DOC" <<'MD'
# DRGinfo consultoria & suporte — MEL023E3.3.1

Adaptador C2 experimental, baseline 3b42bc400. Magic DRG23C2 + NUL, tipo 1/2,
UUIDs sujeito/alvo, ticket de 32 bytes, offsets protobuf 137/281, limite 4096.
Hash SHA-256 com dominio C2, ticket e bytes originais. Pedido inicial usa ticket
zero; resposta usa ticket nao zero e identidades invertidas. Emissao HTTP e
assinaturas reutilizam request_grant e DeviceIdentity. Nenhuma nova dependencia.
O chamador deve validar tipo protobuf, origem e contexto do HealthCheck, manter
transporte e prazo, e impedir fallback. Este modulo nao autentica encaminhamento
UDP, nao implementa framing TCP/WS nem valida semantica protobuf; nao e operacional.
Teste unitario de layout, hash de referencia independente e entradas invalidas.
Assinaturas de fixture do teste de layout sao artificiais; nao representam grants.
Proximos testes: PunchHole e RequestRelay reais, resposta do destinatario.
Rollback antes do commit: remover negotiation.rs, este documento e script e a
exportacao negotiation em lib.rs. Nao usar reset/clean global.
MD
cp -- "$0" "$SELF"
# Somente teste novo, sem rede e sem alterar locks.
cargo test --locked --offline --manifest-path "$CORE/Cargo.toml" --lib negotiation::tests::c2_wire_contract
rollback=0
echo '===== MEL023E3.3.1 ADAPTADOR C2 APROVADO EM TESTE ISOLADO ====='
git status --short
