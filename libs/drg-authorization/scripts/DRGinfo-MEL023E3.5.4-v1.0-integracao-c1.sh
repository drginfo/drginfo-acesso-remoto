#!/usr/bin/env bash
# DRGinfo consultoria & suporte — MEL023E3.5.4: mediador C1 experimental.
set -Eeuo pipefail
umask 077
mkdir -p "$HOME/Downloads"
LOG="$HOME/Downloads/DRGinfo-MEL023E3.5.4-$(date -u +%Y%m%dT%H%M%SZ).log"
exec > >(tee -a "$LOG") 2>&1
fail(){ echo "ABORTADO: $*" >&2; exit 1; }
trap 'rc=$?; echo "===== FIM: status $rc | LOG: $LOG ====="' EXIT
[[ $EUID != 0 ]] || fail 'Execute sem sudo'
cd "$HOME/projetos/drginfo-rustdesk-fork"
[[ $(git rev-parse --short=9 HEAD) == 2fc5cedf5 ]] || fail 'Baseline inesperada'
[[ $(git branch --show-current) == fix/drginfo-windows-startup-diagnostics ]] || fail 'Branch inesperada'
git diff --cached --quiet || fail 'Index ocupado'
[[ $(git diff --name-only) == $'libs/drg-authorization/src/lib.rs\nsrc/lib.rs' ]] || fail 'Alteracoes rastreadas inesperadas'
[[ -f src/drg_provisioning_windows.rs && -f libs/drg-authorization/src/provisioning.rs ]] || fail 'Provisionamento ausente'
MOD=src/drg_c1_windows.rs
DOC=docs/MEL023E3.5.4-INTEGRACAO-C1.md
SELF=libs/drg-authorization/scripts/DRGinfo-MEL023E3.5.4-v1.0-integracao-c1.sh
for f in "$MOD" "$DOC" "$SELF"; do [[ ! -e "$f" && ! -L "$f" ]] || fail "Arquivo existente: $f"; done
# Preservar inclusive as mudancas ainda nao versionadas da etapa anterior.
TMP=$(mktemp -d)
tracked=(Cargo.toml src/lib.rs src/rendezvous_mediator.rs src/client.rs)
for f in "${tracked[@]}"; do cp -- "$f" "$TMP/${f##*/}"; done
rollback=1
trap 'rc=$?; if ((rollback)); then for f in "${tracked[@]}"; do cp -- "$TMP/${f##*/}" "$f"; done; rm -f -- "$MOD" "$DOC" "$SELF"; echo "Rollback local E3.5.4"; fi; rm -rf -- "$TMP"; echo "===== FIM: status $rc | LOG: $LOG ====="' EXIT
# Substituicoes por ancoras unicas: abortar se a estrutura divergir.
patch_once(){ local file=$1 anchor=$2 replacement=$3; local count; count=$(grep -Fxc -- "$anchor" "$file" || true); [[ $count == 1 ]] || fail "Ancora nao unica: $file"; awk -v a="$anchor" -v r="$replacement" '$0==a {print r; next} {print}' "$file" > "$TMP/patch"; cat "$TMP/patch" > "$file"; }
patch_once Cargo.toml '[features]' $'[features]\ndrg-c1-lab = []'
patch_once src/rendezvous_mediator.rs '    pub async fn start_all() {' $'    #[cfg(all(target_os = "windows", feature = "drg-c1-lab"))]\n    pub async fn start_all() {\n        crate::drg_c1_windows::run().await;\n    }\n\n    #[cfg(not(all(target_os = "windows", feature = "drg-c1-lab")))]\n    pub async fn start_all() {'
patch_once src/client.rs '        debug_assert!(peer == interface.get_id());' $'        #[cfg(all(target_os = "windows", feature = "drg-c1-lab"))]\n        {\n            bail!("DRGinfo: C1 laboratory only; outgoing sessions disabled");\n        }\n        debug_assert!(peer == interface.get_id());'
cat >> src/lib.rs <<'RS'

// DRGinfo MEL023E3.5.4: mediador C1 exclusivo de laboratorio Windows.
#[cfg(all(target_os = "windows", feature = "drg-c1-lab"))]
mod drg_c1_windows;
RS
cat > "$MOD" <<'RS'
//! C1 Windows experimental. Apenas UDP conectado a loopback; sem fallback.
//! A configuracao deve vir de um chamador administrativo confiavel (ainda ausente).
use crate::drg_authorization::{identity::DeviceIdentity, provisioning::Binding,
    registration::Registration, Operation};
use hbb_common::{config::{Config, REG_INTERVAL}, log, protobuf::Message as _,
    rendezvous_proto::*, tokio::{net::UdpSocket, time::{sleep, timeout}}};
use std::{sync::OnceLock, time::Duration};

type Result<T> = std::result::Result<T, String>;
struct Settings {
    raw: Vec<u8>, signature: [u8; 64], anchor: [u8; 32],
    hbbs_port: u16, central_port: u16,
}
static SETTINGS: OnceLock<Settings> = OnceLock::new();

/// Somente futuro bootstrap confiavel do servico; nao expor ao IPC comum.
/// Nenhum chamador operacional nesta etapa. Nenhuma chave privada recebida.
#[allow(dead_code)]
pub(crate) fn configure_lab(raw: Vec<u8>, signature: [u8; 64], anchor: [u8; 32],
    hbbs_port: u16, central_port: u16) -> Result<()> {
    if raw.len() > 4096 || !(32000..=32999).contains(&hbbs_port)
        || !(32000..=32999).contains(&central_port) || hbbs_port == central_port {
        return Err("invalid_lab_settings".into());
    }
    Binding::verify_record(&raw, &signature, &anchor).map_err(str::to_owned)?;
    SETTINGS.set(Settings { raw, signature, anchor, hbbs_port, central_port })
        .map_err(|_| "lab_settings_already_set".into())
}

async fn receive(socket: &UdpSocket) -> Result<RendezvousMessage> {
    let mut buf = [0u8; 4097];
    let n = timeout(Duration::from_secs(5), socket.recv(&mut buf)).await
        .map_err(|_| "c1_timeout".to_owned())?.map_err(|_| "c1_receive".to_owned())?;
    if n == 0 || n > 4096 { return Err("c1_invalid_size".into()); }
    RendezvousMessage::parse_from_bytes(&buf[..n]).map_err(|_| "c1_invalid_protobuf".into())
}
async fn send(socket: &UdpSocket, frame: &[u8]) -> Result<()> {
    let n = timeout(Duration::from_secs(5), socket.send(frame)).await
        .map_err(|_| "c1_send_timeout".to_owned())?.map_err(|_| "c1_send".to_owned())?;
    if n != frame.len() { return Err("c1_partial_send".into()); }
    Ok(())
}
async fn register(socket: &UdpSocket, settings: &Settings, binding: &Binding,
    identity: &DeviceIdentity, operation: Operation) -> Result<RendezvousMessage> {
    binding.check_local(identity, &Config::get_id()).map_err(str::to_owned)?;
    let mut msg = RendezvousMessage::new();
    match operation {
        Operation::RegisterPk => msg.set_register_pk(RegisterPk {
            id: binding.rustdesk_id().to_owned(), uuid: hbb_common::get_uuid().into(),
            pk: Config::get_key_pair().1.into(), no_register_device: Config::no_register_device(),
            ..Default::default()
        }),
        Operation::RegisterPeer => msg.set_register_peer(RegisterPeer {
            id: binding.rustdesk_id().to_owned(), serial: Config::get_serial(), ..Default::default()
        }),
        _ => return Err("c1_invalid_operation".into()),
    }
    let payload = msg.write_to_bytes().map_err(|_| "c1_encode".to_owned())?;
    let request = Registration::new(binding.hbbs_audience(), binding.subject(), operation, payload)?;
    send(socket, &request.challenge_frame()).await?;
    let response = receive(socket).await?;
    let token = match response.union {
        Some(rendezvous_message::Union::Hc(hc)) => hc.token,
        _ => return Err("c1_expected_challenge".into()),
    };
    let encoded = token.strip_prefix("DRG23C1:").ok_or("c1_invalid_prefix")?;
    if encoded.len() != 44 { return Err("c1_invalid_nonce_length".into()); }
    let nonce: [u8; 32] = crate::decode64(encoded).map_err(|_| "c1_invalid_nonce".to_owned())?
        .try_into().map_err(|_| "c1_invalid_nonce_length".to_owned())?;
    let frame = request.authorize(settings.central_port, nonce, identity, binding.grant_issuer()).await?;
    binding.check_local(identity, &Config::get_id()).map_err(str::to_owned)?;
    send(socket, &frame).await?;
    receive(socket).await
}
async fn run_once(settings: &Settings) -> Result<()> {
    let (binding, identity) = crate::drg_provisioning_windows::load_bound(
        &settings.raw, &settings.signature, &settings.anchor, &Config::get_id()).map_err(str::to_owned)?;
    let socket = UdpSocket::bind(("127.0.0.1", 0)).await.map_err(|_| "c1_bind".to_owned())?;
    socket.connect(("127.0.0.1", settings.hbbs_port)).await.map_err(|_| "c1_connect".to_owned())?;
    let response = register(&socket, settings, &binding, &identity, Operation::RegisterPk).await?;
    match response.union {
        Some(rendezvous_message::Union::RegisterPkResponse(r))
            if r.result.enum_value() == Ok(register_pk_response::Result::OK) => (),
        _ => return Err("c1_register_pk_denied".into()),
    }
    loop {
        let response = register(&socket, settings, &binding, &identity, Operation::RegisterPeer).await?;
        match response.union {
            Some(rendezvous_message::Union::RegisterPeerResponse(r)) if !r.request_pk => (),
            _ => return Err("c1_register_peer_denied".into()),
        }
        sleep(Duration::from_millis((REG_INTERVAL as u64).max(3000))).await;
    }
}

/// Substitui o start_all legado somente na feature Windows de laboratorio.
/// Nao abre listener direto, LAN, P2P ou relay. Falha encerra o registro.
pub(crate) async fn run() {
    match SETTINGS.get() {
        Some(settings) => {
            if let Err(code) = run_once(settings).await { log::warn!("DRGinfo C1: {}", code); }
        }
        None => log::warn!("DRGinfo C1: trusted laboratory provisioning unavailable"),
    }
    // Sem retry automatico de grants, sem retorno ao mediador legado.
    std::future::pending::<()>().await;
}
RS
cat > "$DOC" <<'MD'
# DRGinfo consultoria & suporte — MEL023E3.5.4

## Integracao experimental C1 Windows

Feature `drg-c1-lab` (nao default). Substitui `RendezvousMediator::start_all`
por mediador exclusivo de registro C1 UDP conectado a 127.0.0.1; bloqueia a
entrada `Client::start` enquanto C2/D1 nao estao integrados. A versao default
continua inalterada e nao oferece as garantias MEL023. Nao distribuir a feature.
Nao cria listeners diretos ou LAN no mediador experimental. Outros pontos de
entrada do aplicativo ainda precisam de auditoria fail-closed antes de producao.

`configure_lab` recebe registro assinado, ancora independente e portas locais
32000–32999 de um futuro bootstrap administrativo; nao ha chamador nesta etapa.
Sem configuracao, o mediador permanece inativo. `load_bound` valida a identidade
DPAPI e o ID RustDesk, sem criacao automatica. O registro usa o protobuf original,
um socket conectado, desafio HealthCheck DRG23C1, grant HTTP local e resposta
especifica da operacao. RegisterPk precede RegisterPeer; cada renovacao solicita
novo desafio/grant. Qualquer falha termina o ciclo, sem fallback ou retry de grant.
Nao altera automaticamente ID nem flags legadas de online/key_confirmed.

## Limites e validacao

Nao ha bootstrap, IPC, persistencia de configuracao ou transporte de producao.
O socket conectado filtra a origem por endpoint, nao autentica criptograficamente
HBBS. A resposta de registro ainda nao tem autenticacao independente. O modo
experimental nao implementa restart/stop-service dinamicos, C2 ou D1; nao e uma
build operacional. A compilacao e os testes de Windows ficam para E3.5.7/8.
Nenhuma dependencia nova, nenhum lockfile alterado, nenhum acesso a VPS.

## Inventario e rollback

Cargo.toml, src/lib.rs, src/rendezvous_mediator.rs, src/client.rs,
src/drg_c1_windows.rs, este documento e script aplicador. Rollback imediato
restaura copias locais dos quatro arquivos alterados, preservando E3.5.2/3.
MD
cp -- "$0" "$SELF"
git diff --check -- Cargo.toml src/lib.rs src/rendezvous_mediator.rs src/client.rs
for f in "$MOD" "$DOC" "$SELF"; do if grep -nE '[[:blank:]]+$' "$f"; then fail "Espacos finais: $f"; fi; done
rollback=0
echo '===== MEL023E3.5.4 INTEGRACAO C1 EXPERIMENTAL PREPARADA; WINDOWS PENDENTE ====='
git status --short
