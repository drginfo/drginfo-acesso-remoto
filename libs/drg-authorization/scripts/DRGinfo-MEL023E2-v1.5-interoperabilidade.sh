#!/usr/bin/env bash
# DRGinfo consultoria & suporte | MEL023E2 v1.5 | 03/12/2026
# Teste HTTP e Ed25519 Rust/Django; sem instalacao APT ou deploy.
set -Eeuo pipefail
umask 077
ROOT="$HOME/projetos/drginfo-rustdesk-fork"
CENTRAL="$HOME/projetos/drginfo-central-acesso-remoto"
CORE="$ROOT/libs/drg-authorization"
PY="$CENTRAL/.venv-mel023e/bin/python"
mkdir -p "$HOME/Downloads"
LOG="$HOME/Downloads/DRGinfo-MEL023E2-v1.5-$(date -u +%Y%m%dT%H%M%SZ).log"
exec > >(tee -a "$LOG") 2>&1
trap 'rc=$?; echo "===== FIM: status $rc | LOG: $LOG ====="' EXIT
[[ $EUID != 0 ]] || { echo 'Execute sem sudo'; exit 1; }
[[ $(git -C "$ROOT" rev-parse --short=9 HEAD) == 8a00dd145 ]]
[[ $(git -C "$CENTRAL" rev-parse --short=7 HEAD) == f7c1bf2 ]]
[[ -x "$PY" && -f "$CORE/Cargo.lock" && -f "$CORE/src/lib.rs" ]]
[[ -f "$CENTRAL/backend/central/settings_mel023e_lab.py" ]]
cmp -s "$ROOT/src/drg_authorization.rs" "$CORE/src/lib.rs"
cd "$CORE"
# Dependencias exclusivas do teste, nas versoes ja resolvidas no lock v1.4.
# Nao modificar a API ou dependencias de producao do nucleo.
if ! grep -q '^\[dev-dependencies\]' Cargo.toml; then
  cat >> Cargo.toml <<'TOML'

[dev-dependencies]
ring = "=0.17.14"
tokio = { version = "=1.44.2", features = ["rt", "net", "time"] }
TOML
fi
mkdir -p examples tests scripts
# Arquivos de teste podem ser recriados de forma identica; nao sobrescrever divergencias.
TMP=$(mktemp -d)
trap 'rc=$?; rm -rf -- "$TMP"; echo "===== FIM: status $rc | LOG: $LOG ====="' EXIT
cat > "$TMP/lab_http.rs" <<'RS'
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
RS
cat > "$TMP/lab_http.py" <<'PY'
"""DRGinfo MEL023E2: Central real WSGI, SQLite em memoria, chaves efemeras."""
import hashlib
import json
import os
import subprocess
import sys
import tempfile
import time
from datetime import timedelta
from pathlib import Path
from uuid import uuid4
from wsgiref.simple_server import make_server, WSGIRequestHandler

os.environ['DRG_TEST'] = '1'
os.environ['DJANGO_SETTINGS_MODULE'] = 'central.settings_mel023e_lab'
import django
django.setup()
from django.conf import settings
from django.core.management import call_command
from django.core.wsgi import get_wsgi_application
from django.contrib.auth import get_user_model
from django.test import override_settings
from django.utils import timezone
from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey
from access_control.codec import Context, PUNCH_HOLE, grant_bytes
from access_control.service import approve
from core.models import Organization, Device, Membership, AuditEvent

assert settings.DATABASES['default']['ENGINE'] == 'django.db.backends.sqlite3'
assert settings.DATABASES['default']['NAME'] == ':memory:'
assert settings.DRG_MEL023E_LAB is True
assert settings.ROOT_URLCONF == 'central.urls_mel023e_lab'
call_command('migrate', verbosity=0, interactive=False)

class Quiet(WSGIRequestHandler):
    def log_message(self, fmt, *args):
        pass

# WSGI atende na mesma thread que criou o banco em memoria.
# A porta e reservada pelo socket real, sem janela de corrida.
app = get_wsgi_application()
server = None
for port in range(32100, 32200):
    try:
        server = make_server('127.0.0.1', port, app, handler_class=Quiet)
        break
    except OSError:
        continue
assert server is not None, 'no lab port available'
server.timeout = 0.2
with server, tempfile.TemporaryDirectory(prefix='drg-mel023e2-') as tmp:
    issuer, device, target = (Ed25519PrivateKey.generate() for _ in range(3))
    seed = Path(tmp) / 'issuer.seed'
    seed.write_bytes(issuer.private_bytes_raw())
    seed.chmod(0o600)
    aud = uuid4()
    org = Organization.objects.create(name='MEL023E2 isolated lab')
    admin = get_user_model().objects.create_user(username='mel023e2-lab')
    Membership.objects.create(user=admin, organization=org, role='admin')
    a = Device.objects.create(organization=org, rustdesk_id='123456789')
    b = Device.objects.create(organization=org, rustdesk_id='987654321')
    for d, k in ((a, device), (b, target)):
        approve(admin, d.pk, k.public_key().public_bytes_raw(), timezone.now()+timedelta(days=1))
    challenge = os.urandom(32)
    context = Context(aud, a.pk, b.pk, PUNCH_HOLE,
        hashlib.sha256(b'DRGinfo MEL023E2 HTTP lab').digest(), challenge)
    fixture = dict(port=port, audience=str(aud), subject=str(a.pk), target=str(b.pk),
        seed=device.private_bytes_raw().hex(), wrong_seed=target.private_bytes_raw().hex(),
        issuer=issuer.public_key().public_bytes_raw().hex(), challenge=challenge.hex())
    with override_settings(DRG_ACCESS_SIGNING_KEY_FILE=str(seed), DRG_ACCESS_AUDIENCES=(aud,)):
        proc = subprocess.Popen([sys.argv[1]], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
        try:
            proc.stdin.write(json.dumps(fixture))
            proc.stdin.close()
            deadline = time.monotonic()+25
            while proc.poll() is None and time.monotonic() < deadline:
                server.handle_request()
            if proc.poll() is None:
                raise RuntimeError('Rust client timeout')
            output = proc.stdout.read()
            stderr = proc.stderr.read()
            if proc.returncode:
                # O cliente nao imprime chaves nem o fixture.
                raise RuntimeError('Rust client failed: '+stderr[:3000])
        finally:
            if proc.poll() is None:
                proc.kill()
            proc.wait()
            proc.stdout.close()
            proc.stderr.close()
    g = json.loads(output)
    raw = bytes.fromhex(g['grant'])
    assert raw == grant_bytes(context, device.public_key().public_bytes_raw(), g['not_before'], g['expires'])
    issuer.public_key().verify(bytes.fromhex(g['issuer_signature']), raw)
    device.public_key().verify(bytes.fromhex(g['device_signature']), b'DRGinfo/MEL023/device-proof/v1\0'+raw)
    assert 0 < g['expires']-g['not_before'] <= 30
    assert AuditEvent.objects.filter(action='access.issue', outcome='ok').count() == 2
    assert AuditEvent.objects.filter(action='access.issue', outcome='denied', reason_code='invalid_proof').count() == 1
    print('OK: Rust -> Central: solicitacao Ed25519 valida')
    print('OK: Central -> Rust: concessao e assinatura verificadas')
    print('OK: Python: contexto binario e prova Ed25519 do dispositivo')
    print('OK: assinatura de dispositivo incorreta rejeitada (HTTP 403)')
    print('OK: chave publica incorreta da Central rejeitada no Rust')
    print('OK: validade maxima 30 segundos; auditoria 2 aceitas / 1 negada')
PY
cat > "$TMP/MEL023E2-INTEROPERABILIDADE.md" <<'MD'
# DRGinfo consultoria & suporte
## MEL023E2 v1.5 - Interoperabilidade HTTP e Ed25519

Data: 03/12/2026. Central f7c1bf2; cliente 8a00dd145 + nucleo v1.4.

Teste isolado do codigo real da crate com Central WSGI em loopback, banco SQLite
em memoria e identidades efemeras. Ring e Tokio sao dependencias de desenvolvimento
nas versoes ja presentes no lock da crate. O lock do cliente nao e modificado.

Arquivos: examples/lab_http.rs, tests/lab_http.py, scripts/DRGinfo-MEL023E2-v1.5-interoperabilidade.sh.
A prova Rust e verificada pelo codec Python e pelo dominio Ed25519 do protocolo.
Chaves privadas temporarias nao sao registradas em logs ou Git. O teste nao
comprova autenticacao de desafio HBBS, consumo anti-replay, integracao ao motor
RustDesk ou seguranca de producao. VCPKG e build Windows continuam pendentes.

Rollback: restaurar Cargo.toml e Cargo.lock da crate conforme baseline v1.4;
remover somente os arquivos de teste, script e este documento. Preservar logs.
MD
install_once() {
    local source=$1 dest=$2
    if [[ -e "$dest" ]]; then cmp -s "$source" "$dest" || { echo "Arquivo divergente: $dest"; exit 1; }
    else cp -- "$source" "$dest"; fi
}
install_once "$TMP/lab_http.rs" examples/lab_http.rs
install_once "$TMP/lab_http.py" tests/lab_http.py
install_once "$TMP/MEL023E2-INTEROPERABILIDADE.md" "$ROOT/docs/MEL023E2-INTEROPERABILIDADE.md"
install_once "$(realpath "$0")" scripts/DRGinfo-MEL023E2-v1.5-interoperabilidade.sh
# Resolve apenas o lock independente; reutiliza dependencias baixadas anteriormente.
# O cache existente da crate e preservado. Nao usar cargo clean.
echo '===== COMPILACAO DO TESTE ISOLADO ====='
cargo build --offline --example lab_http
# Teste funcional unico, com 3 requisicoes reais; nao repetir testes E1/D.
echo '===== INTEROPERABILIDADE RUST/DJANGO ====='
BIN="$CORE/target/debug/examples/lab_http"
[[ -x "$BIN" ]] || { echo 'Executavel nao encontrado no target padrao'; exit 1; }
cd "$CENTRAL/backend"
PYTHONPATH="$CENTRAL/backend" "$PY" "$CORE/tests/lab_http.py" "$BIN"
echo '===== MEL023E2 INTEROPERABILIDADE APROVADA ====='
git -C "$ROOT" status --short
