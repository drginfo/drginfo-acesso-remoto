#!/usr/bin/env bash
# DRGinfo consultoria & suporte | MEL023E3.2 v1.2 | 03/12/2026
# Adaptador C1 independente + teste UDP real com HBBS e Central descartaveis.
set -Eeuo pipefail
umask 077
ROOT="$HOME/projetos/drginfo-rustdesk-fork"
SERVER="$HOME/projetos/drginfo-rustdesk-server"
CENTRAL="$HOME/projetos/drginfo-central-acesso-remoto"
CORE="$ROOT/libs/drg-authorization"
PY="$CENTRAL/.venv-mel023e/bin/python"
mkdir -p "$HOME/Downloads"
LOG="$HOME/Downloads/DRGinfo-MEL023E3.2-v1.2-$(date -u +%Y%m%dT%H%M%SZ).log"
exec > >(tee -a "$LOG") 2>&1
fail(){ echo "ABORTADO: $*" >&2; exit 1; }
trap 'rc=$?; echo "===== FIM: status $rc | LOG: $LOG ====="' EXIT
[[ $EUID != 0 ]] || fail 'Execute sem sudo'
cd "$ROOT"
[[ $(git rev-parse --short=9 HEAD) == 99432264d ]] || fail 'Baseline cliente inesperada'
[[ $(git -C "$SERVER" rev-parse --short=7 HEAD) == 28ceae7 ]] || fail 'Baseline servidor inesperada'
[[ $(git -C "$CENTRAL" rev-parse --short=7 HEAD) == f7c1bf2 ]] || fail 'Baseline Central inesperada'
[[ -x "$PY" ]] || fail 'Venv da Central ausente'
git diff --quiet -- libs/drg-authorization Cargo.lock || fail 'Alteracoes locais no nucleo'
git diff --cached --quiet || fail 'Index Git nao esta limpo'
# Reutilizar o binario de laboratorio previamente homologado, sem rebuild.
HBBS=${HBBS_LAB_BIN:-}
if [[ -z "$HBBS" ]]; then
  for candidate in "$SERVER/target/debug/hbbs" "$SERVER/target/release/hbbs"; do
    if [[ -x "$candidate" ]]; then HBBS=$candidate; break; fi
  done
fi
[[ -n "$HBBS" && -x "$HBBS" ]] || fail 'Binario HBBS de laboratorio nao encontrado; informe HBBS_LAB_BIN com o caminho do binario C1/D homologado'
HBBS=$(realpath "$HBBS")
[[ -f "$SERVER/tests/mel023c1_integration.py" ]] || fail 'Harness C1 ausente'
# Usar o protobuf exato do servidor para determinar os campos do teste.
PROTO="$SERVER/libs/hbb_common/protos/rendezvous.proto"
[[ -f "$PROTO" ]] || fail 'Protobuf servidor ausente'
DOC="$ROOT/docs/MEL023E3.2-REGISTRO-HBBS.md"
SELF="$CORE/scripts/DRGinfo-MEL023E3.2-v1.2-registro.sh"
for f in "$CORE/src/registration.rs" "$CORE/examples/lab_c1.rs" "$CORE/tests/lab_c1.py" "$DOC" "$SELF"; do [[ ! -e "$f" ]] || fail "Arquivo existente: $f"; done
TMP=$(mktemp -d)
cp "$CORE/src/lib.rs" "$TMP/lib.rs"
cp "$CORE/Cargo.toml" "$TMP/core.toml"
cp "$CORE/Cargo.lock" "$TMP/core.lock"
cp Cargo.lock "$TMP/root.lock"
rollback=1
trap 'rc=$?; if (( rollback )); then cp "$TMP/lib.rs" "$CORE/src/lib.rs"; cp "$TMP/core.toml" "$CORE/Cargo.toml"; cp "$TMP/core.lock" "$CORE/Cargo.lock"; cp "$TMP/root.lock" "$ROOT/Cargo.lock"; rm -f -- "$CORE/src/registration.rs" "$CORE/examples/lab_c1.rs" "$CORE/tests/lab_c1.py" "$DOC" "$SELF"; echo "Rollback local da etapa executado"; fi; rm -rf -- "$TMP"; echo "===== FIM: status $rc | LOG: $LOG ====="' EXIT
# Base64 ja consta dos locks. Uso somente no exemplo que interpreta protobuf.
sed -i '/^\[dev-dependencies\]$/a base64 = "=0.22.1"' "$CORE/Cargo.toml"
printf '\n/// Registro autenticado C1, sem dependencia do motor RustDesk.\npub mod registration;\n' >> "$CORE/src/lib.rs"
cat > "$CORE/src/registration.rs" <<'RS'
//! Envelope UDP C1. O chamador conserva o mesmo socket e os bytes protobuf.
//! Exclusivo de laboratorio; nenhuma ativacao automatica no cliente.
use crate::{Context, Operation, hash_payload, request_grant, identity::{DeviceIdentity, verify}};
use uuid::Uuid;

const MAGIC: &[u8; 8] = b"DRG23C1\0";
const MAX_PAYLOAD: usize = 4096 - 233;

pub struct Registration {
    audience: Uuid,
    subject: Uuid,
    operation: Operation,
    payload: Vec<u8>,
}
impl Registration {
    pub fn new(audience: Uuid, subject: Uuid, operation: Operation, payload: Vec<u8>) -> Result<Self, String> {
        if audience.is_nil() || subject.is_nil() || payload.is_empty() || payload.len() > MAX_PAYLOAD
            || !matches!(operation, Operation::RegisterPeer | Operation::RegisterPk) {
            return Err("invalid_registration".into());
        }
        Ok(Self { audience, subject, operation, payload })
    }
    fn header(&self, kind: u8) -> Vec<u8> {
        let mut out = MAGIC.to_vec();
        out.push(kind);
        out.extend_from_slice(self.subject.as_bytes());
        out
    }
    pub fn challenge_frame(&self) -> Vec<u8> {
        let mut out = self.header(1);
        out.extend_from_slice(&[0; 64]);
        out.extend_from_slice(&self.payload);
        out
    }
    /// Usar nonce do HealthCheck C1 recebido no mesmo socket UDP.
    /// Consome a tentativa: o chamador nao deve reenviar grants nem usar fallback.
    pub async fn authorize(self, central_port: u16, nonce: [u8; 32], identity: &DeviceIdentity,
                           issuer: &[u8; 32]) -> Result<Vec<u8>, String> {
        let context = Context { audience: self.audience, subject: self.subject,
            target: Uuid::nil(), operation: self.operation,
            request_hash: hash_payload(&self.payload), challenge: nonce };
        let public = identity.public_key();
        let grant = request_grant(central_port, &context, &public,
            |m| identity.sign(m), |m,s| verify(issuer,m,s)).await?;
        let mut out = self.header(2);
        out.extend_from_slice(&nonce);
        out.extend_from_slice(&public);
        out.extend_from_slice(&grant.not_before.to_be_bytes());
        out.extend_from_slice(&grant.expires.to_be_bytes());
        out.extend_from_slice(&grant.issuer_signature);
        out.extend_from_slice(&grant.device_signature);
        out.extend_from_slice(&self.payload);
        Ok(out)
    }
}
RS
cat > "$CORE/examples/lab_c1.rs" <<'RS'
//! Teste de transporte local; parser protobuf minimo restrito ao fixture.
use drg_authorization::{Operation, identity::DeviceIdentity, registration::Registration};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::Deserialize;
use std::{io::{self, Read}, time::Duration};
use tokio::{net::UdpSocket, time::timeout};
use uuid::Uuid;

#[derive(Deserialize)]
struct Input { central_port: u16, hbbs_port: u16, audience: String, subject: String,
    material: String, issuer: String, payload: String, health_field: u64, token_field: u64 }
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
    let registration = Registration::new(Uuid::parse_str(&i.audience).unwrap(),
        Uuid::parse_str(&i.subject).unwrap(), Operation::RegisterPk, hex::decode(i.payload).unwrap()).unwrap();
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    rt.block_on(async {
        let sock = UdpSocket::bind(("127.0.0.1",0)).await.unwrap();
        sock.connect(("127.0.0.1",i.hbbs_port)).await.unwrap();
        let mut buf = [0u8;4097];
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
        println!("{}",serde_json::json!({"reply":hex::encode(&buf[..n])}));
    });
}
RS
cat > "$CORE/tests/lab_c1.py" <<'PY'
"""Central real + HBBS C1 real + cliente Rust. Nenhuma chave operacional."""
import base64, json, os, re, socket, subprocess, sys, tempfile, time
from datetime import timedelta
from pathlib import Path
from uuid import uuid4
from wsgiref.simple_server import make_server, WSGIRequestHandler
os.environ['DRG_TEST']='1'
os.environ['DJANGO_SETTINGS_MODULE']='central.settings_mel023e_lab'
import django
django.setup()
from django.conf import settings
from django.core.management import call_command
from django.core.wsgi import get_wsgi_application
from django.contrib.auth import get_user_model
from django.test import override_settings
from django.utils import timezone
from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey
from access_control.service import approve, revoke
from core.models import Organization, Device, Membership, AuditEvent
sys.path.insert(0, str(Path(sys.argv[3])/'tests'))
from mel023c1_integration import field, unpack

assert settings.DATABASES['default']['ENGINE']=='django.db.backends.sqlite3'
assert settings.DATABASES['default']['NAME']==':memory:'
assert settings.DRG_MEL023E_LAB is True
assert settings.ROOT_URLCONF=='central.urls_mel023e_lab'
call_command('migrate',verbosity=0,interactive=False)
client,hbbs=map(str,sys.argv[1:3])
proto=Path(sys.argv[4]).read_text()
# O nome do campo oneof pode variar; o tipo HealthCheck identifica o campo.
# Remover comentarios e delimitar mensagens por chaves, inclusive oneof.
proto=re.sub(r'/\*.*?\*/|//[^\n]*', '', proto, flags=re.S)
def message_body(name):
    match=re.search(r'\bmessage\s+'+re.escape(name)+r'\s*\{',proto)
    if not match: raise RuntimeError('Mensagem protobuf ausente: '+name)
    start=match.end(); depth=1
    for i in range(start,len(proto)):
        if proto[i]=='{': depth+=1
        elif proto[i]=='}':
            depth-=1
            if depth==0: return proto[start:i]
    raise RuntimeError('Mensagem protobuf incompleta: '+name)
def unique_field(body, pattern, label):
    values=re.findall(pattern,body)
    if len(values)!=1: raise RuntimeError('Campo protobuf ausente ou ambiguo: '+label)
    return int(values[0])
health=unique_field(message_body('RendezvousMessage'),r'\bHealthCheck\s+\w+\s*=\s*(\d+)\s*(?:\[[^\]]*\]\s*)?;', 'HealthCheck')
token=unique_field(message_body('HealthCheck'),r'\b(?:string|bytes)\s+token\s*=\s*(\d+)\s*(?:\[[^\]]*\]\s*)?;', 'HealthCheck.token')
print(f'Protobuf C1: HealthCheck={health}; token={token}',flush=True)
class Quiet(WSGIRequestHandler):
    def log_message(self,*args): pass
http=None
for p in range(32000,32100):
    try: http=make_server('127.0.0.1',p,get_wsgi_application(),handler_class=Quiet); break
    except OSError: continue
assert http is not None
http.timeout=.1
# Reservar portas adjacentes antes de iniciar o filho; nao tocar servicos existentes.
port=None
for p in range(32200,32990,5):
    sockets=[]
    try:
        for kind,n in [(socket.SOCK_DGRAM,p)]+[(socket.SOCK_STREAM,n) for n in range(p-1,p+4)]:
            s=socket.socket(socket.AF_INET,kind); sockets.append(s); s.bind(('127.0.0.1',n))
        port=p; break
    except OSError: pass
    finally:
        for s in sockets: s.close()
assert port is not None
with http,tempfile.TemporaryDirectory(prefix='drg-mel023c1-') as tmp:
    lab=Path(tmp); assert lab.name.startswith('drg-mel023c1-') and lab.stat().st_mode & 0o077 == 0
    issuer=Ed25519PrivateKey.generate(); seed=lab/'issuer.seed'
    seed.write_bytes(issuer.private_bytes_raw()); seed.chmod(0o600)
    aud=uuid4(); org=Organization.objects.create(name='MEL023E32 lab')
    admin=get_user_model().objects.create_user(username='e32-lab')
    Membership.objects.create(user=admin,organization=org,role='admin')
    device=Device.objects.create(organization=org,rustdesk_id='123456789')
    key=json.loads(subprocess.check_output([client,'--generate-lab'],timeout=5))
    approve(admin,device.pk,bytes.fromhex(key['public']),timezone.now()+timedelta(days=1))
    public=issuer.public_key().public_bytes_raw()
    env={k:os.environ[k] for k in ('PATH','LANG','LC_ALL','LD_LIBRARY_PATH') if k in os.environ}
    env.update(HOME=tmp,XDG_CONFIG_HOME=tmp,DRG_MEL023C1_LAB='1',
        DB_URL=str(lab/'db-mel023c1.sqlite3'),DRG_MEL023C1_AUDIENCE=str(aud),
        DRG_MEL023C1_ISSUER_PUBLIC=base64.b64encode(public).decode(),
        DRG_MEL023C1_BINDINGS=f'{device.pk}={device.rustdesk_id}',RUST_LOG='info')
    # Chave RustDesk de fixture distinta da identidade de autorizacao.
    rd_public=Ed25519PrivateKey.generate().public_key().public_bytes_raw()
    payload=field(15,field(1,device.rustdesk_id.encode())+field(2,uuid4().bytes)+field(3,rd_public))
    fixture=dict(central_port=http.server_port,hbbs_port=port,audience=str(aud),subject=str(device.pk),
        material=key['material'],issuer=public.hex(),payload=payload.hex(),health_field=health,token_field=token)
    def run_client():
        proc=subprocess.Popen([client],stdin=subprocess.PIPE,stdout=subprocess.PIPE,stderr=subprocess.PIPE,text=True)
        try:
            proc.stdin.write(json.dumps(fixture)); proc.stdin.close()
            deadline=time.monotonic()+20
            while proc.poll() is None and time.monotonic()<deadline: http.handle_request()
            if proc.poll() is None: raise RuntimeError('Rust client timeout')
            output=proc.stdout.read(); err=proc.stderr.read()
            if proc.returncode: raise RuntimeError('Rust client failed: '+err[:2000])
            return json.loads(output)
        finally:
            if proc.poll() is None: proc.kill()
            proc.wait(); proc.stdout.close(); proc.stderr.close()
    with (lab/'hbbs.log').open('wb') as output, override_settings(DRG_ACCESS_SIGNING_KEY_FILE=str(seed),DRG_ACCESS_AUDIENCES=(aud,)):
        proc=subprocess.Popen([hbbs,'-p',str(port)],cwd=lab,env=env,stdout=output,stderr=subprocess.STDOUT)
        try:
            # C1 fecha TCP; aguardar inicializacao do banco novo, sem sondagem TCP.
            deadline=time.monotonic()+15
            while not (lab/'id_ed25519.pub').is_file() or not (lab/'db-mel023c1.sqlite3').is_file():
                if proc.poll() is not None or time.monotonic()>deadline: raise RuntimeError('HBBS startup failed')
                time.sleep(.1)
            time.sleep(.5)
            assert proc.poll() is None
            result=run_client()
            reply=unpack(bytes.fromhex(result['reply']))
            assert 16 in reply and unpack(reply[16]).get(1,0)==0, 'HBBS RegisterPk rejected'
            print('OK: cliente Rust registrou RegisterPk no HBBS C1 via UDP e Central HTTP',flush=True)
            revoke(admin,device.pk)
            assert run_client()=={'denied':True}
            assert AuditEvent.objects.filter(action='access.issue',outcome='ok').count()==1
            assert AuditEvent.objects.filter(action='access.issue',outcome='denied').count()==1
            print('OK: identidade revogada nao obteve grant; nenhum fallback',flush=True)
        except BaseException:
            output.flush(); print('\n'.join((lab/'hbbs.log').read_text(errors='replace').splitlines()[-30:]),flush=True); raise
        finally:
            if proc.poll() is None:
                proc.terminate()
                try: proc.wait(timeout=5)
                except subprocess.TimeoutExpired: proc.kill(); proc.wait()
PY
# Apenas resolucao de dependencias, preservando as versoes ja fixadas.
cargo metadata --offline --format-version 1 --manifest-path "$CORE/Cargo.toml" --filter-platform x86_64-unknown-linux-gnu > "$TMP/core.json"
cargo metadata --offline --format-version 1 --filter-platform x86_64-unknown-linux-gnu > "$TMP/root.json"
packages(){ awk '/^\[\[package\]\]/{if(n!="")print n,v,s;n=v=s="";next} /^name = /{n=$0} /^version = /{if(n!="")v=$0} /^source = /{s=$0} END{if(n!="")print n,v,s}' "$1" | LC_ALL=C sort -u; }
for pair in core root; do
  if [[ $pair == core ]]; then new="$CORE/Cargo.lock"; else new=Cargo.lock; fi
  packages "$TMP/$pair.lock" > "$TMP/old"; packages "$new" > "$TMP/new"
  cmp -s "$TMP/old" "$TMP/new" || fail "Versoes/fontes alteradas: $pair"
done
echo '===== COMPILACAO ISOLADA C1 ====='
cargo build --locked --offline --manifest-path "$CORE/Cargo.toml" --example lab_c1
BIN="$CORE/target/debug/examples/lab_c1"
[[ -x "$BIN" ]] || fail 'Executavel de teste nao encontrado'
echo '===== REGISTRO UDP C1 REAL ====='
(cd "$CENTRAL/backend"; PYTHONPATH="$CENTRAL/backend" "$PY" "$CORE/tests/lab_c1.py" "$BIN" "$HBBS" "$SERVER" "$PROTO")
cat > "$DOC" <<'MD'
# DRGinfo consultoria & suporte
## MEL023E3.2 — Registro autenticado C1 (03/12/2026)

Baseline cliente 99432264d; servidor 28ceae7; Central f7c1bf2.
Adaptador `registration.rs` conserva payload protobuf, gera envelope de desafio
C1 e envelope autenticado, usa identidade e emissao HTTP existentes. O transporte
mantem o mesmo socket; o exemplo isolado implementa UDP loopback e parser de
fixture, nao substitui o protobuf nativo do cliente. Base64 apenas no exemplo.
Revisao v1.2: diretorio temporario com prefixo drg-mel023c1- e modo privado,
conforme contrato do HBBS. Revisao v1.1: campo HealthCheck identificado pelo tipo, nao pelo nome
fixo; mensagens delimitadas por chaves e campos ambiguos rejeitados.
Teste novo: RegisterPk real e negativa apos revogacao, com Central SQLite em
memoria, HBBS descartavel e chaves efemeras. Nenhum fallback legado.
O binario HBBS previamente compilado e reutilizado; o hash Git do repositorio
nao atesta por si so a origem do executavel. Sem deploy ou alteracao de servicos.
RegisterPeer, integracao ao mediador RustDesk, persistencia segura, autenticacao
do servidor/desafio em rede hostil e homologacao Windows ainda pendentes.
Rollback automatico da etapa antes da conclusao, sem remover cache.
MD
cp -- "$(realpath "$0")" "$SELF"
rollback=0
echo '===== MEL023E3.2 REGISTERPK APROVADO EM LABORATORIO ====='
git status --short
