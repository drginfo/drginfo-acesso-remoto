#!/usr/bin/env bash
# DRGinfo consultoria & suporte - MEL023E3.5.6: adaptador D1 Windows.
set -Eeuo pipefail
umask 077
mkdir -p "$HOME/Downloads"
LOG="$HOME/Downloads/DRGinfo-MEL023E3.5.6-$(date -u +%Y%m%dT%H%M%SZ).log"
exec > >(tee -a "$LOG") 2>&1
fail(){ echo "ABORTADO: $*" >&2; exit 1; }
trap 'rc=$?; echo "===== FIM: status $rc | LOG: $LOG ====="' EXIT
[[ $EUID != 0 ]] || fail 'Execute sem sudo'
cd "$HOME/projetos/drginfo-rustdesk-fork"
[[ $(git rev-parse --short=9 HEAD) == 2fc5cedf5 ]] || fail 'Baseline inesperada'
[[ $(git branch --show-current) == fix/drginfo-windows-startup-diagnostics ]] || fail 'Branch inesperada'
git diff --cached --quiet || fail 'Index ocupado'
[[ $(git diff --name-only) == $'Cargo.toml\nlibs/drg-authorization/src/lib.rs\nsrc/client.rs\nsrc/lib.rs\nsrc/rendezvous_mediator.rs' ]] || fail 'Alteracoes rastreadas inesperadas'
grep -Fq 'drg-c1-lab = []' Cargo.toml || fail 'Feature C1 ausente'
[[ -f src/drg_c1_windows.rs && -f src/drg_provisioning_windows.rs && -f src/drg_c2_windows.rs ]] || fail 'Pre-requisitos ausentes'
MOD=src/drg_d1_windows.rs
DOC=docs/MEL023E3.5.6-INTEGRACAO-D1.md
SELF=libs/drg-authorization/scripts/DRGinfo-MEL023E3.5.6-v1.0-integracao-d1.sh
for f in "$MOD" "$DOC" "$SELF"; do [[ ! -e "$f" && ! -L "$f" ]] || fail "Arquivo existente: $f"; done
TMP=$(mktemp -d)
cp -- src/lib.rs "$TMP/lib.rs"
rollback=1
trap 'rc=$?; if ((rollback)); then cp -- "$TMP/lib.rs" src/lib.rs; rm -f -- "$MOD" "$DOC" "$SELF"; echo "Rollback E3.5.6"; fi; rm -rf -- "$TMP"; echo "===== FIM: status $rc | LOG: $LOG ====="' EXIT
cat >> src/lib.rs <<'RS'

// DRGinfo MEL023E3.5.6: ingresso D1 experimental.
#[cfg(all(target_os = "windows", feature = "drg-c1-lab"))]
mod drg_d1_windows;
RS
cat > "$MOD" <<'RS'
//! D1 TCP loopback experimental. Nao entrega stream ao motor de desktop.
//! O chamador confiavel fornece identidade remota e digest do comprovante validado.
#![allow(dead_code)]
use crate::drg_authorization::{identity::DeviceIdentity, provisioning::Binding, relay_join::RelayJoin};
use hbb_common::{config::Config, protobuf::Message as _, rendezvous_proto::*,
    tokio::{net::TcpStream, time::timeout}, Stream};
use std::time::Duration;
use uuid::Uuid;
type Result<T> = std::result::Result<T, String>;
const WAIT: Duration = Duration::from_secs(5);
const READY_WAIT: Duration = Duration::from_secs(20);

async fn read(stream: &mut Stream, wait: Duration) -> Result<Vec<u8>> {
    let bytes = timeout(wait, stream.next()).await.map_err(|_| "d1_timeout".to_owned())?
        .ok_or("d1_closed")?.map_err(|_| "d1_receive".to_owned())?;
    if bytes.is_empty() || bytes.len() > 4096 { return Err("d1_invalid_size".into()); }
    Ok(bytes.to_vec())
}
async fn send(stream: &mut Stream, frame: Vec<u8>) -> Result<()> {
    timeout(WAIT, stream.send_bytes(frame.into())).await
        .map_err(|_| "d1_send_timeout".to_owned())?.map_err(|_| "d1_send".to_owned())
}

/// Mantem o stream vivo apenas para um futuro teste de laboratorio.
/// Nao possui metodo publico de extracao nem libera acesso remoto.
pub(crate) struct LabAdmission { _stream: Stream }

/// `receipt_digest` deve ser obtido de comprovante HBBS previamente autenticado,
/// com audiencia, sessao, participantes, porta e validade conferidos.
/// Nao usar o digest recebido do proprio HBBR como ancora independente.
pub(crate) async fn join(binding: &Binding, identity: &DeviceIdentity,
    hbbr_port: u16, central_port: u16, target: Uuid, target_id: &str,
    session: Uuid, receipt_digest: [u8;32]) -> Result<LabAdmission> {
    if !(32000..=32999).contains(&hbbr_port) || !(32000..=32999).contains(&central_port)
        || hbbr_port == central_port || target_id.is_empty() || target_id == binding.rustdesk_id()
        || receipt_digest == [0;32] { return Err("d1_invalid_parameters".into()); }
    binding.check_local(identity, &Config::get_id()).map_err(str::to_owned)?;
    // Mesmo protobuf utilizado no laboratorio D1 homologado (FILE_TRANSFER=1).
    let mut msg = RendezvousMessage::new();
    msg.set_request_relay(RequestRelay {
        id: target_id.to_owned(), uuid: session.to_string(),
        relay_server: format!("127.0.0.1:{hbbr_port}"), secure: true,
        conn_type: ConnType::FILE_TRANSFER.into(), ..Default::default()
    });
    let payload = msg.write_to_bytes().map_err(|_| "d1_encode".to_owned())?;
    let request = RelayJoin::new(binding.hbbr_audience(), binding.subject(), target, session, payload)?;
    let tcp = timeout(WAIT, TcpStream::connect(("127.0.0.1", hbbr_port))).await
        .map_err(|_| "d1_connect_timeout".to_owned())?.map_err(|_| "d1_connect".to_owned())?;
    let addr = tcp.local_addr().map_err(|_| "d1_local_addr".to_owned())?;
    let mut stream = Stream::from(tcp, addr);
    send(&mut stream, request.challenge_frame()).await?;
    let challenge = read(&mut stream, WAIT).await?;
    if challenge.len() != 73 || &challenge[..9] != b"DRG23D1\0\x03"
        || challenge[9..41] == [0;32] || challenge[41..73] != receipt_digest {
        return Err("d1_invalid_challenge_or_receipt".into());
    }
    let frame = request.authorize(central_port, &challenge, identity, binding.grant_issuer()).await?;
    binding.check_local(identity, &Config::get_id()).map_err(str::to_owned)?;
    send(&mut stream, frame).await?;
    let state = read(&mut stream, WAIT).await?;
    if state.as_slice() == b"DRG23D:waiting" {
        if read(&mut stream, READY_WAIT).await?.as_slice() != b"DRG23D:ready" {
            return Err("d1_not_ready".into());
        }
    } else if state.as_slice() != b"DRG23D:ready" {
        return Err("d1_not_ready".into());
    }
    binding.check_local(identity, &Config::get_id()).map_err(str::to_owned)?;
    // Sem troca de socket, sem fallback, sem iniciar protocolo de desktop.
    Ok(LabAdmission { _stream: stream })
}
RS
cat > "$DOC" <<'MD'
# DRGinfo consultoria & suporte — MEL023E3.5.6

## Adaptador D1 Windows experimental

`src/drg_d1_windows.rs`, condicionado a Windows e `drg-c1-lab`, reutiliza
Binding, DeviceIdentity e RelayJoin. TCP loopback, portas 32000..32999,
mesmo Stream para desafio, grant e estados waiting/ready. O payload reproduz
FILE_TRANSFER=1 do laboratorio anterior; nao habilita transferencia no produto.
Valida digest do comprovante contra valor previamente confiavel fornecido pelo
chamador; nunca aceita o digest do desafio como ancora independente. A Central
assina a concessao e HBBR valida o comprovante e impede reingresso. Erros fecham
o stream, sem fallback. O resultado mantem a conexao encapsulada, sem entrega
ao motor RustDesk.

## Limites e pendencias

Nao existe ainda distribuidor confiavel do comprovante HBBS ao cliente: o
laboratorio anterior lia o arquivo de comprovante no servidor. A obtencao e
validacao desse comprovante, identidade remota, bootstrap, despacho C2,
autenticacao do transporte, modo WebSocket, transicao de framing e integracao
com client/server sao pendentes. `ready` sozinho nao autentica o HBBR.
Timeouts de 5 s por operacao e 20 s para espera bilateral; limite de leitura
verificado depois do codec, cujo limite de alocacao requer revisao.
Sem compilacao Windows nesta etapa. Nao distribuir em producao.

## Inventario e rollback

src/lib.rs, src/drg_d1_windows.rs, este documento e script aplicador.
Rollback local restaura src/lib.rs e remove somente os novos arquivos.
Nenhuma dependencia nova, lockfile alterado ou mudanca na VPS.
MD
cp -- "$0" "$SELF"
git diff --check -- src/lib.rs
for f in "$MOD" "$DOC" "$SELF"; do if grep -nE '[[:blank:]]+$' "$f"; then fail "Espacos finais: $f"; fi; done
rollback=0
echo '===== MEL023E3.5.6 ADAPTADOR D1 PREPARADO; INTEGRACAO OPERACIONAL E WINDOWS PENDENTES ====='
git status --short
