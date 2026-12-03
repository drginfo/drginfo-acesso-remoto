#!/usr/bin/env bash
# DRGinfo consultoria & suporte | MEL023E3.2 v1.3 | 03/12/2026
# RegisterPeer: reutiliza adaptador C1 e preserva teste RegisterPk aprovado.
set -Eeuo pipefail
umask 077
ROOT="$HOME/projetos/drginfo-rustdesk-fork"
SERVER="$HOME/projetos/drginfo-rustdesk-server"
CENTRAL="$HOME/projetos/drginfo-central-acesso-remoto"
CORE="$ROOT/libs/drg-authorization"
PY="$CENTRAL/.venv-mel023e/bin/python"
mkdir -p "$HOME/Downloads"
LOG="$HOME/Downloads/DRGinfo-MEL023E3.2-v1.3-$(date -u +%Y%m%dT%H%M%SZ).log"
exec > >(tee -a "$LOG") 2>&1
fail(){ echo "ABORTADO: $*" >&2; exit 1; }
trap 'rc=$?; echo "===== FIM: status $rc | LOG: $LOG ====="' EXIT
[[ $EUID != 0 ]] || fail 'Execute sem sudo'
cd "$ROOT"
[[ $(git rev-parse --short=9 HEAD) == 99432264d ]] || fail 'Baseline cliente inesperada'
[[ $(git -C "$SERVER" rev-parse --short=7 HEAD) == 28ceae7 ]] || fail 'Baseline servidor inesperada'
[[ $(git -C "$CENTRAL" rev-parse --short=7 HEAD) == f7c1bf2 ]] || fail 'Baseline Central inesperada'
[[ -x "$PY" ]] || fail 'Venv da Central ausente'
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
PROTO="$SERVER/libs/hbb_common/protos/rendezvous.proto"
[[ -f "$PROTO" ]] || fail 'Protobuf ausente'
DOC="$ROOT/docs/MEL023E3.2-REGISTRO-HBBS.md"
SELF="$CORE/scripts/DRGinfo-MEL023E3.2-v1.3-registro.sh"
EX="$CORE/examples/lab_c1_peer.rs"
TEST="$CORE/tests/lab_c1_peer.py"
[[ -f "$CORE/src/registration.rs" && -f "$DOC" ]] || fail 'Etapa v1.2 ausente'
for f in "$EX" "$TEST" "$SELF"; do [[ ! -e "$f" ]] || fail "Arquivo existente: $f"; done
TMP=$(mktemp -d)
cp "$DOC" "$TMP/doc"
rollback=1
trap 'rc=$?; if (( rollback )); then cp "$TMP/doc" "$DOC"; rm -f -- "$EX" "$TEST" "$SELF"; echo "Rollback local da v1.3 executado"; fi; rm -rf -- "$TMP"; echo "===== FIM: status $rc | LOG: $LOG ====="' EXIT
cat > "$EX" <<'RS'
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
RS
cat > "$TEST" <<'PY'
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
peer=unique_field(message_body('RendezvousMessage'),r'\bRegisterPeer\s+\w+\s*=\s*(\d+)\s*;', 'RegisterPeer')
peer_response=unique_field(message_body('RendezvousMessage'),r'\bRegisterPeerResponse\s+\w+\s*=\s*(\d+)\s*;', 'RegisterPeerResponse')
peer_id=unique_field(message_body('RegisterPeer'),r'\bstring\s+id\s*=\s*(\d+)\s*;', 'RegisterPeer.id')
request_pk=unique_field(message_body('RegisterPeerResponse'),r'\bbool\s+request_pk\s*=\s*(\d+)\s*;', 'RegisterPeerResponse.request_pk')
print(f'Protobuf C1: RegisterPeer={peer}; resposta={peer_response}; request_pk={request_pk}',flush=True)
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
        material=key['material'],issuer=public.hex(),payload=payload.hex(),
        peer_payload=field(peer,field(peer_id,device.rustdesk_id.encode())).hex(),health_field=health,token_field=token)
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
            assert len(result['replies'])==2
            pk, peer_reply = [unpack(bytes.fromhex(x)) for x in result['replies']]
            assert 16 in pk and unpack(pk[16]).get(1,0)==0, 'RegisterPk prerequisite failed'
            assert peer_response in peer_reply, 'RegisterPeer response absent'
            assert unpack(peer_reply[peer_response]).get(request_pk,0)==0, 'HBBS requests public key again'
            assert AuditEvent.objects.filter(action='access.issue',outcome='ok').count()==2
            print('OK: RegisterPeer autenticado via UDP no mesmo socket do RegisterPk; HBBS nao solicitou nova chave',flush=True)
            print('OK: Central emitiu duas concessoes (pre-requisito e RegisterPeer)',flush=True)
        except BaseException:
            output.flush(); print('\n'.join((lab/'hbbs.log').read_text(errors='replace').splitlines()[-30:]),flush=True); raise
        finally:
            if proc.poll() is None:
                proc.terminate()
                try: proc.wait(timeout=5)
                except subprocess.TimeoutExpired: proc.kill(); proc.wait()
PY
cargo build --locked --offline --manifest-path "$CORE/Cargo.toml" --example lab_c1_peer
BIN="$CORE/target/debug/examples/lab_c1_peer"
[[ -x "$BIN" ]] || fail 'Executavel ausente'
(cd "$CENTRAL/backend"; PYTHONPATH="$CENTRAL/backend" "$PY" "$TEST" "$BIN" "$HBBS" "$SERVER" "$PROTO")
cat >> "$DOC" <<'MD'

### v1.3 — RegisterPeer
Novo exemplo `examples/lab_c1_peer.rs` e harness `tests/lab_c1_peer.py`.
Reutiliza `registration.rs` sem alteracoes, RegisterPk como pre-requisito no
mesmo socket UDP e RegisterPeer com novo desafio e nova concessao. Verifica
RegisterPeerResponse sem solicitacao de nova chave e duas emissoes na Central.
Sem repetir negativa de revogacao ja homologada. Sem novas dependencias.
Integracao ao mediador e Windows continuam pendentes. Rollback remove apenas
arquivos novos desta revisao e restaura a documentacao anterior.
MD
cp -- "$(realpath "$0")" "$SELF"
rollback=0
echo '===== MEL023E3.2 REGISTERPEER APROVADO EM LABORATORIO ====='
git status --short
