//! DRGinfo MEL023E3.5.8.2: shared v2 wire codec (no I/O or admission).
//! Inputs must be derived from the actual request. Signature verification and
//! live authoritative checks remain mandatory at the caller.
pub const REQUEST_DOMAIN: &[u8] = b"DRGinfo/MEL023/issue-request/v2\0";
pub const GRANT_DOMAIN: &[u8] = b"DRGinfo/MEL023/grant/v2\0";
pub const PROOF_DOMAIN: &[u8] = b"DRGinfo/MEL023/device-proof/v2\0";
pub const CONTEXT_LEN: usize = 113;
pub const REF_LEN: usize = 40;
pub const GRANT_LEN: usize = GRANT_DOMAIN.len() + CONTEXT_LEN + 32 + 16 + 80;
pub const MAX_GENERATION: u64 = i64::MAX as u64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BindingRef {
    generation: u64,
    digest: [u8; 32],
}
impl BindingRef {
    pub fn new(generation: u64, digest: [u8;32]) -> Result<Self, &'static str> {
        if generation == 0 || generation > MAX_GENERATION {
            return Err("invalid_generation");
        }
        Ok(Self { generation, digest })
    }
    pub fn encode(&self) -> [u8;40] {
        let mut out = [0;40];
        out[..8].copy_from_slice(&self.generation.to_be_bytes());
        out[8..].copy_from_slice(&self.digest);
        out
    }
    pub fn decode(raw: &[u8]) -> Result<Self, &'static str> {
        if raw.len() != REF_LEN { return Err("invalid_binding_ref"); }
        Self::new(u64::from_be_bytes(raw[..8].try_into().unwrap()),
                  raw[8..].try_into().unwrap())
    }
    pub fn generation(&self) -> u64 { self.generation }
    pub fn digest(&self) -> &[u8;32] { &self.digest }
}

fn validate_context(context: &[u8;CONTEXT_LEN]) -> Result<bool, &'static str> {
    if context[..16] == [0;16] || context[16..32] == [0;16] {
        return Err("invalid_context");
    }
    match context[48] {
        1 | 2 if context[32..48] == [0;16] => Ok(false),
        3 | 4 | 5 if context[32..48] != [0;16]
            && context[32..48] != context[16..32] => Ok(true),
        _ => Err("invalid_context"),
    }
}
pub fn request_bytes(context: &[u8;CONTEXT_LEN], subject: BindingRef)
    -> Result<Vec<u8>, &'static str> {
    validate_context(context)?;
    let mut out = REQUEST_DOMAIN.to_vec();
    out.extend_from_slice(context);
    out.extend_from_slice(&subject.encode());
    Ok(out)
}
pub fn grant_bytes(context: &[u8;CONTEXT_LEN], key: &[u8;32],
    not_before: u64, expires: u64, subject: BindingRef, target: Option<BindingRef>)
    -> Result<Vec<u8>, &'static str> {
    if validate_context(context)? != target.is_some() { return Err("invalid_target_ref"); }
    if !matches!(expires.checked_sub(not_before), Some(1..=30)) {
        return Err("invalid_grant_time");
    }
    let mut out = GRANT_DOMAIN.to_vec();
    out.extend_from_slice(context);
    out.extend_from_slice(key);
    out.extend_from_slice(&not_before.to_be_bytes());
    out.extend_from_slice(&expires.to_be_bytes());
    out.extend_from_slice(&subject.encode());
    out.extend_from_slice(&target.map(|r|r.encode()).unwrap_or([0;40]));
    Ok(out)
}
#[derive(Debug)]
pub struct GrantFields {
    pub not_before: u64,
    pub expires: u64,
    pub subject: BindingRef,
    pub target: Option<BindingRef>,
}
/// Parse and compare exact context, expected device key and subject ref.
/// This is structural validation ONLY, not cryptographic authorization.
pub fn parse_grant(raw: &[u8], context: &[u8;CONTEXT_LEN], key: &[u8;32],
    subject: BindingRef, now: u64) -> Result<GrantFields, &'static str> {
    let connected = validate_context(context)?;
    if raw.len() != GRANT_LEN || !raw.starts_with(GRANT_DOMAIN) {
        return Err("invalid_grant_format");
    }
    let body = &raw[GRANT_DOMAIN.len()..];
    if &body[..113] != context || &body[113..145] != key {
        return Err("grant_context_mismatch");
    }
    let not_before = u64::from_be_bytes(body[145..153].try_into().unwrap());
    let expires = u64::from_be_bytes(body[153..161].try_into().unwrap());
    if !crate::current_with_skew(not_before, expires, now) { return Err("expired_or_future_grant"); }
    let actual = BindingRef::decode(&body[161..201])?;
    if actual != subject { return Err("binding_not_authoritative"); }
    let target = if connected {
        Some(BindingRef::decode(&body[201..241])?)
    } else {
        if body[201..241] != [0;40] { return Err("invalid_target_ref"); }
        None
    };
    if grant_bytes(context,key,not_before,expires,actual,target)? != raw {
        return Err("invalid_grant");
    }
    Ok(GrantFields { not_before, expires, subject: actual, target })
}
/// Alvo assinado pela Central dentro do grant: Some para conexao, None para registro.
/// Estrutural apenas; a assinatura do emissor deve ser verificada pelo chamador antes.
pub fn grant_target_ref(raw: &[u8]) -> Result<Option<BindingRef>, &'static str> {
    if raw.len() != GRANT_LEN || !raw.starts_with(GRANT_DOMAIN) {
        return Err("invalid_grant_format");
    }
    let body = &raw[GRANT_DOMAIN.len()..];
    let context: &[u8; CONTEXT_LEN] = body[..CONTEXT_LEN].try_into().map_err(|_| "invalid_grant_format")?;
    let target = &body[201..241];
    if validate_context(context)? {
        Ok(Some(BindingRef::decode(target)?))
    } else {
        if target != [0; 40] {
            return Err("invalid_target_ref");
        }
        Ok(None)
    }
}

pub fn proof_bytes(raw: &[u8]) -> Result<Vec<u8>, &'static str> {
    if raw.len() != GRANT_LEN || !raw.starts_with(GRANT_DOMAIN) {
        return Err("invalid_grant_format");
    }
    let mut out = PROOF_DOMAIN.to_vec();
    out.extend_from_slice(raw);
    Ok(out)
}
#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> ([u8;113], [u8;32], BindingRef, BindingRef) {
        let mut c = [0;113];
        c[15]=1; c[31]=2; c[47]=3; c[48]=3;
        c[49..81].fill(b'h'); c[81..113].fill(b'n');
        let mut a=[0;32]; let mut b=[0;32];
        for i in 0..32 {a[i]=i as u8;b[i]=(i+32) as u8;}
        (c,[b'k';32],BindingRef::new(2,a).unwrap(),BindingRef::new(5,b).unwrap())
    }
    fn hx(s:&str)->Vec<u8>{
        s.as_bytes().chunks_exact(2).map(|x|u8::from_str_radix(std::str::from_utf8(x).unwrap(),16).unwrap()).collect()
    }
    #[test]
    fn python_wire_vector(){
        let(c,k,a,b)=fixture();
        let g=grant_bytes(&c,&k,1800000000,1800000020,a,Some(b)).unwrap();
        assert_eq!(g,hx("445247696e666f2f4d454c3032332f6772616e742f7632000000000000000000000000000000000100000000000000000000000000000002000000000000000000000000000000030368686868686868686868686868686868686868686868686868686868686868686e6e6e6e6e6e6e6e6e6e6e6e6e6e6e6e6e6e6e6e6e6e6e6e6e6e6e6e6e6e6e6e6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b000000006b49d200000000006b49d2140000000000000002000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f0000000000000005202122232425262728292a2b2c2d2e2f303132333435363738393a3b3c3d3e3f"));
        assert_eq!(request_bytes(&c,a).unwrap(),hx("445247696e666f2f4d454c3032332f69737375652d726571756573742f7632000000000000000000000000000000000100000000000000000000000000000002000000000000000000000000000000030368686868686868686868686868686868686868686868686868686868686868686e6e6e6e6e6e6e6e6e6e6e6e6e6e6e6e6e6e6e6e6e6e6e6e6e6e6e6e6e6e6e6e0000000000000002000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f"));
        let f=parse_grant(&g,&c,&k,a,1800000010).unwrap();
        assert_eq!(f.target,Some(b));
        assert!(proof_bytes(&g).unwrap().starts_with(PROOF_DOMAIN));
    }
    #[test]
    fn negative_cases(){
        let(c,k,a,b)=fixture();
        let g=grant_bytes(&c,&k,10,30,a,Some(b)).unwrap();
        assert!(parse_grant(&g,&c,&k,b,20).is_err());
        assert!(parse_grant(&g,&c,&k,a,30).is_err());
        let future=grant_bytes(&c,&k,1000,1020,a,Some(b)).unwrap();
        assert!(parse_grant(&future,&c,&k,a,1000 - crate::CLOCK_SKEW_SECS - 1).is_err());
        assert!(parse_grant(&future,&c,&k,a,1000 - crate::CLOCK_SKEW_SECS).is_ok());
        assert!(parse_grant(&g[..g.len()-1],&c,&k,a,20).is_err());
        assert!(grant_bytes(&c,&k,10,41,a,Some(b)).is_err());
        assert!(grant_bytes(&c,&k,10,30,a,None).is_err());
        assert!(BindingRef::new(0,[0;32]).is_err());
        assert!(BindingRef::new(u64::MAX,[0;32]).is_err());
        let mut registration=c; registration[32..48].fill(0); registration[48]=1;
        let r=grant_bytes(&registration,&k,10,30,a,None).unwrap();
        assert_eq!(parse_grant(&r,&registration,&k,a,20).unwrap().target,None);
        let mut bad=r; *bad.last_mut().unwrap()=1;
        assert!(parse_grant(&bad,&registration,&k,a,20).is_err());
    }
    #[test]
    fn target_ref_comes_from_signed_grant(){
        let(c,k,a,b)=fixture();
        let g=grant_bytes(&c,&k,10,30,a,Some(b)).unwrap();
        assert_eq!(grant_target_ref(&g).unwrap(),Some(b));
        let mut registration=c; registration[32..48].fill(0); registration[48]=1;
        let r=grant_bytes(&registration,&k,10,30,a,None).unwrap();
        assert_eq!(grant_target_ref(&r).unwrap(),None);
        assert!(grant_target_ref(&g[..g.len()-1]).is_err());
    }
}
