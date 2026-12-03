#!/usr/bin/env bash
# DRGinfo consultoria & suporte — MEL023E3.5.2 — armazenamento Windows
set -Eeuo pipefail
umask 077
ROOT="$HOME/projetos/drginfo-rustdesk-fork"
mkdir -p "$HOME/Downloads"
LOG="$HOME/Downloads/DRGinfo-MEL023E3.5.2-$(date -u +%Y%m%dT%H%M%SZ).log"
exec > >(tee -a "$LOG") 2>&1
fail(){ echo "ABORTADO: $*" >&2; exit 1; }
trap 'rc=$?; echo "===== FIM: status $rc | LOG: $LOG ====="' EXIT
[[ $EUID != 0 ]] || fail 'Execute sem sudo'
cd "$ROOT"
[[ $(git rev-parse --short=9 HEAD) == 2fc5cedf5 ]] || fail 'Baseline inesperada'
[[ $(git branch --show-current) == fix/drginfo-windows-startup-diagnostics ]] || fail 'Branch inesperada'
git diff --quiet && git diff --cached --quiet || fail 'Alteracoes rastreadas locais'
MOD=src/drg_identity_windows.rs
DOC=docs/MEL023E3.5.2-IDENTIDADE-WINDOWS.md
SELF=libs/drg-authorization/scripts/DRGinfo-MEL023E3.5.2-v1.0-identidade-windows.sh
for f in "$MOD" "$DOC" "$SELF"; do [[ ! -e "$f" && ! -L "$f" ]] || fail "Arquivo existente: $f"; done
TMP=$(mktemp -d)
cp src/lib.rs "$TMP/lib.rs"
rollback=1
trap 'rc=$?; if ((rollback)); then cp "$TMP/lib.rs" src/lib.rs; rm -f -- "$MOD" "$DOC" "$SELF"; echo "Rollback local executado"; fi; rm -rf -- "$TMP"; echo "===== FIM: status $rc | LOG: $LOG ====="' EXIT
cat > "$MOD" <<'RS'
//! MEL023E3.5.2: custodia experimental Windows, ainda nao chamada pelo servico.
//! Somente LocalSystem sem impersonacao. Registro HKLM 64 bits, DPAPI por conta.
//! Nenhum caminho de regeneracao automatica, IPC ou exportacao de chave privada.
use crate::drg_authorization::identity::DeviceIdentity;
use std::{ffi::c_void, mem, ptr, slice, sync::atomic::{compiler_fence, Ordering}};

type Result<T> = std::result::Result<T, &'static str>;
type Handle = *mut c_void;
const STORE: &str = r"SOFTWARE\DRGinfo-AcessoRemoto-Identity-v1";
const VALUE: &str = "Ed25519DpapiV1";
const POLICY: &str = "O:SYD:P(A;;KA;;;SY)";
const MAX_BLOB: usize = 4096;
const KEY_READ: u32 = 0x20019;
const KEY_WRITE: u32 = 0x20006;
const KEY_ALL_ACCESS: u32 = 0xF003F;
const VIEW64: u32 = 0x100;
const SECURITY_INFO: u32 = 5; // OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION
const UI_FORBIDDEN: u32 = 1;
const SYSTEM_SID: i32 = 22; // WinLocalSystemSid
const ERROR_NO_TOKEN: u32 = 1008;
const ERROR_INSUFFICIENT_BUFFER: u32 = 122;
const HKLM: Handle = 0x80000002u32 as i32 as isize as Handle;

#[repr(C)]
struct Blob { len: u32, data: *mut u8 }
#[repr(C)]
struct SecurityAttributes { len: u32, descriptor: Handle, inherit: i32 }
#[repr(C)]
struct AclSize { count: u32, used: u32, free: u32 }
#[repr(C)]
struct AllowedAce { kind: u8, flags: u8, size: u16, mask: u32, sid_start: u32 }

// Assinaturas Win32 minimas, sem novas dependencias Cargo.
#[link(name = "crypt32")]
extern "system" {
    fn CryptProtectData(input: *const Blob, description: *const u16, entropy: *const Blob,
        reserved: Handle, prompt: Handle, flags: u32, output: *mut Blob) -> i32;
    fn CryptUnprotectData(input: *const Blob, description: *mut *mut u16, entropy: *const Blob,
        reserved: Handle, prompt: Handle, flags: u32, output: *mut Blob) -> i32;
}
#[link(name = "kernel32")]
extern "system" {
    fn LocalFree(memory: Handle) -> Handle;
    fn GetCurrentProcess() -> Handle;
    fn GetCurrentThread() -> Handle;
    fn GetLastError() -> u32;
    fn CloseHandle(handle: Handle) -> i32;
}
#[link(name = "advapi32")]
extern "system" {
    fn OpenProcessToken(process: Handle, access: u32, token: *mut Handle) -> i32;
    fn OpenThreadToken(thread: Handle, access: u32, as_self: i32, token: *mut Handle) -> i32;
    fn GetTokenInformation(token: Handle, class: i32, buffer: Handle, len: u32, returned: *mut u32) -> i32;
    fn IsWellKnownSid(sid: Handle, kind: i32) -> i32;
    fn ConvertStringSecurityDescriptorToSecurityDescriptorW(text: *const u16, revision: u32,
        descriptor: *mut Handle, size: *mut u32) -> i32;
    fn GetSecurityDescriptorControl(descriptor: Handle, control: *mut u16, revision: *mut u32) -> i32;
    fn GetSecurityDescriptorOwner(descriptor: Handle, owner: *mut Handle, defaulted: *mut i32) -> i32;
    fn GetSecurityDescriptorDacl(descriptor: Handle, present: *mut i32, acl: *mut Handle, defaulted: *mut i32) -> i32;
    fn GetAclInformation(acl: Handle, info: Handle, size: u32, class: i32) -> i32;
    fn GetAce(acl: Handle, index: u32, ace: *mut Handle) -> i32;
    fn RegCreateKeyExW(key: Handle, subkey: *const u16, reserved: u32, class: *mut u16,
        options: u32, access: u32, sa: *const SecurityAttributes, out: *mut Handle, disposition: *mut u32) -> i32;
    fn RegOpenKeyExW(key: Handle, subkey: *const u16, options: u32, access: u32, out: *mut Handle) -> i32;
    fn RegGetKeySecurity(key: Handle, info: u32, descriptor: Handle, size: *mut u32) -> i32;
    fn RegSetValueExW(key: Handle, value: *const u16, reserved: u32, kind: u32, data: *const u8, len: u32) -> i32;
    fn RegQueryValueExW(key: Handle, value: *const u16, reserved: *mut u32, kind: *mut u32,
        data: *mut u8, len: *mut u32) -> i32;
    fn RegFlushKey(key: Handle) -> i32;
    fn RegCloseKey(key: Handle) -> i32;
    #[cfg(test)]
    fn RegDeleteKeyExW(key: Handle, subkey: *const u16, access: u32, reserved: u32) -> i32;
}

fn wide(s: &str) -> Vec<u16> { s.encode_utf16().chain(Some(0)).collect() }
fn wipe(data: &mut [u8]) {
    for byte in data { unsafe { ptr::write_volatile(byte, 0) }; }
    compiler_fence(Ordering::SeqCst);
}
struct Local(Handle);
impl Drop for Local { fn drop(&mut self) { if !self.0.is_null() { unsafe { LocalFree(self.0); } } } }
struct Token(Handle);
impl Drop for Token { fn drop(&mut self) { unsafe { CloseHandle(self.0); } } }
struct Key(Handle);
impl Drop for Key { fn drop(&mut self) { unsafe { RegCloseKey(self.0); } } }
struct ProtectedOutput(Blob, bool);
impl Drop for ProtectedOutput {
    fn drop(&mut self) {
        if !self.0.data.is_null() {
            unsafe {
                if self.1 { wipe(slice::from_raw_parts_mut(self.0.data, self.0.len as usize)); }
                LocalFree(self.0.data.cast());
            }
        }
    }
}

fn require_system() -> Result<()> {
    unsafe {
        let mut h = ptr::null_mut();
        if OpenThreadToken(GetCurrentThread(), 8, 1, &mut h) != 0 {
            let _token = Token(h);
            return Err("identity_impersonation_forbidden");
        }
        if GetLastError() != ERROR_NO_TOKEN { return Err("identity_thread_token_failed"); }
        if OpenProcessToken(GetCurrentProcess(), 8, &mut h) == 0 { return Err("identity_process_token_failed"); }
        let token = Token(h);
        // Buffer alinhado para TOKEN_USER (primeiro campo: SID_AND_ATTRIBUTES.Sid).
        let mut buf = [0usize; 128];
        let mut used = 0;
        if GetTokenInformation(token.0, 1, buf.as_mut_ptr().cast(), mem::size_of_val(&buf) as u32, &mut used) == 0
            || used < mem::size_of::<usize>() as u32 { return Err("identity_token_user_failed"); }
        let sid = buf[0] as Handle;
        if sid.is_null() || IsWellKnownSid(sid, SYSTEM_SID) == 0 { return Err("identity_system_required"); }
    }
    Ok(())
}

fn protect(secret: &[u8]) -> Result<Vec<u8>> {
    if secret.is_empty() || secret.len() > MAX_BLOB { return Err("identity_invalid_secret_size"); }
    let input = Blob { len: secret.len() as u32, data: secret.as_ptr() as *mut u8 };
    let mut out = ProtectedOutput(Blob { len: 0, data: ptr::null_mut() }, false);
    let description = wide("DRGinfo Ed25519 v1");
    // Nao usar CRYPTPROTECT_LOCAL_MACHINE. Nao solicitar interface interativa.
    let ok = unsafe { CryptProtectData(&input, description.as_ptr(), ptr::null(), ptr::null_mut(),
        ptr::null_mut(), UI_FORBIDDEN, &mut out.0) };
    if ok == 0 || out.0.data.is_null() || out.0.len == 0 || out.0.len as usize > MAX_BLOB {
        return Err("identity_dpapi_protect_failed");
    }
    Ok(unsafe { slice::from_raw_parts(out.0.data, out.0.len as usize) }.to_vec())
}
fn unprotect(blob: &[u8]) -> Result<DeviceIdentity> {
    if blob.is_empty() || blob.len() > MAX_BLOB { return Err("identity_invalid_blob_size"); }
    let input = Blob { len: blob.len() as u32, data: blob.as_ptr() as *mut u8 };
    let mut out = ProtectedOutput(Blob { len: 0, data: ptr::null_mut() }, true);
    let ok = unsafe { CryptUnprotectData(&input, ptr::null_mut(), ptr::null(), ptr::null_mut(),
        ptr::null_mut(), UI_FORBIDDEN, &mut out.0) };
    if ok == 0 || out.0.data.is_null() || out.0.len == 0 || out.0.len as usize > MAX_BLOB {
        return Err("identity_dpapi_unprotect_failed");
    }
    DeviceIdentity::from_pkcs8(unsafe { slice::from_raw_parts(out.0.data, out.0.len as usize) })
}

// Verifica o descritor real no mesmo handle: owner SYSTEM, DACL protegida,
// exatamente uma ACE de acesso total SYSTEM, sem heranca nem outros SIDs.
fn validate_acl(key: &Key) -> Result<()> {
    unsafe {
        let mut len = 0u32;
        let rc = RegGetKeySecurity(key.0, SECURITY_INFO, ptr::null_mut(), &mut len);
        if rc != ERROR_INSUFFICIENT_BUFFER as i32 || len == 0 || len > 65536 {
            return Err("identity_acl_size_failed");
        }
        let mut sd = vec![0usize; (len as usize + mem::size_of::<usize>() - 1) / mem::size_of::<usize>()];
        let p: Handle = sd.as_mut_ptr().cast();
        if RegGetKeySecurity(key.0, SECURITY_INFO, p, &mut len) != 0 { return Err("identity_acl_read_failed"); }
        let (mut control, mut revision) = (0u16, 0u32);
        let (mut owner, mut acl) = (ptr::null_mut(), ptr::null_mut());
        let (mut present, mut defaulted) = (0, 0);
        if GetSecurityDescriptorControl(p, &mut control, &mut revision) == 0 || control & 0x1000 == 0
            || GetSecurityDescriptorOwner(p, &mut owner, &mut defaulted) == 0 || owner.is_null()
            || IsWellKnownSid(owner, SYSTEM_SID) == 0
            || GetSecurityDescriptorDacl(p, &mut present, &mut acl, &mut defaulted) == 0
            || present == 0 || acl.is_null() { return Err("identity_acl_policy_mismatch"); }
        let mut size = AclSize { count: 0, used: 0, free: 0 };
        if GetAclInformation(acl, (&mut size as *mut AclSize).cast(), mem::size_of::<AclSize>() as u32, 2) == 0
            || size.count != 1 { return Err("identity_acl_policy_mismatch"); }
        let mut ace = ptr::null_mut();
        if GetAce(acl, 0, &mut ace) == 0 || ace.is_null() { return Err("identity_acl_policy_mismatch"); }
        let a = &*ace.cast::<AllowedAce>();
        if a.kind != 0 || a.flags != 0 || a.mask != KEY_ALL_ACCESS || a.size < 20
            || IsWellKnownSid((&a.sid_start as *const u32) as Handle, SYSTEM_SID) == 0 {
            return Err("identity_acl_policy_mismatch");
        }
    }
    Ok(())
}

fn provision_at(path: &str) -> Result<[u8;32]> {
    require_system()?;
    let material = DeviceIdentity::generate()?;
    let identity = DeviceIdentity::from_pkcs8(material.as_ref())?;
    let encrypted = protect(material.as_ref())?;
    drop(material);
    let path = wide(path);
    let policy = wide(POLICY);
    let mut descriptor = Local(ptr::null_mut());
    let mut h = ptr::null_mut();
    let mut disposition = 0;
    unsafe {
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(policy.as_ptr(), 1, &mut descriptor.0, ptr::null_mut()) == 0 {
            return Err("identity_acl_create_failed");
        }
        let sa = SecurityAttributes { len: mem::size_of::<SecurityAttributes>() as u32, descriptor: descriptor.0, inherit: 0 };
        if RegCreateKeyExW(HKLM, path.as_ptr(), 0, ptr::null_mut(), 0, KEY_READ | KEY_WRITE | VIEW64,
            &sa, &mut h, &mut disposition) != 0 { return Err("identity_store_create_failed"); }
    }
    let key = Key(h);
    // Apenas o processo que criou a chave pode gravar. Nunca sobrescrever.
    if disposition != 1 { return Err("identity_store_already_exists"); }
    validate_acl(&key)?;
    let name = wide(VALUE);
    unsafe {
        if RegSetValueExW(key.0, name.as_ptr(), 0, 3, encrypted.as_ptr(), encrypted.len() as u32) != 0
            || RegFlushKey(key.0) != 0 { return Err("identity_store_write_failed"); }
    }
    Ok(identity.public_key())
}
fn load_at(path: &str, expected: &[u8;32]) -> Result<DeviceIdentity> {
    require_system()?;
    let mut h = ptr::null_mut();
    let path = wide(path);
    if unsafe { RegOpenKeyExW(HKLM, path.as_ptr(), 0, KEY_READ | VIEW64, &mut h) } != 0 {
        return Err("identity_store_unavailable");
    }
    let key = Key(h);
    validate_acl(&key)?;
    let mut data = vec![0u8; MAX_BLOB];
    let (mut kind, mut len) = (0, MAX_BLOB as u32);
    if unsafe { RegQueryValueExW(key.0, wide(VALUE).as_ptr(), ptr::null_mut(), &mut kind, data.as_mut_ptr(), &mut len) } != 0
        || kind != 3 || len == 0 || len as usize > MAX_BLOB { return Err("identity_store_invalid"); }
    data.truncate(len as usize);
    let identity = unprotect(&data)?;
    if &identity.public_key() != expected { return Err("identity_public_key_mismatch"); }
    Ok(identity)
}

/// Exclusivamente provisionamento explicito por LocalSystem. Sem fallback.
/// Se houver falha apos criar a chave, preservar para recuperacao administrativa.
#[allow(dead_code)]
pub(crate) fn provision() -> Result<[u8;32]> { provision_at(STORE) }
/// A chave publica esperada deve vir de vinculacao administrativa confiavel.
#[allow(dead_code)]
pub(crate) fn load(expected: &[u8;32]) -> Result<DeviceIdentity> { load_at(STORE, expected) }

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dpapi_roundtrip_current_account() {
        let material = DeviceIdentity::generate().unwrap();
        let identity = DeviceIdentity::from_pkcs8(material.as_ref()).unwrap();
        let encrypted = protect(material.as_ref()).unwrap();
        assert_ne!(encrypted.as_slice(), material.as_ref());
        assert_eq!(unprotect(&encrypted).unwrap().public_key(), identity.public_key());
        assert!(unprotect(b"invalid blob").is_err());
    }
    // Rodar somente no Windows descartavel sob LocalSystem, nao no endpoint real.
    #[test]
    #[ignore = "requires isolated Windows LocalSystem"]
    fn registry_system_only_roundtrip() {
        require_system().unwrap();
        let path = format!(r"SOFTWARE\DRGinfo-Identity-Lab-{}", uuid::Uuid::new_v4());
        let pubkey = provision_at(&path).unwrap();
        struct Cleanup(Vec<u16>);
        impl Drop for Cleanup {
            fn drop(&mut self) { unsafe { RegDeleteKeyExW(HKLM, self.0.as_ptr(), VIEW64, 0); } }
        }
        let _cleanup = Cleanup(wide(&path));
        assert_eq!(load_at(&path, &pubkey).unwrap().public_key(), pubkey);
        assert!(matches!(provision_at(&path), Err("identity_store_already_exists")));
        let mut wrong = pubkey; wrong[0] ^= 1;
        assert!(matches!(load_at(&path, &wrong), Err("identity_public_key_mismatch")));
        assert_eq!(load_at(&path, &pubkey).unwrap().public_key(), pubkey);
    }
}
RS
printf '\n// DRGinfo MEL023E3.5.2: custodia Windows (sem ativacao automatica).\n#[cfg(target_os = "windows")]\nmod drg_identity_windows;\n' >> src/lib.rs
cat > "$DOC" <<'MD'
# DRGinfo consultoria & suporte — MEL023E3.5.2

Baseline `2fc5cedf5`. Implementacao experimental Windows, nao ativada.

## Decisao

Custodia exclusiva LocalSystem, sem impersonacao. DPAPI por conta (sem flag
LOCAL_MACHINE), sem UI. Registro HKLM, vista 64 bits, chave dedicada
`SOFTWARE\DRGinfo-AcessoRemoto-Identity-v1`, valor REG_BINARY `Ed25519DpapiV1`.
Criacao com descritor SDDL `O:SYD:P(A;;KA;;;SY)`; verifica owner SYSTEM, DACL
protegida, uma unica ACE SYSTEM acesso total, sem heranca. Leitura pelo mesmo
handle apos verificacao. Administradores locais e kernel fazem parte da base
confiavel e podem assumir controle; nao e protecao contra comprometimento do SO.
Nao ha arquivo PKCS#8 em disco, exportacao, senha, IPC ou log de chave privada.
Buffer de saida DPAPI em claro e sobrescrito antes de LocalFree. Nao se garante
zeroizacao de todas as copias internas de Ring ou do SO.

## Operacao e recuperacao

`provision()` e explicito e somente cria chave nova; nunca sobrescreve uma
existente, mesmo vazia. `load(expected)` exige chave publica vinculada por
administracao confiavel; ausencia, adulteracao, ACL divergente ou chave publica
incorreta resultam em erro, sem regeneracao. A vinculacao administrativa e
persistencia confiavel da chave publica esperada sao escopo E3.5.3.
Se falhar apos criar a chave, preservar o estado e tratar em recuperacao
administrativa; nao apagar automaticamente. Backup/restore e rotacao exigem
procedimento de reenrolamento; DPAPI nao e backup portavel entre maquinas.
Nenhum acesso ao Registro durante a aplicacao Bash. Nenhuma ativacao do servico.

## Testes pendentes no Windows

Compilar primeiro o modulo no pipeline Windows. Teste unitario DPAPI no contexto
corrente: `cargo test --locked --lib drg_identity_windows::tests::dpapi_roundtrip_current_account`.
Teste de Registro em VM descartavel LocalSystem, explicitamente ignorado por
padrao: `cargo test --locked --lib drg_identity_windows::tests::registry_system_only_roundtrip -- --ignored`.
O teste cria chave exclusiva com UUID e remove apenas a chave criada apos sucesso
no provisionamento. Falha no provisionamento pode deixar chave de laboratorio
para inspecao. Homologar tambem persistencia apos reinicio, acesso negado a usuario
comum, ACL adulterada, blob adulterado, conta efetiva do servico e recuperacao.
Ainda nao compilado nem executado em Windows; nenhuma garantia de prontidao.
O uso de FFI Win32 explicita evita adicionar crates/alterar lockfiles.

## Referencias

- https://learn.microsoft.com/en-us/windows/win32/api/dpapi/nf-dpapi-cryptprotectdata
- https://learn.microsoft.com/en-us/windows/win32/api/dpapi/nf-dpapi-cryptunprotectdata
- https://learn.microsoft.com/en-us/windows/win32/api/winreg/nf-winreg-regcreatekeyexw
- https://learn.microsoft.com/en-us/windows/win32/sysinfo/registry-key-security-and-access-rights

## Rollback

Antes do commit, retirar apenas o modulo, a exportacao cfg Windows em src/lib.rs,
este documento e o script aplicador. Sem reset/clean global. A etapa nao modifica
Registro, VPS, pipeline, instalador, Cargo.lock nem o nucleo homologado.
MD
cp -- "$0" "$SELF"
# Checagem de diff rastreado e arquivos novos, sem compilacao Linux.
git diff --check -- src/lib.rs
for f in "$MOD" "$DOC" "$SELF"; do
    if grep -nE '[[:blank:]]+$' "$f"; then fail "Espacos excedentes: $f"; fi
done
rollback=0
echo '===== MEL023E3.5.2 IMPLEMENTACAO LOCAL PREPARADA; WINDOWS PENDENTE ====='
git status --short
