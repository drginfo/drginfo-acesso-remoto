//! Verificacao do comprovante HBBS de 146 bytes (magic DRG23DR) recebido pelo cliente.
//! Formato identico ao emitido por drginfo-rustdesk-server/src/drg_relay_auth.rs.
//! A chave verificadora e rs_pk, ja fixada no cliente: nenhuma autoridade nova.
use crate::identity::verify;
use sha2::{Digest, Sha256};
use uuid::Uuid;

pub const RECEIPT_MAGIC: &[u8; 8] = b"DRG23DR\0";
pub const RECEIPT_LEN: usize = 146;
const BODY_LEN: usize = 82; // magic, audience, sessao, dois UUIDs, porta, expiracao
const MAX_VALIDITY_SECS: u64 = 20; // mesmo limite aplicado pelo HBBS

/// Valores que o cliente conhece por conta propria e que o comprovante deve repetir.
pub struct ReceiptExpectation {
    pub audience: Uuid, // audiencia do HBBR
    pub session: Uuid,  // UUID da sessao negociada no C2
    pub first: Uuid,    // iniciador (primeiro UUID do comprovante)
    pub second: Uuid,   // destinatario (segundo UUID do comprovante)
    pub port: u16,      // porta do HBBR escolhida pelo servidor
    pub now: u64,       // relogio local, em segundos Unix
}

/// Confere formato, vinculo, validade e assinatura. Devolve o SHA-256 dos 146 bytes,
/// que e o receipt_digest usado no desafio D1. Qualquer falha retorna Err.
pub fn verify_receipt(receipt: &[u8], rs_pk: &[u8; 32], exp: &ReceiptExpectation) -> Result<[u8; 32], String> {
    if receipt.len() != RECEIPT_LEN || &receipt[..8] != RECEIPT_MAGIC {
        return Err("receipt_format".into());
    }
    if receipt[8..24] != *exp.audience.as_bytes()
        || receipt[24..40] != *exp.session.as_bytes()
        || receipt[40..56] != *exp.first.as_bytes()
        || receipt[56..72] != *exp.second.as_bytes()
        || receipt[72..74] != exp.port.to_be_bytes()
    {
        return Err("receipt_binding".into());
    }
    let expiry = u64::from_be_bytes(receipt[74..82].try_into().map_err(|_| "receipt_format")?);
    if expiry <= exp.now || expiry > exp.now.saturating_add(MAX_VALIDITY_SECS) {
        return Err("receipt_expired".into());
    }
    let sig: [u8; 64] = receipt[BODY_LEN..].try_into().map_err(|_| "receipt_format")?;
    if !verify(rs_pk, &receipt[..BODY_LEN], &sig) {
        return Err("receipt_signature".into());
    }
    Ok(Sha256::digest(receipt).into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ring::signature::{Ed25519KeyPair, KeyPair};

    const NOW: u64 = 1_800_000_000;
    const PORT: u16 = 32117;

    fn aud() -> Uuid { Uuid::from_bytes([1; 16]) }
    fn sess() -> Uuid { Uuid::from_bytes([2; 16]) }
    fn first() -> Uuid { Uuid::from_bytes([3; 16]) }
    fn second() -> Uuid { Uuid::from_bytes([4; 16]) }

    fn keypair(seed: u8) -> Ed25519KeyPair { Ed25519KeyPair::from_seed_unchecked(&[seed; 32]).unwrap() }

    // Monta um comprovante no mesmo layout que o HBBS publica.
    fn receipt(kp: &Ed25519KeyPair, port: u16, expiry: u64) -> Vec<u8> {
        let mut raw = RECEIPT_MAGIC.to_vec();
        raw.extend_from_slice(aud().as_bytes());
        raw.extend_from_slice(sess().as_bytes());
        raw.extend_from_slice(first().as_bytes());
        raw.extend_from_slice(second().as_bytes());
        raw.extend_from_slice(&port.to_be_bytes());
        raw.extend_from_slice(&expiry.to_be_bytes());
        let sig = kp.sign(&raw);
        raw.extend_from_slice(sig.as_ref());
        raw
    }

    fn pk(kp: &Ed25519KeyPair) -> [u8; 32] { kp.public_key().as_ref().try_into().unwrap() }

    fn exp() -> ReceiptExpectation {
        ReceiptExpectation { audience: aud(), session: sess(), first: first(), second: second(), port: PORT, now: NOW }
    }

    #[test]
    fn accepts_valid_receipt_and_returns_sha256_of_all_bytes() {
        let kp = keypair(9);
        let r = receipt(&kp, PORT, NOW + 10);
        let digest = verify_receipt(&r, &pk(&kp), &exp()).unwrap();
        assert_eq!(digest, <[u8; 32]>::from(Sha256::digest(&r)));
    }

    #[test]
    fn rejects_signature_from_other_key() {
        let r = receipt(&keypair(8), PORT, NOW + 10);
        assert_eq!(verify_receipt(&r, &pk(&keypair(9)), &exp()).unwrap_err(), "receipt_signature");
    }

    #[test]
    fn rejects_port_and_order_mismatch() {
        let kp = keypair(9);
        let r = receipt(&kp, PORT + 1, NOW + 10);
        assert_eq!(verify_receipt(&r, &pk(&kp), &exp()).unwrap_err(), "receipt_binding");
        let r = receipt(&kp, PORT, NOW + 10);
        let mut swapped = exp();
        swapped.first = second();
        swapped.second = first();
        assert_eq!(verify_receipt(&r, &pk(&kp), &swapped).unwrap_err(), "receipt_binding");
    }

    #[test]
    fn rejects_expired_and_overlong_validity() {
        let kp = keypair(9);
        let expired = receipt(&kp, PORT, NOW);
        assert_eq!(verify_receipt(&expired, &pk(&kp), &exp()).unwrap_err(), "receipt_expired");
        let overlong = receipt(&kp, PORT, NOW + MAX_VALIDITY_SECS + 1);
        assert_eq!(verify_receipt(&overlong, &pk(&kp), &exp()).unwrap_err(), "receipt_expired");
    }

    #[test]
    fn rejects_bad_length_and_magic() {
        let kp = keypair(9);
        let r = receipt(&kp, PORT, NOW + 10);
        assert_eq!(verify_receipt(&r[..RECEIPT_LEN - 1], &pk(&kp), &exp()).unwrap_err(), "receipt_format");
        let mut bad = r.clone();
        bad[0] ^= 1;
        assert_eq!(verify_receipt(&bad, &pk(&kp), &exp()).unwrap_err(), "receipt_format");
    }
}
