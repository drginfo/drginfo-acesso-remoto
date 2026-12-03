//! Identidade Ed25519. Nao possui I/O, armazenamento ou provisionamento.
//! O chamador deve proteger o documento PKCS#8 com armazenamento seguro do SO.
use ring::{rand::SystemRandom, signature::{Ed25519KeyPair, KeyPair, UnparsedPublicKey, ED25519}};

/// Nao implementa Debug, Clone ou serializacao da chave privada.
pub struct DeviceIdentity(Ed25519KeyPair);

impl DeviceIdentity {
    /// Gera material privado PKCS#8 com o CSPRNG do sistema.
    /// O documento retornado e secreto; nao registrar em logs.
    pub fn generate() -> Result<ring::pkcs8::Document, &'static str> {
        Ed25519KeyPair::generate_pkcs8(&SystemRandom::new())
            .map_err(|_| "identity_generation_failed")
    }

    /// Restaura a mesma identidade de material privado previamente protegido.
    pub fn from_pkcs8(secret: &[u8]) -> Result<Self, &'static str> {
        Ed25519KeyPair::from_pkcs8(secret).map(Self)
            .map_err(|_| "invalid_private_identity")
    }

    pub fn public_key(&self) -> [u8; 32] {
        self.0.public_key().as_ref().try_into().expect("Ed25519 public key length")
    }

    /// Compativel com o callback de assinatura de request_grant.
    pub fn sign(&self, message: &[u8]) -> Result<[u8; 64], String> {
        self.0.sign(message).as_ref().try_into()
            .map_err(|_| "invalid_signature_length".to_string())
    }
}

/// Verifica assinatura com chave publica previamente confiavel.
pub fn verify(public_key: &[u8; 32], message: &[u8], signature: &[u8; 64]) -> bool {
    UnparsedPublicKey::new(&ED25519, public_key).verify(message, signature).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn identity_roundtrip_and_rejection() {
        let material = DeviceIdentity::generate().unwrap();
        let a = DeviceIdentity::from_pkcs8(material.as_ref()).unwrap();
        let restored = DeviceIdentity::from_pkcs8(material.as_ref()).unwrap();
        let other_material = DeviceIdentity::generate().unwrap();
        let other = DeviceIdentity::from_pkcs8(other_material.as_ref()).unwrap();
        assert_eq!(a.public_key(), restored.public_key());
        assert_ne!(a.public_key(), other.public_key());
        let message = b"DRGinfo/MEL023/identity-test/v1";
        let sig = a.sign(message).unwrap();
        assert!(verify(&restored.public_key(), message, &sig));
        assert!(!verify(&other.public_key(), message, &sig));
        assert!(!verify(&a.public_key(), b"altered", &sig));
        assert!(DeviceIdentity::from_pkcs8(b"invalid").is_err());
    }
}
