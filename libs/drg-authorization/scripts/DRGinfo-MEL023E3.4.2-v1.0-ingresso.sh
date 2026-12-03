#!/usr/bin/env bash
# DRGinfo consultoria & suporte | MEL023E3.4.2 v1.0 | 03/12/2026
# RequestRelay: iniciador e respondente Rust, transporte C2 existente.
set -Eeuo pipefail
umask 077
ROOT="$HOME/projetos/drginfo-rustdesk-fork"
SERVER="$HOME/projetos/drginfo-rustdesk-server"
CENTRAL="$HOME/projetos/drginfo-central-acesso-remoto"
CORE="$ROOT/libs/drg-authorization"
PY="$CENTRAL/.venv-mel023e/bin/python"
mkdir -p "$HOME/Downloads"
LOG="$HOME/Downloads/DRGinfo-MEL023E3.4.2-v1.0-$(date -u +%Y%m%dT%H%M%SZ).log"
exec > >(tee -a "$LOG") 2>&1
fail(){ echo "ABORTADO: $*" >&2; exit 1; }
trap 'rc=$?; echo "===== FIM: status $rc | LOG: $LOG ====="' EXIT
[[ $EUID != 0 ]] || fail 'Execute sem sudo'
cd "$ROOT"
[[ $(git rev-parse --short=9 HEAD) == 9aa66f897 ]] || fail 'Baseline cliente inesperada'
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
HBBR=${HBBR_LAB_BIN:-}
if [[ -z "$HBBR" ]]; then
  for candidate in "$SERVER/target/debug/hbbr" "$SERVER/target/release/hbbr"; do
    if [[ -x "$candidate" ]]; then HBBR=$candidate; break; fi
  done
fi
[[ -n "$HBBR" && -x "$HBBR" ]] || fail 'Binario HBBR de laboratorio ausente'
HBBR=$(realpath "$HBBR")
[[ -f "$SERVER/tests/mel023c1_integration.py" ]] || fail 'Harness C1 ausente'
PROTO="$SERVER/libs/hbb_common/protos/rendezvous.proto"
[[ -f "$PROTO" ]] || fail 'Protobuf ausente'
[[ -f "$CORE/src/negotiation.rs" ]] || fail 'Adaptador C2 ausente'
[[ -f "$SERVER/tests/mel023c2_integration.py" ]] || fail 'Harness C2 ausente'
DOC="$ROOT/docs/MEL023E3.4.2-INGRESSO-HBBR.md"
SELF="$CORE/scripts/DRGinfo-MEL023E3.4.2-v1.0-ingresso.sh"
EX="$CORE/examples/lab_d1_join.rs"
TEST="$CORE/tests/lab_d1_join.py"
for f in "$DOC" "$SELF" "$EX" "$TEST"; do [[ ! -e "$f" && ! -L "$f" ]] || fail "Arquivo existente: $f"; done
rollback=1
trap 'rc=$?; if (( rollback )); then rm -f -- "$DOC" "$SELF" "$EX" "$TEST"; echo "Rollback restrito a E3.4.2 executado"; fi; echo "===== FIM: status $rc | LOG: $LOG ====="' EXIT
cat > "$EX" <<'RS'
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
RS
cat > "$TEST" <<'PYCODE'
"""Central real + HBBS C1 real + cliente Rust. Nenhuma chave operacional."""
import hashlib, base64, json, os, re, select, socket, subprocess, sys, tempfile, time
from datetime import timedelta
from pathlib import Path
from uuid import UUID, uuid4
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
from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey, Ed25519PublicKey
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
# Campos confirmados pelo harness MEL023D homologado; conferir o schema local.
relay_field=unique_field(message_body('RendezvousMessage'),r'\bRequestRelay\s+\w+\s*=\s*(\d+)\s*;', 'RequestRelay')
assert relay_field==18, 'Contrato RequestRelay divergente'
from mel023c2_integration import Stream, token as c2_token, number
from contextlib import ExitStack
from mel023d_integration import process as lab_process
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
for p in range(32200,32990,8):
    sockets=[]
    try:
        for kind,n in [(socket.SOCK_DGRAM,p)]+[(socket.SOCK_STREAM,n) for n in range(p-1,p+7)]:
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
    aud=uuid4(); relay_aud=uuid4(); receipts=lab/'mel023d-receipts'; receipts.mkdir(mode=0o700); org=Organization.objects.create(name='MEL023E32 lab')
    admin=get_user_model().objects.create_user(username='e32-lab')
    Membership.objects.create(user=admin,organization=org,role='admin')
    devices=[Device.objects.create(organization=org,rustdesk_id=x) for x in ('123456789','987654321')]
    third=Device.objects.create(organization=org,rustdesk_id='555555555')
    third_key=json.loads(subprocess.check_output([client,'--generate-lab'],timeout=5))
    approve(admin,third.pk,bytes.fromhex(third_key['public']),timezone.now()+timedelta(days=1))
    keys=[json.loads(subprocess.check_output([client,'--generate-lab'],timeout=5)) for _ in devices]
    for d,k in zip(devices,keys):
        approve(admin,d.pk,bytes.fromhex(k['public']),timezone.now()+timedelta(days=1))
    public=issuer.public_key().public_bytes_raw()
    env={k:os.environ[k] for k in ('PATH','LANG','LC_ALL','LD_LIBRARY_PATH') if k in os.environ}
    env.update(HOME=tmp,XDG_CONFIG_HOME=tmp,DRG_MEL023C1_LAB='1',DRG_MEL023C2_LAB='1',
        DRG_MEL023D_LAB='1',DRG_MEL023D_AUDIENCE=str(relay_aud),DRG_MEL023C2_RELAY=f'127.0.0.1:{port+4}',DB_URL=str(lab/'db-mel023c1.sqlite3'),
        DRG_MEL023C1_AUDIENCE=str(aud),DRG_MEL023C1_ISSUER_PUBLIC=base64.b64encode(public).decode(),
        DRG_MEL023C1_BINDINGS=';'.join(f'{d.pk}={d.rustdesk_id}' for d in [*devices,third]),RUST_LOG='info')
    def fixture(index,payload,c2=False,nonce=None,ticket=None):
        return dict(central_port=http.server_port,audience=str(aud),subject=str(devices[index].pk),
            target=str(devices[1-index].pk),material=keys[index]['material'],issuer=public.hex(),
            payload=payload.hex(),nonce=None if nonce is None else nonce.hex(),ticket=None if ticket is None else ticket.hex(),c2=c2)
    def rust(f):
        proc=subprocess.Popen([client],stdin=subprocess.PIPE,stdout=subprocess.PIPE,stderr=subprocess.PIPE,text=True)
        try:
            proc.stdin.write(json.dumps(f));proc.stdin.close()
            deadline=time.monotonic()+10
            while proc.poll() is None and time.monotonic()<deadline: http.handle_request()
            if proc.poll() is None: raise RuntimeError('Rust timeout')
            result=proc.stdout.read()
            if proc.returncode: raise RuntimeError('Rust adapter failed: '+proc.stderr.read()[:1500])
            return bytes.fromhex(json.loads(result)['frame'])
        finally:
            if proc.poll() is None: proc.kill()
            proc.wait();proc.stdout.close();proc.stderr.close()
    def nonce(raw,prefix):
        t=c2_token(raw); assert t.startswith(prefix),'Unexpected challenge'
        n=base64.b64decode(t[len(prefix):],validate=True);assert len(n)==32;return n
    with (lab/'hbbs.log').open('wb') as output, override_settings(DRG_ACCESS_SIGNING_KEY_FILE=str(seed),DRG_ACCESS_AUDIENCES=(aud,relay_aud)), ExitStack() as stack:
        proc=subprocess.Popen([hbbs,'-p',str(port)],cwd=lab,env=env,stdout=output,stderr=subprocess.STDOUT)
        try:
            deadline=time.monotonic()+15
            while not (lab/'id_ed25519.pub').is_file() or not (lab/'db-mel023c1.sqlite3').is_file():
                if proc.poll() is not None or time.monotonic()>deadline: raise RuntimeError('HBBS startup failed')
                time.sleep(.1)
            time.sleep(.5);assert proc.poll() is None
            relay_port=port+4
            pub=(lab/'id_ed25519.pub').read_bytes().strip()
            relay_env=dict(env,DRG_MEL023D_HBBS_PUBLIC=pub.decode())
            stack.enter_context(lab_process(Path(sys.argv[5]),relay_port,relay_env,lab,'hbbr'))
            socks=[]
            for index,d in enumerate(devices):
                sock=stack.enter_context(socket.socket(socket.AF_INET,socket.SOCK_DGRAM));sock.bind(('127.0.0.1',0));sock.connect(('127.0.0.1',port));sock.settimeout(5);socks.append(sock)
                rd=Ed25519PrivateKey.generate().public_key().public_bytes_raw()
                payload=field(15,field(1,d.rustdesk_id.encode())+field(2,uuid4().bytes)+field(3,rd))
                sock.send(rust(fixture(index,payload)))
                n=nonce(sock.recv(4097),b'DRG23C1:')
                sock.send(rust(fixture(index,payload,nonce=n)))
                reply=unpack(sock.recv(4097));assert 16 in reply and unpack(reply[16]).get(1,0)==0
            print('OK: dois registros C1 como pre-requisito',flush=True)
            # Mesmo formato do harness MEL023D homologado.
            pub=(lab/'id_ed25519.pub').read_bytes().strip()
            assert len(base64.b64decode(pub,validate=True))==32
            session=str(uuid4()).encode()
            expected_relay=f'127.0.0.1:{port+4}'.encode()
            payload=field(18,field(1,devices[1].rustdesk_id.encode())+field(2,session)+number(5,1)+field(6,pub)+number(7,1))
            print('C2: RequestRelay com UUID canonico, chave publica e secure',flush=True)
            with Stream(port) as stream:
                stream.send(rust(fixture(0,payload,c2=True)))
                n=nonce(stream.recv(),b'DRG23C2:')
                stream.send(rust(fixture(0,payload,c2=True,nonce=n)))
                assert AuditEvent.objects.filter(action='access.issue',outcome='ok').count()==3
                print('C2: terceira concessao emitida; aguardando encaminhamento ou resposta HBBS',flush=True)
                # Nao aumentar o timeout: observar ambos os canais para distinguir
                # recusa/fechamento do iniciador de ausencia de encaminhamento.
                ready,_,_=select.select([socks[1],stream.sock],[],[],5)
                if socks[1] not in ready:
                    if stream.sock in ready:
                        try:
                            reply=stream.recv()
                            print('C2: resposta antecipada HBBS; campos protobuf:',sorted(unpack(reply)),flush=True)
                        except Exception as exc:
                            print('C2: canal iniciador encerrado:',type(exc).__name__,flush=True)
                    raise RuntimeError('C2: encaminhamento ausente')
                t=c2_token(socks[1].recv(4097));assert t.startswith(b'DRG23C2F:'),'Forward absent'
                raw=base64.b64decode(t[9:],validate=True)
                assert len(raw)>48 and raw[:32]!=bytes(32) and raw[32:48]==devices[0].pk.bytes
                info=unpack(unpack(raw[48:])[18])
                assert info[2]==session and info[4]==expected_relay, 'UUID ou relay divergente'
                print('OK: UUID da sessao e endereco HBBR escolhido pelo servidor conferidos',flush=True)
                assert AuditEvent.objects.filter(action='access.issue',outcome='ok').count()==3
                print('OK: iniciador Rust obteve grant C2 HTTP e HBBS encaminhou RequestRelay ao destinatario correto',flush=True)
                print('OK: ticket nao nulo e UUID do solicitante vinculados ao encaminhamento',flush=True)
                ticket=raw[:32]
                path=receipts/(session.decode()+'.receipt')
                assert not path.exists(), 'Comprovante prematuro'
                response=field(19,field(1,info[3])+field(2,session)+field(3,expected_relay)+field(4,devices[1].rustdesk_id.encode())+field(7,b'1.5.3'))
                with Stream(port,ws=True) as responder:
                    responder.send(rust(fixture(1,response,c2=True,ticket=ticket)))
                    n=nonce(responder.recv(),b'DRG23C2:')
                    responder.send(rust(fixture(1,response,c2=True,nonce=n,ticket=ticket)))
                    assert c2_token(responder.recv())==b'DRG23C2:accepted'
                result=unpack(unpack(stream.recv())[19])
                assert result[2]==session and result[3]==expected_relay
                assert AuditEvent.objects.filter(action='access.issue',outcome='ok').count()==4
                print('OK: resposta Rust do destinatario aceita e entregue ao iniciador original',flush=True)
                proof=path.read_bytes()
                assert len(proof)==146 and proof[:8]==b'DRG23DR\0'
                assert proof[8:24]==relay_aud.bytes and proof[24:40]==UUID(session.decode()).bytes
                assert proof[40:56]==devices[0].pk.bytes and proof[56:72]==devices[1].pk.bytes
                assert int.from_bytes(proof[72:74],'big')==port+4
                now=int(time.time()); assert now<int.from_bytes(proof[74:82],'big')<=now+20
                Ed25519PublicKey.from_public_bytes(base64.b64decode(pub,validate=True)).verify(proof[82:],proof[:82])
                print('OK: comprovante HBBS Ed25519 vinculado a sessao, duas identidades, audiencia HBBR e prazo',flush=True)
            # A negociacao terminou; cada ponta abre seu proprio stream D1.
            def join_fixture(index, challenge=None, outsider=False):
                subject=third if outsider else devices[index]
                target=devices[1-index]
                key=third_key if outsider else keys[index]
                payload=field(18,field(1,target.rustdesk_id.encode())+field(2,session)+field(4,expected_relay)+number(5,1)+number(7,1))
                return dict(central_port=http.server_port,audience=str(relay_aud),subject=str(subject.pk),
                    target=str(target.pk),material=key['material'],issuer=public.hex(),payload=payload.hex(),
                    nonce=None,ticket=None,c2=False,session=session.decode(),
                    d1_challenge=None if challenge is None else challenge.hex())
            with Stream(relay_port) as outsider:
                outsider.send(rust(join_fixture(0,outsider=True)))
                outsider.closed()
            print('OK: terceira identidade cadastrada mas ausente do comprovante recusada',flush=True)
            def join(stream,index):
                stream.send(rust(join_fixture(index)))
                challenge=stream.recv()
                assert len(challenge)==73 and challenge[:9]==b'DRG23D1\0\x03'
                assert challenge[41:]==hashlib.sha256(proof).digest()
                stream.send(rust(join_fixture(index,challenge)))
            with Stream(relay_port) as first:
                join(first,0)
                assert first.recv()==b'DRG23D:waiting'
                print('OK: primeira identidade autorizada; waiting',flush=True)
                with Stream(relay_port) as second:
                    join(second,1)
                    assert first.recv()==b'DRG23D:ready'
                    assert second.recv()==b'DRG23D:ready'
                    assert AuditEvent.objects.filter(action='access.issue',outcome='ok').count()==6
                    assert (receipts/(session.decode()+'.spent')).is_file()
                    print('OK: duas concessoes RelayJoin independentes; ready em ambas as pontas; comprovante consumido',flush=True)

        except BaseException:
            output.flush();print('\n'.join((lab/'hbbs.log').read_text(errors='replace').splitlines()[-30:]),flush=True)
            # Evidencia objetiva para eventual falha residual: somente trechos de
            # codigo do harness e do modulo C2, sem ler bancos ou chaves.
            for source in (Path(sys.argv[3])/'tests/mel023c2_integration.py',Path(sys.argv[3])/'src/drg_hbbs_negotiation.rs'):
                if source.is_file():
                    lines=source.read_text().splitlines(); selected=set()
                    for idx,line in enumerate(lines):
                        if re.search(r'RequestRelay|request_relay|licence_key|field\(18,|fn .*relay',line,re.I):
                            selected.update(range(max(0,idx-3),min(len(lines),idx+5)))
                    print('===== CONTRATO LOCAL:',source.name,'=====',flush=True)
                    for idx in sorted(selected): print(f'{idx+1}: {lines[idx]}',flush=True)
            raise
        finally:
            if proc.poll() is None:
                proc.terminate()
                try:proc.wait(timeout=5)
                except subprocess.TimeoutExpired:proc.kill();proc.wait()
PYCODE
# Verificacao de sintaxe sem gerar cache no repositorio.
"$PY" -c 'import ast,sys;ast.parse(open(sys.argv[1]).read())' "$TEST"
cargo build --locked --offline --manifest-path "$CORE/Cargo.toml" --example lab_d1_join
BIN="$CORE/target/debug/examples/lab_d1_join"
[[ -x "$BIN" ]] || fail 'Executavel ausente'
(cd "$CENTRAL/backend"; PYTHONPATH="$CENTRAL/backend" "$PY" "$TEST" "$BIN" "$HBBS" "$SERVER" "$PROTO" "$HBBR")
cat > "$DOC" <<'MD'
# DRGinfo consultoria & suporte — MEL023E3.4.2

Ingresso bilateral D1 em HBBS/HBBR reais de laboratorio, Central HTTP SQLite
em memoria e identidades efemeras. Reutiliza registro C1 e negociacao C2 como
pre-requisitos. Adaptador Rust RelayJoin gera envelopes e prova Ed25519;
Python conserva streams TCP e verifica digest do comprovante assinado HBBS.
Terceira identidade cadastrada, mas nao participante, deve ser recusada.
Duas concessoes RelayJoin independentes; waiting, ready bilateral e consumo
persistente do comprovante verificados. Nao transfere dados de sessao.
Sem dependencias novas, sem rebuild do servidor ou cliente integral.
Rollback restrito aos quatro arquivos novos; E3.4.1 preservada.
Autenticacao de transporte e integracao operacional ainda pendentes.
MD
cp -- "$(realpath "$0")" "$SELF"
rollback=0
echo '===== MEL023E3.4.2 INGRESSO BILATERAL HBBR APROVADO EM LABORATORIO ====='
git status --short
