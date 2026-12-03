#!/usr/bin/env bash
# DRGinfo consultoria & suporte | MEL023E3.4.1 | adaptador D1 isolado
set -Eeuo pipefail
umask 077
ROOT="$HOME/projetos/drginfo-rustdesk-fork"
CORE=libs/drg-authorization
mkdir -p "$HOME/Downloads"
LOG="$HOME/Downloads/DRGinfo-MEL023E3.4.1-$(date -u +%Y%m%dT%H%M%SZ).log"
exec > >(tee -a "$LOG") 2>&1
fail(){ echo "ABORTADO: $*" >&2; exit 1; }
trap 'rc=$?; echo "===== FIM: status $rc | LOG: $LOG ====="' EXIT
[[ $EUID != 0 ]] || fail 'Execute sem sudo'
cd "$ROOT"
[[ $(git rev-parse --short=9 HEAD) == 9aa66f897 ]] || fail 'Baseline inesperada'
git diff --quiet -- "$CORE" Cargo.lock Cargo.toml || fail 'Alteracoes locais no nucleo'
git diff --cached --quiet || fail 'Index Git nao esta limpo'
DOC=docs/MEL023E3.4.1-ADAPTADOR-D1.md
SELF="$CORE/scripts/DRGinfo-MEL023E3.4.1-v1.0-adaptador.sh"
MOD="$CORE/src/relay_join.rs"
for f in "$DOC" "$SELF" "$MOD"; do [[ ! -e "$f" && ! -L "$f" ]] || fail "Arquivo existente: $f"; done
TMP=$(mktemp -d)
cp "$CORE/src/lib.rs" "$TMP/lib.rs"
rollback=1
trap 'rc=$?; if (( rollback )); then cp "$TMP/lib.rs" "$CORE/src/lib.rs"; rm -f -- "$DOC" "$SELF" "$MOD"; echo "Rollback local executado"; fi; rm -rf -- "$TMP"; echo "===== FIM: status $rc | LOG: $LOG ====="' EXIT
cat > "$MOD" <<'RS'
//! Envelope D1 de laboratorio, independente do transporte.
//! O chamador valida o protobuf, o servidor e conserva o mesmo stream.
use crate::{Context, Operation, request_grant, identity::{DeviceIdentity, verify}};
use sha2::{Digest, Sha256};
use uuid::Uuid;
const MAGIC: &[u8;8] = b"DRG23D1\0";
const MAX_PAYLOAD: usize = 4096 - 265;

pub struct RelayJoin {
    audience: Uuid, subject: Uuid, target: Uuid, session: Uuid, payload: Vec<u8>,
}
impl RelayJoin {
    pub fn new(audience: Uuid, subject: Uuid, target: Uuid, session: Uuid, payload: Vec<u8>) -> Result<Self,String> {
        if audience.is_nil() || subject.is_nil() || target.is_nil() || session.is_nil() || subject == target || payload.is_empty() || payload.len()>MAX_PAYLOAD {
            return Err("invalid_relay_join".into());
        }
        Ok(Self { audience,subject,target,session,payload })
    }
    fn header(&self, kind:u8)->Vec<u8>{
        let mut out=MAGIC.to_vec(); out.push(kind);
        out.extend_from_slice(self.subject.as_bytes()); out.extend_from_slice(self.target.as_bytes());
        out.extend_from_slice(self.session.as_bytes()); out
    }
    pub fn challenge_frame(&self)->Vec<u8>{
        let mut out=self.header(1); out.extend_from_slice(&[0;64]); out.extend_from_slice(&self.payload); out
    }
    fn parse_challenge(frame:&[u8])->Result<([u8;32],[u8;32]),String>{
        if frame.len()!=73 || &frame[..9]!=b"DRG23D1\0\x03" { return Err("invalid_relay_challenge".into()); }
        Ok((frame[9..41].try_into().unwrap(),frame[41..73].try_into().unwrap()))
    }
    fn context(&self, nonce:[u8;32], receipt_digest:[u8;32])->Context {
        let mut hash=Sha256::new(); hash.update(b"DRGinfo/MEL023/D/relay-join/v1\0"); hash.update(receipt_digest); hash.update(&self.payload);
        Context { audience:self.audience, subject:self.subject, target:self.target, operation:Operation::RelayJoin, request_hash:hash.finalize().into(), challenge:nonce }
    }
    /// Consome a tentativa. O desafio deve vir do mesmo stream HBBR.
    pub async fn authorize(self, central_port:u16, challenge:&[u8], identity:&DeviceIdentity, issuer:&[u8;32])->Result<Vec<u8>,String>{
        let (nonce,digest)=Self::parse_challenge(challenge)?;
        let ctx=self.context(nonce,digest); let public=identity.public_key();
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
    fn d1_wire_contract(){
        let a=Uuid::from_bytes([1;16]); let s=Uuid::from_bytes([2;16]); let t=Uuid::from_bytes([3;16]); let session=Uuid::from_bytes([4;16]);
        let p=vec![0x92,1,0];
        let n=RelayJoin::new(a,s,t,session,p.clone()).unwrap();
        let f=n.challenge_frame();
        assert_eq!(&f[..9],b"DRG23D1\0\x01"); assert_eq!(&f[9..25],s.as_bytes()); assert_eq!(&f[25..41],t.as_bytes()); assert_eq!(&f[41..57],session.as_bytes()); assert_eq!(&f[57..121],&[0;64]); assert_eq!(&f[121..],p.as_slice());
        let mut reply=b"DRG23D1\0\x03".to_vec(); reply.extend_from_slice(&[7;32]); reply.extend_from_slice(&[6;32]);
        assert_eq!(RelayJoin::parse_challenge(&reply).unwrap(),([7;32],[6;32]));
        assert!(RelayJoin::parse_challenge(&reply[..72]).is_err()); reply[8]=2; assert!(RelayJoin::parse_challenge(&reply).is_err());
        let c=n.context([7;32],[6;32]); assert_eq!(hex::encode(c.request_hash),"09fd5baffb922e80e42e56b9a61ab9d6098736c914a9f4efb0b76e818df01517");
        assert_ne!(n.context([7;32],[5;32]).request_hash,c.request_hash);
        assert!(matches!(c.operation,Operation::RelayJoin));
        let g=n.grant_frame([7;32],[8;32],100,130,[9;64],[10;64]);
        assert_eq!(&g[..9],b"DRG23D1\0\x02"); assert_eq!(&g[9..57],&f[9..57]); assert_eq!(&g[57..89],&[7;32]); assert_eq!(&g[89..121],&[8;32]); assert_eq!(&g[121..129],&100u64.to_be_bytes()); assert_eq!(&g[129..137],&130u64.to_be_bytes()); assert_eq!(&g[137..201],&[9;64]); assert_eq!(&g[201..265],&[10;64]); assert_eq!(&g[265..],p.as_slice());
        assert!(RelayJoin::new(a,s,s,session,p.clone()).is_err());
        assert!(RelayJoin::new(a,s,t,Uuid::nil(),p.clone()).is_err());
        assert!(RelayJoin::new(a,s,t,session,vec![]).is_err());
        assert!(RelayJoin::new(a,s,t,session,vec![1;MAX_PAYLOAD+1]).is_err());
        assert_eq!(RelayJoin::new(a,s,t,session,vec![1;MAX_PAYLOAD]).unwrap().grant_frame([7;32],[8;32],100,130,[9;64],[10;64]).len(),4096);
    }
}
RS
printf '\n/// Admissao autenticada D1, independente do transporte.\npub mod relay_join;\n' >> "$CORE/src/lib.rs"
cat > "$DOC" <<'MD'
# DRGinfo consultoria & suporte — MEL023E3.4.1

Adaptador D1 experimental, baseline 9aa66f897. Magic DRG23D1 + NUL, tipo
1/2/3, UUIDs sujeito/alvo/sessao, offsets protobuf 121/265, limite 4096.
Resposta tipo 3: 73 bytes, nonce e digest SHA-256 do comprovante HBBS.
Hash SHA-256 com dominio D/relay-join/v1 + NUL, digest e protobuf original.
Operacao RelayJoin; reutiliza request_grant e DeviceIdentity. Nenhuma dependencia nova.
O chamador deve validar a semantica do RequestRelay, destino, UUID e endereco,
conservar o mesmo stream autenticado e impedir fallback. O digest recebido nao
prova autenticidade do servidor por si so. O modulo nao valida o comprovante
HBBS diretamente, nao abre sockets, nao trata waiting/ready nem plano de dados.
Teste unitario de layout, hash independente, tamanho e entradas invalidas;
assinaturas artificiais apenas para layout. Nao operacional.
Proximas etapas: ingresso bilateral real e transferencia de dados.
Rollback antes do commit: remover relay_join.rs, documento, script e exportacao
relay_join em lib.rs; nao usar reset/clean global.
MD
cp -- "$0" "$SELF"
cargo test --locked --offline --manifest-path "$CORE/Cargo.toml" --lib relay_join::tests::d1_wire_contract
rollback=0
echo '===== MEL023E3.4.1 ADAPTADOR D1 APROVADO EM TESTE ISOLADO ====='
git status --short
