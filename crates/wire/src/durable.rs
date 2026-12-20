//! ML-DSA-87 checkpoint provider. The expanded private key lives only during a signing operation.

#[cfg(target_arch = "wasm32")]
pub(crate) use browser::{public, sign, verify};
#[cfg(not(target_arch = "wasm32"))]
pub(crate) use native::{public, sign, verify};

#[cfg(not(target_arch = "wasm32"))]
mod native {
    use crate::{Error, Result, box_key::Key};
    use aws_lc_rs::signature::{
        KeyPair, ML_DSA_87, ML_DSA_87_SIGNING, PqdsaKeyPair, UnparsedPublicKey,
    };

    /// The provider expands a 32-byte seed generated independently of the Ed25519 key.
    fn expand(seed: &Key) -> Result<PqdsaKeyPair> {
        match PqdsaKeyPair::from_seed(&ML_DSA_87_SIGNING, seed.expose()) {
            Ok(key) => Ok(key),
            Err(_) => Err(Error::Invalid),
        }
    }

    /// Use FIPS 204 raw public bytes on every platform.
    pub fn public(seed: &Key) -> Result<Vec<u8>> {
        let pair = match expand(seed) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        Ok(pair.public_key().as_ref().to_vec())
    }

    /// Pure ML-DSA with an application-domain transcript supplied by the caller.
    pub fn sign(seed: &Key, input: &[u8]) -> Result<Vec<u8>> {
        let pair = match expand(seed) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let mut sig = vec![0; ML_DSA_87_SIGNING.signature_len()];
        match pair.sign(input, &mut sig) {
            Ok(len) if len == sig.len() => Ok(sig),
            Ok(_) | Err(_) => Err(Error::Authentication),
        }
    }

    /// Reject alternative public key encodings even if a provider could parse them.
    pub fn verify(public: &[u8], input: &[u8], signature: &[u8]) -> Result<()> {
        if public.len() != 2592 || signature.len() != ML_DSA_87_SIGNING.signature_len() {
            return Err(Error::Invalid);
        }
        match UnparsedPublicKey::new(&ML_DSA_87, public).verify(input, signature) {
            Ok(()) => Ok(()),
            Err(_) => Err(Error::Authentication),
        }
    }
}

#[cfg(any(target_arch = "wasm32", test))]
mod browser {
    use crate::{Error, Result, box_key::Key};
    use ml_dsa::{
        KeyInit, Keypair, MlDsa87, Signature, Signer, SigningKey, Verifier, VerifyingKey,
    };

    /// This provider is restricted to the browser prototype.
    pub fn public(seed: &Key) -> Result<Vec<u8>> {
        let key = SigningKey::<MlDsa87>::from_seed(seed.expose().into());
        Ok(key.verifying_key().encode().to_vec())
    }

    /// Match the native pure signature format.
    pub fn sign(seed: &Key, input: &[u8]) -> Result<Vec<u8>> {
        let key = SigningKey::<MlDsa87>::from_seed(seed.expose().into());
        let result: std::result::Result<Signature<MlDsa87>, _> = key.try_sign(input);
        match result {
            Ok(sig) => Ok(sig.encode().to_vec()),
            Err(_) => Err(Error::Authentication),
        }
    }

    /// Both key and signature must match the exact parameter set.
    pub fn verify(public: &[u8], input: &[u8], signature: &[u8]) -> Result<()> {
        let key = match VerifyingKey::<MlDsa87>::new_from_slice(public) {
            Ok(value) => value,
            Err(_) => return Err(Error::Invalid),
        };
        let sig = match Signature::<MlDsa87>::try_from(signature) {
            Ok(value) => value,
            Err(_) => return Err(Error::Invalid),
        };
        match key.verify(input, &sig) {
            Ok(()) => Ok(()),
            Err(_) => Err(Error::Authentication),
        }
    }
}
#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::{browser, native};
    use crate::{Result, box_key::Key};

    /// Both implementations must import the same seed, produce identical public keys and verify each other.
    #[test]
    fn native_and_web_providers_exchange_standard_ml_dsa_87_signatures() -> Result<()> {
        let key = match Key::read(&[8; 32]) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let a = match native::public(&key) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let b = match browser::public(&key) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        assert_eq!(a, b);
        let bytes = b"Sillok interoperable membership fixture";
        let native_signature = match native::sign(&key, bytes) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let browser_signature = match browser::sign(&key, bytes) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        match native::verify(&a, bytes, &browser_signature) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        match browser::verify(&b, bytes, &native_signature) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        assert!(native::verify(&a, b"different", &browser_signature).is_err());
        assert!(browser::verify(&b, b"different", &native_signature).is_err());
        Ok(())
    }
}
