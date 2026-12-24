use crate::trust::canonical_json::{to_canonical_bytes, JsonValue};
use crate::trust::TrustError;
use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine as _;
use rsa::pkcs8::spki::DecodePublicKey;
use rsa::pkcs8::{DecodePrivateKey, EncodePrivateKey, EncodePublicKey, LineEnding};
use rsa::pss::{Signature, SigningKey as PssSigningKey, VerifyingKey as PssVerifyingKey};
use rsa::signature::{RandomizedSigner, SignatureEncoding, Verifier};
use rsa::traits::PublicKeyParts;
use rsa::{RsaPrivateKey, RsaPublicKey};
use sha2::{Digest, Sha256};
use std::fmt;
use std::path::Path;

pub const RSA_KEY_BITS: usize = 4096;
pub const RSA_PSS_SALT_LEN: usize = 32;
pub const KEY_ID_PREFIX: &str = "rsa4096:";
pub const SIGNATURE_ALGORITHM: &str = "rsa-pss-sha256";
pub const LOCK_SIGNING_DOMAIN_PREFIX: &[u8] = b"arca.lock.v1\n";
pub const ARCALINK_SIGNING_DOMAIN_PREFIX: &[u8] = b"arca.arcalink.v1\n";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SigningDomain {
    Lock,
    ArcLink,
}

impl SigningDomain {
    pub const fn prefix(self) -> &'static [u8] {
        match self {
            Self::Lock => LOCK_SIGNING_DOMAIN_PREFIX,
            Self::ArcLink => ARCALINK_SIGNING_DOMAIN_PREFIX,
        }
    }

    pub fn prefixed(self, payload: &[u8]) -> Vec<u8> {
        let prefix = self.prefix();
        let mut input = Vec::with_capacity(prefix.len() + payload.len());
        input.extend_from_slice(prefix);
        input.extend_from_slice(payload);
        input
    }
}

pub fn signing_input(domain: SigningDomain, payload: &[u8]) -> Vec<u8> {
    domain.prefixed(payload)
}

#[derive(Clone)]
pub struct PublicKey {
    inner: RsaPublicKey,
    spki_der: Vec<u8>,
    key_id: String,
}

impl fmt::Debug for PublicKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PublicKey")
            .field("key_id", &self.key_id)
            .finish()
    }
}

impl PublicKey {
    pub fn from_spki_der(der: &[u8]) -> Result<Self, TrustError> {
        let key = RsaPublicKey::from_public_key_der(der)
            .map_err(|_| TrustError::InvalidKey("cannot parse SPKI DER public key".to_string()))?;
        Self::from_rsa_public(key)
    }

    pub fn load_spki_der_file(path: &Path) -> Result<Self, TrustError> {
        let der = std::fs::read(path)?;
        Self::from_spki_der(&der)
    }

    fn from_rsa_public(inner: RsaPublicKey) -> Result<Self, TrustError> {
        let actual = inner.n().bits();
        if actual != RSA_KEY_BITS {
            return Err(TrustError::InvalidKeySize {
                expected: RSA_KEY_BITS,
                actual,
            });
        }
        let spki_der = inner
            .to_public_key_der()
            .map_err(|_| TrustError::InvalidKey("cannot encode SPKI DER public key".to_string()))?
            .as_bytes()
            .to_vec();
        let key_id = format!("{KEY_ID_PREFIX}{}", hex::encode(Sha256::digest(&spki_der)));
        Ok(Self {
            inner,
            spki_der,
            key_id,
        })
    }

    pub fn key_id(&self) -> &str {
        &self.key_id
    }

    pub fn spki_der(&self) -> &[u8] {
        &self.spki_der
    }

    pub fn write_spki_der_file(&self, path: &Path) -> Result<(), TrustError> {
        std::fs::write(path, &self.spki_der)?;
        Ok(())
    }

    pub fn verify_bytes(
        &self,
        domain: SigningDomain,
        payload: &[u8],
        signature_base64: &str,
    ) -> Result<(), TrustError> {
        let bytes = BASE64.decode(signature_base64.trim()).map_err(|_| {
            TrustError::InvalidSignature(
                "signature is not valid standard padded base64".to_string(),
            )
        })?;
        let signature = Signature::try_from(bytes.as_slice()).map_err(|_| {
            TrustError::InvalidSignature("malformed RSA-PSS signature bytes".to_string())
        })?;
        let verifying_key =
            PssVerifyingKey::<Sha256>::new_with_salt_len(self.inner.clone(), RSA_PSS_SALT_LEN);
        let input = signing_input(domain, payload);
        verifying_key
            .verify(&input, &signature)
            .map_err(|_| TrustError::InvalidSignature("signature verification failed".to_string()))
    }

    pub fn verify_canonical(
        &self,
        domain: SigningDomain,
        value: &JsonValue,
        signature_base64: &str,
    ) -> Result<(), TrustError> {
        let canonical = to_canonical_bytes(value)?;
        self.verify_bytes(domain, &canonical, signature_base64)
    }
}

pub struct SigningKey {
    private: RsaPrivateKey,
    public: PublicKey,
}

impl fmt::Debug for SigningKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SigningKey")
            .field("key_id", &self.public.key_id)
            .field("private_key", &"<redacted>")
            .finish()
    }
}

impl SigningKey {
    pub fn generate() -> Result<Self, TrustError> {
        let mut rng = rand_core::OsRng;
        let private = RsaPrivateKey::new(&mut rng, RSA_KEY_BITS)
            .map_err(|error| TrustError::Crypto(format!("key generation failed: {error}")))?;
        Self::from_private_key(private)
    }

    pub fn from_pkcs8_pem(pem: &str) -> Result<Self, TrustError> {
        let private = RsaPrivateKey::from_pkcs8_pem(pem).map_err(|_| {
            TrustError::InvalidKey("cannot parse PKCS#8 PEM private key".to_string())
        })?;
        Self::from_private_key(private)
    }

    pub fn load_pkcs8_pem_file(path: &Path) -> Result<Self, TrustError> {
        let pem = std::fs::read_to_string(path)?;
        Self::from_pkcs8_pem(&pem)
    }

    fn from_private_key(private: RsaPrivateKey) -> Result<Self, TrustError> {
        let actual = private.n().bits();
        if actual != RSA_KEY_BITS {
            return Err(TrustError::InvalidKeySize {
                expected: RSA_KEY_BITS,
                actual,
            });
        }
        let public = PublicKey::from_rsa_public(RsaPublicKey::from(&private))?;
        Ok(Self { private, public })
    }

    pub fn public_key(&self) -> &PublicKey {
        &self.public
    }

    pub fn key_id(&self) -> &str {
        self.public.key_id()
    }

    pub fn to_pkcs8_pem(&self) -> Result<String, TrustError> {
        let pem = self
            .private
            .to_pkcs8_pem(LineEnding::LF)
            .map_err(|_| TrustError::Crypto("cannot encode PKCS#8 PEM private key".to_string()))?;
        Ok(pem.to_string())
    }

    pub fn write_private_key_file(&self, path: &Path) -> Result<(), TrustError> {
        let pem = self.to_pkcs8_pem()?;
        write_private_pem_file(path, &pem)
    }

    pub fn sign_bytes(&self, domain: SigningDomain, payload: &[u8]) -> Result<String, TrustError> {
        let input = signing_input(domain, payload);
        let signing_key =
            PssSigningKey::<Sha256>::new_with_salt_len(self.private.clone(), RSA_PSS_SALT_LEN);
        let mut rng = rand_core::OsRng;
        let signature: Signature = signing_key
            .try_sign_with_rng(&mut rng, &input)
            .map_err(|error| TrustError::Crypto(format!("signing failed: {error}")))?;
        Ok(BASE64.encode(signature.to_bytes()))
    }

    pub fn sign_canonical(
        &self,
        domain: SigningDomain,
        value: &JsonValue,
    ) -> Result<String, TrustError> {
        let canonical = to_canonical_bytes(value)?;
        self.sign_bytes(domain, &canonical)
    }
}

pub fn write_private_pem_file(path: &Path, pem: &str) -> Result<(), TrustError> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    #[cfg(unix)]
    {
        use std::io::Write as _;
        use std::os::unix::fs::{OpenOptionsExt as _, PermissionsExt as _};
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create(true).truncate(true).mode(0o600);
        let mut file = options.open(path)?;
        file.write_all(pem.as_bytes())?;
        file.sync_all()?;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    }
    #[cfg(not(unix))]
    {
        std::fs::write(path, pem.as_bytes())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::trust::canonical_json::JsonValue;
    use std::fs;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::OnceLock;

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    fn test_key() -> &'static SigningKey {
        static KEY: OnceLock<SigningKey> = OnceLock::new();
        KEY.get_or_init(|| SigningKey::generate().expect("generate RSA-4096 test key"))
    }

    fn temp_root(name: &str) -> PathBuf {
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "arca-trust-crypto-test-{}-{name}-{id}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        root
    }

    fn fixture_public_spki_hex() -> String {
        "30820222300d06092a864886f70d01010105000382020f003082020a0282020100c5c1fc2fe59cee94bad79d8c17b5feec1e21bbecb248aa73a56193a90cb6cc910383cddbf23e11d9b8a8e8dddcf71ac6faa46a723c8a372c838e8d145c18ea18e185305822ccbc3d5b175fa31aabccbb81e5a0ef5083d5e20ee1ca1b20a71edcffd72fbd0299b8b3d3c0d457affa886dd9119758d8911f523230e8ce6d32a2805407cf620f931749ba5d47263b9201b1622a044098663f980894650c73bed41b771ef1bd449f378c9158aab1d5698cdd28915fc7f86f558b39fe856b503d6d7f3850398fa252db5d9bd4dd9da14019164e1755515b261c583f9c291a032885459e68ce138216c4ef6eecce0fb5edc6d42c277001c96fb739eb91236b62655446b7bda20acfa338c47e24f7950d02f9812f749fa1501d340fc417277b8bc415a2820922d0fe52ca36ee8c7cd8816cde57c43ee02a71b2fdcd76178f00471cab6e922bf12c6661bd6019a7a86bf4e9cd41aca234099407b61999cccf2b5c5fe708f7682631c3f9f2f57028ff3e68950c97628f3cdb58548bb6be29284e9e0b911f863ea80c60b7c21979d5c2925622db5d714030c6454008fe43cbcfb3798cfd241c2945aa3d1df77a2c70345c2627518b3984abfda94b32aa434d476e2a6e072ff7d4d41b805992bf08e2dfd4f44f2462e2203997c4a9aa3d67fe0ffb86c3eb1c1af3e1c358166cb97960a2aefbead64ce09e69cb0dcaa851bca7eb7504d1a6430203010001".to_string()
    }

    fn fixture_public_key() -> PublicKey {
        let der = hex::decode(fixture_public_spki_hex()).unwrap();
        PublicKey::from_spki_der(&der).unwrap()
    }

    #[test]
    fn key_metadata_key_id_and_spki_roundtrip() {
        assert_eq!(RSA_KEY_BITS, 4096);
        assert_eq!(RSA_PSS_SALT_LEN, 32);
        assert_eq!(KEY_ID_PREFIX, "rsa4096:");
        assert_eq!(SIGNATURE_ALGORITHM, "rsa-pss-sha256");

        let key = test_key();
        let key_id = key.key_id();
        assert!(key_id.starts_with("rsa4096:"));
        assert_eq!(key_id.len(), "rsa4096:".len() + 64);
        let der = key.public_key().spki_der();
        assert_eq!(der.len(), 550);
        let roundtrip = PublicKey::from_spki_der(der).unwrap();
        assert_eq!(roundtrip.key_id(), key_id);
        assert_eq!(roundtrip.spki_der(), der);
    }

    #[test]
    fn golden_public_key_key_id_vector() {
        let fixture = fixture_public_key();
        assert_eq!(
            fixture.key_id(),
            "rsa4096:da0a853458760d19328c14061e64b4fbcb0897b900e46fb04e1decd326eac0f1"
        );
    }

    #[test]
    fn pkcs8_pem_private_key_roundtrip_and_0600_permissions() {
        let key = test_key();
        let pem = key.to_pkcs8_pem().unwrap();
        assert!(pem.contains("-----BEGIN PRIVATE KEY-----"));
        let loaded = SigningKey::from_pkcs8_pem(&pem).unwrap();
        assert_eq!(loaded.key_id(), key.key_id());

        let root = temp_root("key-file");
        let path = root.join("publisher.pkey");
        key.write_private_key_file(&path).unwrap();
        let loaded_file = SigningKey::load_pkcs8_pem_file(&path).unwrap();
        assert_eq!(loaded_file.key_id(), key.key_id());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
        let loaded_pem = fs::read_to_string(&path).unwrap();
        assert_eq!(loaded_pem, pem);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn debug_output_redacts_private_key_material() {
        let key = test_key();
        let debug = format!("{key:?}");
        assert!(debug.contains("<redacted>"));
        assert!(debug.contains(key.key_id()));
        assert!(!debug.contains("BEGIN PRIVATE KEY"));
    }

    #[test]
    fn signs_and_verifies_canonical_envelope_in_lock_and_arcalink_domains() {
        let key = test_key();
        let value = JsonValue::object([
            ("schema", JsonValue::integer(1)),
            ("item_id", JsonValue::string("demo")),
        ])
        .unwrap();
        let signature = key.sign_canonical(SigningDomain::Lock, &value).unwrap();
        assert_eq!(signature.len(), 684);
        assert!(signature.ends_with('='));
        let decoded = BASE64.decode(&signature).unwrap();
        assert_eq!(decoded.len(), 512);
        key.public_key()
            .verify_canonical(SigningDomain::Lock, &value, &signature)
            .unwrap();

        let second = key.sign_canonical(SigningDomain::Lock, &value).unwrap();
        assert_ne!(signature, second, "PSS salt is randomized");
        key.public_key()
            .verify_canonical(SigningDomain::Lock, &value, &second)
            .unwrap();

        let arc_link = key.sign_bytes(SigningDomain::ArcLink, b"payload").unwrap();
        key.public_key()
            .verify_bytes(SigningDomain::ArcLink, b"payload", &arc_link)
            .unwrap();
    }

    #[test]
    fn wrong_key_tampered_bytes_wrong_domain_and_bad_base64_fail() {
        let key = test_key();
        let value = JsonValue::object([("a", JsonValue::integer(1))]).unwrap();
        let signature = key.sign_canonical(SigningDomain::Lock, &value).unwrap();

        let fixture = fixture_public_key();
        assert!(matches!(
            fixture.verify_canonical(SigningDomain::Lock, &value, &signature),
            Err(TrustError::InvalidSignature(_))
        ));

        let tampered = JsonValue::object([("a", JsonValue::integer(2))]).unwrap();
        assert!(matches!(
            key.public_key()
                .verify_canonical(SigningDomain::Lock, &tampered, &signature),
            Err(TrustError::InvalidSignature(_))
        ));

        assert!(matches!(
            key.public_key()
                .verify_canonical(SigningDomain::ArcLink, &value, &signature),
            Err(TrustError::InvalidSignature(_))
        ));

        let raw = key.sign_bytes(SigningDomain::Lock, b"bytes").unwrap();
        assert!(matches!(
            key.public_key()
                .verify_bytes(SigningDomain::Lock, b"bytez", &raw),
            Err(TrustError::InvalidSignature(_))
        ));

        assert!(matches!(
            key.public_key()
                .verify_bytes(SigningDomain::Lock, b"bytes", "not base64!!"),
            Err(TrustError::InvalidSignature(_))
        ));

        let mut decoded = BASE64.decode(&raw).unwrap();
        decoded[10] ^= 0x01;
        let altered = BASE64.encode(decoded);
        assert!(matches!(
            key.public_key()
                .verify_bytes(SigningDomain::Lock, b"bytes", &altered),
            Err(TrustError::InvalidSignature(_))
        ));
    }

    #[test]
    fn domain_prefixes_and_signing_input_are_golden() {
        assert_eq!(SigningDomain::Lock.prefix(), b"arca.lock.v1\n");
        assert_eq!(SigningDomain::ArcLink.prefix(), b"arca.arcalink.v1\n");
        assert_eq!(
            signing_input(SigningDomain::Lock, b"{\"a\":1}"),
            b"arca.lock.v1\n{\"a\":1}"
        );
        assert_eq!(
            signing_input(SigningDomain::ArcLink, b"{\"a\":1}"),
            b"arca.arcalink.v1\n{\"a\":1}"
        );
    }

    #[test]
    fn rejects_invalid_key_material_and_non_4096_keys() {
        assert!(matches!(
            SigningKey::from_pkcs8_pem("not a pem"),
            Err(TrustError::InvalidKey(_))
        ));
        assert!(matches!(
            PublicKey::from_spki_der(b"not der"),
            Err(TrustError::InvalidKey(_))
        ));
        let mut rng = rand_core::OsRng;
        let small = RsaPrivateKey::new(&mut rng, 2048).unwrap();
        let pem = small.to_pkcs8_pem(LineEnding::LF).unwrap();
        assert!(matches!(
            SigningKey::from_pkcs8_pem(&pem),
            Err(TrustError::InvalidKeySize {
                expected: 4096,
                actual: 2048
            })
        ));
    }
}
