//! SSH key and certificate helpers for the settings screen.

use crate::types::{CertificateInfo, CompanionError, GeneratedKey, KeyInfo, PassphraseStatus};
use ssh_key::rand_core::OsRng;
use ssh_key::{Algorithm, Certificate, HashAlg, LineEnding, PrivateKey, PublicKey};

fn invalid(message: impl std::fmt::Display) -> CompanionError {
    CompanionError::InvalidKey {
        message: message.to_string(),
    }
}

/// Generates a new Ed25519 key pair.
pub fn generate_ed25519(comment: &str) -> Result<GeneratedKey, CompanionError> {
    let mut key = PrivateKey::random(&mut OsRng, Algorithm::Ed25519).map_err(invalid)?;
    key.set_comment(comment);
    let private_key = key.to_openssh(LineEnding::LF).map_err(invalid)?.to_string();
    let public = key.public_key();
    Ok(GeneratedKey {
        private_key,
        public_key: public.to_openssh().map_err(invalid)?,
        fingerprint: public.fingerprint(HashAlg::Sha256).to_string(),
    })
}

/// Describes a private key, and checks whether `passphrase` decrypts it.
/// The public half of an OpenSSH key is stored unencrypted, so an encrypted
/// key is described even without its passphrase.
pub fn inspect_private_key(
    private_key: &str,
    passphrase: Option<&str>,
) -> Result<KeyInfo, CompanionError> {
    let key = PrivateKey::from_openssh(private_key.trim()).map_err(|err| {
        invalid(format!(
            "Not an OpenSSH private key ({err}). Convert PEM keys with \
             `ssh-keygen -p -f KEYFILE` first."
        ))
    })?;
    let encrypted = key.is_encrypted();
    let passphrase = match passphrase.filter(|pass| !pass.is_empty()) {
        _ if !encrypted => PassphraseStatus::NotNeeded,
        None => PassphraseStatus::Missing,
        Some(pass) if key.decrypt(pass).is_ok() => PassphraseStatus::Correct,
        Some(_) => PassphraseStatus::Wrong,
    };
    let public: &PublicKey = &key.public_key().clone();
    Ok(KeyInfo {
        public_key: public.to_openssh().map_err(invalid)?,
        fingerprint: public.fingerprint(HashAlg::Sha256).to_string(),
        algorithm: key.algorithm().to_string(),
        encrypted,
        passphrase,
    })
}

/// Describes an OpenSSH certificate.
pub fn inspect_certificate(certificate: &str) -> Result<CertificateInfo, CompanionError> {
    let cert = Certificate::from_openssh(certificate.trim())
        .map_err(|err| invalid(format!("Not an OpenSSH certificate: {err}")))?;
    Ok(CertificateInfo {
        key_id: cert.key_id().to_string(),
        principals: cert.valid_principals().to_vec(),
        valid_after_secs: cert.valid_after(),
        valid_before_secs: cert.valid_before(),
        ca_fingerprint: cert
            .signature_key()
            .fingerprint(HashAlg::Sha256)
            .to_string(),
        public_key_fingerprint: PublicKey::from(cert.public_key().clone())
            .fingerprint(HashAlg::Sha256)
            .to_string(),
    })
}

/// Checks that `certificate` certifies the public half of `private_key`.
pub fn certificate_matches_key(
    private_key: &str,
    certificate: &str,
) -> Result<bool, CompanionError> {
    let key = PrivateKey::from_openssh(private_key.trim()).map_err(invalid)?;
    let cert = Certificate::from_openssh(certificate.trim()).map_err(invalid)?;
    Ok(cert.public_key() == key.public_key().key_data())
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn generate_and_inspect() {
        let key = generate_ed25519("phone").unwrap();
        assert!(key.public_key.starts_with("ssh-ed25519 "));
        assert!(key.public_key.ends_with(" phone"));
        let info = inspect_private_key(&key.private_key, None).unwrap();
        assert_eq!(info.public_key, key.public_key);
        assert_eq!(info.fingerprint, key.fingerprint);
        assert!(!info.encrypted);
        assert_eq!(info.passphrase, PassphraseStatus::NotNeeded);
        assert!(inspect_private_key("garbage", None).is_err());
    }

    #[test]
    fn inspect_encrypted_key() {
        let key = PrivateKey::random(&mut OsRng, Algorithm::Ed25519).unwrap();
        let expected = key.public_key().fingerprint(HashAlg::Sha256).to_string();
        let encrypted = key
            .encrypt(&mut OsRng, "correct horse")
            .unwrap()
            .to_openssh(LineEnding::LF)
            .unwrap();

        let check = |pass: Option<&str>| {
            let info = inspect_private_key(&encrypted, pass).unwrap();
            assert!(info.encrypted);
            assert_eq!(info.fingerprint, expected);
            info.passphrase
        };
        assert_eq!(check(None), PassphraseStatus::Missing);
        assert_eq!(check(Some("")), PassphraseStatus::Missing);
        assert_eq!(check(Some("wrong")), PassphraseStatus::Wrong);
        assert_eq!(check(Some("correct horse")), PassphraseStatus::Correct);
    }
}
