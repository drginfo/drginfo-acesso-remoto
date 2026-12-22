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
    fn SetNamedSecurityInfoW(object: *const u16, kind: i32, info: u32, owner: Handle, group: Handle, dacl: Handle, sacl: Handle) -> u32;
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

/// Recupera a identidade ja protegida, sem chave publica esperada. Uso restrito a retomada de interrupcao:
/// a chave vem do proprio PKCS#8 decifrado pelo DPAPI. Ok(None) so quando a chave nao existe.
/// ACL SYSTEM e integridade do DPAPI continuam obrigatorias (falha fechada).
#[allow(dead_code)]
pub(crate) fn load_existing() -> Result<Option<DeviceIdentity>> {
    require_system()?;
    let mut h = ptr::null_mut();
    let path = wide(STORE);
    let rc = unsafe { RegOpenKeyExW(HKLM, path.as_ptr(), 0, KEY_READ | VIEW64, &mut h) };
    if rc == 2 { return Ok(None); }
    if rc != 0 { return Err("identity_store_unavailable"); }
    let key = Key(h);
    validate_acl(&key)?;
    let mut data = vec![0u8; MAX_BLOB];
    let (mut kind, mut len) = (0, MAX_BLOB as u32);
    if unsafe { RegQueryValueExW(key.0, wide(VALUE).as_ptr(), ptr::null_mut(), &mut kind, data.as_mut_ptr(), &mut len) } != 0
        || kind != 3 || len == 0 || len as usize > MAX_BLOB { return Err("identity_store_invalid"); }
    data.truncate(len as usize);
    Ok(Some(unprotect(&data)?))
}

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

// Homologacao em VM descartavel, sem tocar na chave operacional STORE.
#[cfg(test)]
mod persistence_lab {
    use super::*;
    #[test]
    #[ignore = "requires isolated Windows VM and explicit phase"]
    fn registry_persistence_phases() {
        let raw = std::env::var("DRG_ID_LAB_UUID").expect("lab UUID required");
        let id = uuid::Uuid::parse_str(&raw).expect("invalid lab UUID");
        assert!(!id.is_nil());
        let path = format!(r"SOFTWARE\DRGinfo-Identity-Lab-{}", id);
        let phase = std::env::var("DRG_ID_LAB_PHASE").expect("phase required");
        if phase == "user-denied" {
            assert!(require_system().is_err(), "must run as non-SYSTEM");
            let mut h = ptr::null_mut();
            let rc = unsafe { RegOpenKeyExW(HKLM, wide(&path).as_ptr(), 0, KEY_READ | VIEW64, &mut h) };
            if rc == 0 { drop(Key(h)); }
            assert_eq!(rc, 5, "expected ERROR_ACCESS_DENIED, not a missing key");
            println!("OK: non-SYSTEM registry read denied");
            return;
        }
        require_system().expect("LocalSystem required");
        if phase == "create" {
            let public = provision_at(&path).unwrap();
            assert_eq!(load_at(&path, &public).unwrap().public_key(), public);
            assert!(matches!(provision_at(&path), Err("identity_store_already_exists")));
            println!("DRG_LAB_PUBLIC={}", hex::encode(public));
            println!("OK: created, ACL validated, duplicate refused");
            return;
        }
        let raw = std::env::var("DRG_ID_LAB_PUBLIC").expect("expected public key required");
        let public: [u8;32] = hex::decode(raw).expect("invalid public hex").try_into().expect("invalid public length");
        let identity = load_at(&path, &public).expect("expected identity and ACL required");
        let msg = b"DRGinfo/MEL023/windows-persistence-lab/v1";
        let sig = identity.sign(msg).unwrap();
        assert!(crate::drg_authorization::identity::verify(&public, msg, &sig));
        let mut wrong = public; wrong[0] ^= 1;
        assert!(matches!(load_at(&path, &wrong), Err("identity_public_key_mismatch")));
        match phase.as_str() {
            "check" => println!("OK: same identity, ACL and signature verified"),
            "cleanup" => {
                assert_eq!(unsafe { RegDeleteKeyExW(HKLM, wide(&path).as_ptr(), VIEW64, 0) }, 0);
                assert!(load_at(&path, &public).is_err());
                println!("OK: only matching lab key removed");
            }
            _ => panic!("invalid phase"),
        }
    }
}

// MEL023E3.5.8.2: armazenamento de dados publicos assinados, experimental.
// Reutiliza a politica SYSTEM ja homologada; nao armazena a ancora.
const BINDING_STORE: &str = r"SOFTWARE\DRGinfo-AcessoRemoto-Binding-v1";
const BINDING_VALUE: &str = "SignedRecordV1";
const BINDING_MAX: usize = 4096 + 64;

#[allow(dead_code)]
pub(crate) fn write_binding_once(data: &[u8]) -> Result<()> {
    require_system()?;
    if data.len() <= 64 || data.len() > BINDING_MAX { return Err("binding_size"); }
    let policy = wide(POLICY);
    let mut descriptor = Local(ptr::null_mut());
    let mut h = ptr::null_mut();
    let mut disposition = 0;
    unsafe {
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(policy.as_ptr(), 1, &mut descriptor.0, ptr::null_mut()) == 0 {
            return Err("binding_acl_create_failed");
        }
        let sa = SecurityAttributes { len: mem::size_of::<SecurityAttributes>() as u32, descriptor: descriptor.0, inherit: 0 };
        if RegCreateKeyExW(HKLM, wide(BINDING_STORE).as_ptr(), 0, ptr::null_mut(), 0,
            KEY_READ | KEY_WRITE | VIEW64, &sa, &mut h, &mut disposition) != 0 {
            return Err("binding_store_create_failed");
        }
    }
    let key = Key(h);
    if disposition != 1 { return Err("binding_store_already_exists"); }
    validate_acl(&key)?;
    unsafe {
        if RegSetValueExW(key.0, wide(BINDING_VALUE).as_ptr(), 0, 3, data.as_ptr(), data.len() as u32) != 0
            || RegFlushKey(key.0) != 0 { return Err("binding_store_write_failed"); }
    }
    Ok(())
}

#[allow(dead_code)]
pub(crate) fn read_binding() -> Result<Vec<u8>> {
    require_system()?;
    let mut h = ptr::null_mut();
    if unsafe { RegOpenKeyExW(HKLM, wide(BINDING_STORE).as_ptr(), 0, KEY_READ | VIEW64, &mut h) } != 0 {
        return Err("binding_store_unavailable");
    }
    let key = Key(h);
    validate_acl(&key)?;
    let mut data = vec![0u8; BINDING_MAX];
    let (mut kind, mut len) = (0, BINDING_MAX as u32);
    if unsafe { RegQueryValueExW(key.0, wide(BINDING_VALUE).as_ptr(), ptr::null_mut(), &mut kind, data.as_mut_ptr(), &mut len) } != 0
        || kind != 3 || len <= 64 || len as usize > BINDING_MAX { return Err("binding_store_invalid"); }
    data.truncate(len as usize);
    Ok(data)
}


// MEL023E3.5.8.2 v2: independent signed binding store; no legacy fallback.
mod binding_v2_store {
    use super::*;
    use crate::drg_authorization::provisioning_v2::BindingV2;
    use std::time::{SystemTime, UNIX_EPOCH};
    const PATH: &str = r"SOFTWARE\DRGinfo-AcessoRemoto-Binding-v2";
    const VALUE_V2: &str = "SignedRecordV2";
    const LOCK: &str = r"Global\DRGinfo-AcessoRemoto-Binding-v2-2b2ae6c5";
    const MAX: usize = 4160;
    #[link(name = "kernel32")]
    extern "system" {
        fn CreateMutexW(sa: *const SecurityAttributes, owner: i32, name: *const u16) -> Handle;
        fn WaitForSingleObject(handle: Handle, ms: u32) -> u32;
        fn ReleaseMutex(handle: Handle) -> i32;
    }
    struct Guard(Handle);
    impl Drop for Guard {
        fn drop(&mut self) { unsafe { ReleaseMutex(self.0); CloseHandle(self.0); } }
    }
    fn lock() -> Result<Guard> {
        require_system()?;
        let mut sd = Local(ptr::null_mut());
        let policy = wide("O:SYD:P(A;;GA;;;SY)");
        unsafe {
            if ConvertStringSecurityDescriptorToSecurityDescriptorW(policy.as_ptr(), 1, &mut sd.0, ptr::null_mut()) == 0 {
                return Err("binding_v2_mutex_acl");
            }
            let sa = SecurityAttributes { len: mem::size_of::<SecurityAttributes>() as u32, descriptor: sd.0, inherit: 0 };
            let h = CreateMutexW(&sa, 0, wide(LOCK).as_ptr());
            if h.is_null() { return Err("binding_v2_mutex_create"); }
            match WaitForSingleObject(h, 10000) {
                0 => Ok(Guard(h)),
                0x80 => { drop(Guard(h)); Err("binding_v2_mutex_abandoned") },
                _ => { CloseHandle(h); Err("binding_v2_mutex_wait") }
            }
        }
    }
    fn now() -> Result<u64> {
        SystemTime::now().duration_since(UNIX_EPOCH).map(|t| t.as_secs()).map_err(|_| "binding_v2_clock")
    }
    fn open(path: &str, create: bool) -> Result<Key> {
        let mut h = ptr::null_mut();
        let path = wide(path);
        if create {
            let mut sd = Local(ptr::null_mut());
            let mut disposition = 0;
            unsafe {
                if ConvertStringSecurityDescriptorToSecurityDescriptorW(wide(POLICY).as_ptr(), 1, &mut sd.0, ptr::null_mut()) == 0 { return Err("binding_v2_acl_create"); }
                let sa = SecurityAttributes { len: mem::size_of::<SecurityAttributes>() as u32, descriptor: sd.0, inherit: 0 };
                if RegCreateKeyExW(HKLM, path.as_ptr(), 0, ptr::null_mut(), 0, KEY_READ | KEY_WRITE | VIEW64, &sa, &mut h, &mut disposition) != 0 { return Err("binding_v2_create"); }
            }
        } else if unsafe { RegOpenKeyExW(HKLM, path.as_ptr(), 0, KEY_READ | VIEW64, &mut h) } != 0 { return Err("binding_v2_unavailable"); }
        let key = Key(h);
        validate_acl(&key)?;
        Ok(key)
    }
    fn read(key: &Key) -> Result<Option<Vec<u8>>> {
        let mut data = vec![0u8; MAX];
        let (mut kind, mut len) = (0, MAX as u32);
        let rc = unsafe { RegQueryValueExW(key.0, wide(VALUE_V2).as_ptr(), ptr::null_mut(), &mut kind, data.as_mut_ptr(), &mut len) };
        if rc == 2 { return Ok(None); } // missing value only; access denied is not absence
        if rc != 0 || kind != 3 || len <= 64 || len as usize > MAX { return Err("binding_v2_corrupt"); }
        data.truncate(len as usize);
        Ok(Some(data))
    }
    fn parts(data: &[u8]) -> Result<(&[u8;64], &[u8])> {
        if data.len() <= 64 || data.len() > MAX { return Err("binding_v2_size"); }
        let (s,r) = data.split_at(64);
        Ok((s.try_into().map_err(|_| "binding_v2_size")?, r))
    }
    fn historical(data: &[u8], anchor: &[u8;32], identity: &DeviceIdentity, id: &str) -> Result<BindingV2> {
        let (sig, raw) = parts(data)?;
        // Only to compare the signed prior generation, never to authorize access.
        let value: serde_json::Value = serde_json::from_slice(raw).map_err(|_| "binding_v2_history")?;
        let t = value.get("not_before").and_then(|x| x.as_u64()).ok_or("binding_v2_history")?;
        let b = BindingV2::verify_record(raw, sig, anchor, t)?;
        b.check_local(identity, id, t)?;
        Ok(b)
    }
    fn transition(old: &BindingV2, new: &BindingV2) -> Result<bool> {
        if old.subject() != new.subject() || old.hbbs_audience() != new.hbbs_audience()
            || old.hbbr_audience() != new.hbbr_audience() || old.device_key() != new.device_key()
            || old.grant_issuer() != new.grant_issuer() { return Err("binding_v2_roles_changed"); }
        if new.generation() < old.generation() { return Err("binding_v2_rollback"); }
        if new.generation() == old.generation() {
            if new.digest() != old.digest() { return Err("binding_v2_conflict"); }
            return Ok(false);
        }
        // Allow an authenticated later generation to recover an interrupted delivery.
        // Central still checks its exact current generation and digest on every grant.
        Ok(true)
    }
    fn update_at(path: &str, identity_path: &str, raw: &[u8], signature: &[u8;64], anchor: &[u8;32], id: &str) -> Result<()> {
        update_with(path, identity_path, raw, signature, anchor, id, None)
    }
    fn update_with(path: &str, identity_path: &str, raw: &[u8], signature: &[u8;64], anchor: &[u8;32], id: &str, recovered: Option<uuid::Uuid>) -> Result<()> {
        let _guard = lock()?;
        let t = now()?;
        let new = BindingV2::verify_record(raw, signature, anchor, t)?;
        let identity = load_at(identity_path, new.device_key())?;
        new.check_local(&identity, id, t)?;
        let key = open(path, true)?;
        let mut data = signature.to_vec(); data.extend_from_slice(raw);
        match read(&key)? {
            Some(old) => match historical(&old, anchor, &identity, id) {
                Ok(prior) => {
                    if !transition(&prior, &new)? {
                        // Re-flush an idempotent retry, including after a failed flush.
                        if unsafe { RegFlushKey(key.0) } != 0 { return Err("binding_v2_flush"); }
                        return Ok(());
                    }
                }
                // Registro local sem assinatura da ancora oficial (ex.: residuo de laboratorio): nao e
                // vinculo anterior autenticado, logo nao protege contra rollback. Somente a recuperacao
                // autenticada (enrolamento) o substitui; a instalacao inicial continua falhando fechada.
                Err("invalid_signature") if recovered.is_some() => {
                    crate::drg_authorization::provisioning_v2::check_install(&new, recovered)?;
                    hbb_common::log::warn!("DRGinfo producao: vinculo local sem assinatura oficial (motivo=invalid_signature) substituido pela recuperacao autenticada (geracao {}).", new.generation());
                }
                Err(e) => return Err(e),
            },
            None => {
                crate::drg_authorization::provisioning_v2::check_install(&new, recovered)?;
            }
        }
        new.check_time(now()?)?;
        // One REG_BINARY value; no separate generation marker that could tear.
        if unsafe { RegSetValueExW(key.0, wide(VALUE_V2).as_ptr(), 0, 3, data.as_ptr(), data.len() as u32) } != 0 { return Err("binding_v2_write"); }
        if unsafe { RegFlushKey(key.0) } != 0 { return Err("binding_v2_flush"); }
        if read(&key)?.as_deref() != Some(data.as_slice()) { return Err("binding_v2_readback"); }
        if recovered.is_some() { hbb_common::log::info!("DRGinfo producao: vinculo geracao {} persistido pela recuperacao autenticada.", new.generation()); }
        Ok(())
    }
    fn load_at_v2(path: &str, identity_path: &str, anchor: &[u8;32], id: &str) -> Result<(BindingV2, DeviceIdentity)> {
        let _guard = lock()?;
        let key = open(path, false)?;
        let data = read(&key)?.ok_or("binding_v2_missing")?;
        let (sig, raw) = parts(&data)?;
        let b = BindingV2::verify_record(raw, sig, anchor, now()?)?;
        let identity = load_at(identity_path, b.device_key())?;
        b.check_local(&identity, id, now()?)?;
        Ok((b, identity))
    }
    pub(super) fn install(raw: &[u8], sig: &[u8;64], anchor: &[u8;32], id: &str) -> Result<()> {
        update_at(PATH, STORE, raw, sig, anchor, id)
    }
    pub(super) fn install_recovered(raw: &[u8], sig: &[u8;64], anchor: &[u8;32], id: &str, subject: uuid::Uuid) -> Result<()> {
        update_with(PATH, STORE, raw, sig, anchor, id, Some(subject))
    }
    pub(super) fn load(anchor: &[u8;32], id: &str) -> Result<(BindingV2, DeviceIdentity)> {
        load_at_v2(PATH, STORE, anchor, id)
    }
    #[cfg(test)]
    mod tests {
        use super::*;
        fn signer() -> DeviceIdentity { DeviceIdentity::from_pkcs8(DeviceIdentity::generate().unwrap().as_ref()).unwrap() }
        #[test]
        #[ignore = "isolated disposable Windows VM, LocalSystem only"]
        fn registry_v2_renewal() {
            require_system().unwrap();
            let uuid = uuid::Uuid::new_v4();
            let ip = format!(r"SOFTWARE\DRGinfo-Identity-V2-Lab-{}", uuid);
            let bp = format!(r"SOFTWARE\DRGinfo-Binding-V2-Lab-{}", uuid);
            struct Cleanup(Vec<String>);
            impl Drop for Cleanup { fn drop(&mut self) { for p in &self.0 { unsafe { RegDeleteKeyExW(HKLM, wide(p).as_ptr(), VIEW64, 0); } } } }
            let _cleanup = Cleanup(vec![bp.clone(), ip.clone()]);
            let device = provision_at(&ip).unwrap();
            let anchor = signer(); let issuer = signer();
            let a = anchor.public_key(); let t = now().unwrap();
            let make = |g:u64, expiry:u64| {
                let raw = serde_json::to_vec(&serde_json::json!({"version":2,"subject":uuid.to_string(),"rustdesk_id":"123456789", "hbbs_audience":"02020202-0202-0202-0202-020202020202","hbbr_audience":"03030303-0303-0303-0303-030303030303","device_key":hex::encode(device),"grant_issuer":hex::encode(issuer.public_key()),"generation":g,"issued_at":t,"not_before":t,"expires":expiry})).unwrap();
                let mut msg=b"DRGinfo/MEL023/provisioning/v2\0".to_vec(); msg.extend_from_slice(&raw);
                let sig=anchor.sign(&msg).unwrap(); (raw,sig)
            };
            let (r1,s1)=make(1,t+600); let (r2,s2)=make(2,t+600); let (conflict,cs)=make(2,t+601);
            assert!(update_at(&bp,&ip,&r2,&s2,&a,"123456789").is_err());
            update_at(&bp,&ip,&r1,&s1,&a,"123456789").unwrap();
            update_at(&bp,&ip,&r1,&s1,&a,"123456789").unwrap();
            std::thread::scope(|scope| {
                let x=scope.spawn(|| update_at(&bp,&ip,&r2,&s2,&a,"123456789"));
                let y=scope.spawn(|| update_at(&bp,&ip,&r2,&s2,&a,"123456789"));
                x.join().unwrap().unwrap(); y.join().unwrap().unwrap();
            });
            assert!(update_at(&bp,&ip,&r1,&s1,&a,"123456789").is_err());
            assert!(update_at(&bp,&ip,&conflict,&cs,&a,"123456789").is_err());
            assert!(load_at_v2(&bp,&ip,&a,"987654321").is_err());
            let (b,key)=load_at_v2(&bp,&ip,&a,"123456789").unwrap();
            assert_eq!(b.generation(),2); assert_eq!(key.public_key(),device);
            println!("OK: v2 install, renewal, concurrency, replay/conflict and local binding");
        }
        #[test]
        fn recovery_replaces_foreign_anchor_residual_only_when_authenticated() {
            let uuid = uuid::Uuid::new_v4();
            let ip = format!(r"SOFTWARE\DRGinfo-Identity-V2-Lab-{}", uuid);
            let bp = format!(r"SOFTWARE\DRGinfo-Binding-V2-Lab-{}", uuid);
            struct Cleanup(Vec<String>);
            impl Drop for Cleanup { fn drop(&mut self) { for p in &self.0 { unsafe { RegDeleteKeyExW(HKLM, wide(p).as_ptr(), VIEW64, 0); } } } }
            let _cleanup = Cleanup(vec![bp.clone(), ip.clone()]);
            let device = provision_at(&ip).unwrap();
            let official = signer(); let lab = signer(); let issuer = signer();
            let t = now().unwrap();
            let make = |sk: &DeviceIdentity, g:u64| {
                let raw = serde_json::to_vec(&serde_json::json!({"version":2,"subject":uuid.to_string(),"rustdesk_id":"123456789", "hbbs_audience":"02020202-0202-0202-0202-020202020202","hbbr_audience":"03030303-0303-0303-0303-030303030303","device_key":hex::encode(device),"grant_issuer":hex::encode(issuer.public_key()),"generation":g,"issued_at":t,"not_before":t,"expires":t+600})).unwrap();
                let mut msg=b"DRGinfo/MEL023/provisioning/v2\0".to_vec(); msg.extend_from_slice(&raw);
                let sig=sk.sign(&msg).unwrap(); (raw,sig)
            };
            let (lr, ls) = make(&lab, 1);
            let (r2, s2) = make(&official, 2);
            let (oa, la) = (official.public_key(), lab.public_key());
            // Residuo de laboratorio: gravado pela ancora de laboratorio (instalacao inicial aceita geracao 1).
            update_at(&bp, &ip, &lr, &ls, &la, "123456789").unwrap();
            // Caminho generico (sem recuperacao) continua recusando o residuo e a geracao 2.
            assert!(update_at(&bp, &ip, &r2, &s2, &oa, "123456789").is_err());
            // Recuperacao autenticada substitui somente o residuo sem assinatura oficial.
            update_with(&bp, &ip, &r2, &s2, &oa, "123456789", Some(uuid)).unwrap();
            let (b, _) = load_at_v2(&bp, &ip, &oa, "123456789").unwrap();
            assert_eq!(b.generation(), 2);
        }
    }
}
#[allow(dead_code)]
pub(crate) fn install_binding_v2(raw: &[u8], sig: &[u8;64], anchor: &[u8;32], id: &str) -> Result<()> {
    binding_v2_store::install(raw,sig,anchor,id)
}
#[allow(dead_code)]
pub(crate) fn install_recovered_binding_v2(raw: &[u8], sig: &[u8;64], anchor: &[u8;32], id: &str, subject: uuid::Uuid) -> Result<()> {
    binding_v2_store::install_recovered(raw,sig,anchor,id,subject)
}
#[allow(dead_code)]
pub(crate) fn load_binding_v2(anchor: &[u8;32], id: &str) -> Result<(crate::drg_authorization::provisioning_v2::BindingV2, DeviceIdentity)> {
    binding_v2_store::load(anchor,id)
}

// DRGinfo producao: registro de associacao (versao, chave publica, subject e ID). Sem segredo.
// Mesma politica SYSTEM e validacao de ACL dos demais registros. Criado uma vez; atualizado por valor.
const ASSOC_STORE: &str = r"SOFTWARE\DRGinfo-AcessoRemoto-Association-v1";
const ASSOC_VALUE: &str = "AssociationV1";
const ASSOC_MAX: usize = 512;

/// Cria a chave e grava o primeiro registro. Recusa se a chave ja existir (nunca sobrescreve por criacao).
#[allow(dead_code)]
pub(crate) fn create_association_once(data: &[u8]) -> Result<()> {
    require_system()?;
    if data.is_empty() || data.len() > ASSOC_MAX { return Err("assoc_size"); }
    let policy = wide(POLICY);
    let mut descriptor = Local(ptr::null_mut());
    let mut h = ptr::null_mut();
    let mut disposition = 0;
    unsafe {
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(policy.as_ptr(), 1, &mut descriptor.0, ptr::null_mut()) == 0 {
            return Err("assoc_acl_create_failed");
        }
        let sa = SecurityAttributes { len: mem::size_of::<SecurityAttributes>() as u32, descriptor: descriptor.0, inherit: 0 };
        if RegCreateKeyExW(HKLM, wide(ASSOC_STORE).as_ptr(), 0, ptr::null_mut(), 0,
            KEY_READ | KEY_WRITE | VIEW64, &sa, &mut h, &mut disposition) != 0 {
            return Err("assoc_store_create_failed");
        }
    }
    let key = Key(h);
    if disposition != 1 { return Err("assoc_store_already_exists"); }
    validate_acl(&key)?;
    unsafe {
        if RegSetValueExW(key.0, wide(ASSOC_VALUE).as_ptr(), 0, 3, data.as_ptr(), data.len() as u32) != 0
            || RegFlushKey(key.0) != 0 { return Err("assoc_store_write_failed"); }
    }
    Ok(())
}

/// Atualiza o valor de uma chave existente (ex.: pendente -> associado). Exige a chave e a ACL validas.
#[allow(dead_code)]
pub(crate) fn update_association(data: &[u8]) -> Result<()> {
    require_system()?;
    if data.is_empty() || data.len() > ASSOC_MAX { return Err("assoc_size"); }
    let mut h = ptr::null_mut();
    if unsafe { RegOpenKeyExW(HKLM, wide(ASSOC_STORE).as_ptr(), 0, KEY_READ | KEY_WRITE | VIEW64, &mut h) } != 0 {
        return Err("assoc_store_unavailable");
    }
    let key = Key(h);
    validate_acl(&key)?;
    unsafe {
        if RegSetValueExW(key.0, wide(ASSOC_VALUE).as_ptr(), 0, 3, data.as_ptr(), data.len() as u32) != 0
            || RegFlushKey(key.0) != 0 { return Err("assoc_store_write_failed"); }
    }
    Ok(())
}

/// Ok(None) somente se a chave nao existir (ERROR_FILE_NOT_FOUND). Qualquer outra falha e erro fechado.
#[allow(dead_code)]
pub(crate) fn read_association() -> Result<Option<Vec<u8>>> {
    require_system()?;
    let mut h = ptr::null_mut();
    let rc = unsafe { RegOpenKeyExW(HKLM, wide(ASSOC_STORE).as_ptr(), 0, KEY_READ | VIEW64, &mut h) };
    if rc == 2 { return Ok(None); }
    if rc != 0 { return Err("assoc_store_unavailable"); }
    let key = Key(h);
    validate_acl(&key)?;
    let mut data = vec![0u8; ASSOC_MAX];
    let (mut kind, mut len) = (0, ASSOC_MAX as u32);
    if unsafe { RegQueryValueExW(key.0, wide(ASSOC_VALUE).as_ptr(), ptr::null_mut(), &mut kind, data.as_mut_ptr(), &mut len) } != 0
        || kind != 3 || len == 0 || len as usize > ASSOC_MAX { return Err("assoc_store_invalid"); }
    data.truncate(len as usize);
    Ok(Some(data))
}

// DRGinfo producao: dados locais do codigo de associacao. Somente LocalSystem; DPAPI sem LOCAL_MACHINE.
fn unprotect_bytes(blob: &[u8]) -> Result<Vec<u8>> {
    if blob.is_empty() || blob.len() > MAX_BLOB { return Err("identity_invalid_blob_size"); }
    let input = Blob { len: blob.len() as u32, data: blob.as_ptr() as *mut u8 };
    let mut out = ProtectedOutput(Blob { len: 0, data: ptr::null_mut() }, true);
    let ok = unsafe { CryptUnprotectData(&input, ptr::null_mut(), ptr::null(), ptr::null_mut(),
        ptr::null_mut(), UI_FORBIDDEN, &mut out.0) };
    if ok == 0 || out.0.data.is_null() || out.0.len == 0 || out.0.len as usize > MAX_BLOB {
        return Err("identity_dpapi_unprotect_failed");
    }
    Ok(unsafe { slice::from_raw_parts(out.0.data, out.0.len as usize) }.to_vec())
}

/// Protege dados locais com DPAPI do LocalSystem. Somente LocalSystem.
pub(crate) fn seal_local(data: &[u8]) -> Result<Vec<u8>> { require_system()?; protect(data) }
/// Abre um blob DPAPI do LocalSystem. Somente LocalSystem.
pub(crate) fn open_local(blob: &[u8]) -> Result<Vec<u8>> { require_system()?; unprotect_bytes(blob) }

/// Aplica DACL protegida (sem herdar do pai) a um arquivo ou diretorio. Recebe apenas os SDDL fixos abaixo.
fn apply_dacl(path: &str, sddl: &str) -> Result<()> {
    require_system()?;
    let text = wide(sddl);
    let mut descriptor = Local(ptr::null_mut());
    unsafe {
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(text.as_ptr(), 1, &mut descriptor.0, ptr::null_mut()) == 0 {
            return Err("object_acl_create_failed");
        }
    }
    let (mut present, mut defaulted, mut acl) = (0, 0, ptr::null_mut());
    unsafe {
        if GetSecurityDescriptorDacl(descriptor.0, &mut present, &mut acl, &mut defaulted) == 0 || present == 0 || acl.is_null() {
            return Err("object_acl_create_failed");
        }
    }
    let target = wide(path);
    // SE_FILE_OBJECT = 1. DACL_SECURITY_INFORMATION (0x4) | PROTECTED_DACL_SECURITY_INFORMATION (0x80000000).
    let rc = unsafe { SetNamedSecurityInfoW(target.as_ptr(), 1, 0x0000_0004 | 0x8000_0000,
        ptr::null_mut(), ptr::null_mut(), acl, ptr::null_mut()) };
    if rc != 0 { return Err("object_acl_apply_failed"); }
    Ok(())
}

/// Diretorio privado: somente SYSTEM, herdado pelos arquivos criados dentro dele (OICI).
pub(crate) fn lock_private_dir(path: &str) -> Result<()> {
    require_system()?;
    std::fs::create_dir_all(path).map_err(|_| "private_dir_create_failed")?;
    apply_dacl(path, "D:P(A;OICI;FA;;;SY)")
}
/// Arquivo privado: somente SYSTEM.
pub(crate) fn lock_private_file(path: &str) -> Result<()> {
    require_system()?;
    apply_dacl(path, "D:P(A;;FA;;;SY)")
}

