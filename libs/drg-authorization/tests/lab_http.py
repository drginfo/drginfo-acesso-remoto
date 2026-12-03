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
