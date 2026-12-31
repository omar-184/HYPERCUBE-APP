//! The key and the certificate a person signs with.

use p12_keystore::{KeyStore, KeyStoreEntry, Pkcs12ImportPolicy, PrivateKey, PrivateKeyChain};
use rsa::pkcs1::EncodeRsaPublicKey;
use rsa::pkcs8::{DecodePrivateKey, EncodePrivateKey};
use sha2::{Digest, Sha256};

use super::asn::{BITS, INTEGER, OCTETS, OID, SEQ, SET, list, oid, put, time};
use super::cert::{Cert, Hash};
use super::refuse;
use crate::Result;

enum Key {
    Rsa(Box<rsa::PrivateKey>),
    P256(p256::ecdsa::SigningKey),
    P384(p384::ecdsa::SigningKey),
}

/// A key with its certificate, ready to sign with.
pub struct Identity {
    key: Key,
    /// The certificate of the key first, then those that vouch for it.
    pub(super) certs: Vec<Cert>,
}

impl std::fmt::Debug for Identity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Identity({})", self.name())
    }
}

/// How long a certificate made here can be used: five years.
const LASTS: i64 = 5 * 365 * 24 * 60 * 60;

/// The kind of a value and its settings: none.
fn kind(name: &[u8]) -> Vec<u8> {
    list(SEQ, &[&put(OID, name), &put(0x05, &[])])
}

impl Identity {
    /// Opens a certificate file (`.pfx` or `.p12`).
    pub fn open(file: &[u8], password: &str) -> Result<Identity> {
        let store = KeyStore::from_pkcs12(file, password, Pkcs12ImportPolicy::Relaxed).map_err(
            |e| match e {
                p12_keystore::error::Error::MacError(_) => refuse("the password is not right"),
                p12_keystore::error::Error::DerError(_) => {
                    refuse("this is not a certificate file (.pfx or .p12)")
                }
                _ => refuse("the certificate file cannot be opened with this password"),
            },
        )?;
        let chain = store
            .private_key_chain()
            .map(|(_, chain)| chain)
            .ok_or_else(|| refuse("the file has no key to sign with"))?;
        let der = chain.key().as_der();
        let key = if let Ok(key) = rsa::PrivateKey::from_pkcs8_der(der) {
            Key::Rsa(Box::new(key))
        } else if let Ok(key) = p256::SecretKey::from_pkcs8_der(der) {
            Key::P256(key.into())
        } else if let Ok(key) = p384::SecretKey::from_pkcs8_der(der) {
            Key::P384(key.into())
        } else {
            return Err(refuse("Hypercube cannot sign with this kind of key"));
        };
        let mut certs: Vec<Cert> = (chain.certs().iter())
            .filter_map(|c| Cert::read(c.as_der()))
            .collect();
        // The one that belongs to the key, wherever it stands.
        let mut made = Identity {
            key,
            certs: Vec::new(),
        };
        let (digest, how) = (Sha256::digest(b"Hypercube"), made.method());
        let signature = made.sign(&digest)?;
        let how = super::asn::read(&how).map(|n| n.0);
        let own = certs.iter().position(|c| {
            how.is_some_and(|how| c.made(&how, Hash::Sha256, &digest, &signature) == Ok(true))
        });
        let own = own.ok_or_else(|| refuse("the file has no certificate for its key"))?;
        let own = certs.remove(own);
        certs.insert(0, own);
        made.certs = certs;
        Ok(made)
    }

    /// Makes a key and a certificate that says whose it is, and gives them
    /// as a `.pfx` file locked with the password.
    pub fn make(name: &str, email: &str, password: &str, now: i64) -> Result<Vec<u8>> {
        let (name, email) = (name.trim(), email.trim());
        if name.is_empty() {
            return Err(refuse("give the name to sign with"));
        }
        if name.chars().count() > 64 {
            return Err(refuse("the name can have 64 letters at most"));
        }
        if password.is_empty() {
            return Err(refuse("give a password to lock the certificate with"));
        }
        if !email.is_empty() && (!email.is_ascii() || !email.contains('@')) {
            return Err(refuse("this is not an email address"));
        }
        let failed = |_| refuse("the key could not be made");
        let key = <rsa::PrivateKey as rsa::Generate>::try_generate().map_err(|_| failed(()))?;
        let public = key.to_public_key().to_pkcs1_der().map_err(|_| failed(()))?;
        let public = public.as_bytes();

        let one = |kind: &[u8], tag: u8, text: &str| {
            let pair = list(SEQ, &[&put(OID, kind), &put(tag, text.as_bytes())]);
            put(SET, &pair)
        };
        let mut who = one(oid::NAME, 0x0C, name);
        if !email.is_empty() {
            who.extend(one(oid::EMAIL, 0x16, email));
        }
        let who = put(SEQ, &who);
        let mut serial = [0u8; 16];
        getrandom::fill(&mut serial).map_err(|_| failed(()))?;
        // Above zero, and without zeros in front.
        serial[0] = serial[0] & 0x7F | 0x40;
        let bits = |bytes: &[u8]| put(BITS, &[&[0], bytes].concat());
        let extra = |kind: &[u8], must: bool, value: &[u8]| {
            let must: &[u8] = if must { &[0x01, 0x01, 0xFF] } else { &[] };
            list(SEQ, &[&put(OID, kind), must, &put(OCTETS, value)])
        };
        let key_id = Hash::Sha1.of(&[public]);
        let more = list(
            SEQ,
            &[
                // It vouches for nobody else.
                &extra(oid::CONSTRAINTS, true, &put(SEQ, &[])),
                // For signing: the two highest bits.
                &extra(oid::KEY_USE, true, &put(BITS, &[6, 0b1100_0000])),
                &extra(oid::KEY_ID, false, &put(OCTETS, &key_id)),
            ],
        );
        let inside = list(
            SEQ,
            &[
                &put(0xA0, &put(INTEGER, &[2])),
                &put(INTEGER, &serial),
                &kind(oid::RSA_SHA256),
                &who,
                // From yesterday on, for computers whose clock is behind.
                &list(SEQ, &[&time(now - 24 * 60 * 60), &time(now + LASTS)]),
                &who,
                &list(SEQ, &[&kind(oid::RSA), &bits(public)]),
                &put(0xA3, &more),
            ],
        );
        let signature = key
            .pkcs1v15_sign::<Sha256>(&inside)
            .map_err(|_| failed(()))?;
        let cert = list(SEQ, &[&inside, &kind(oid::RSA_SHA256), &bits(&signature)]);

        let secret = key.to_pkcs8_der().map_err(|_| failed(()))?;
        let chain = PrivateKeyChain::new(
            key_id,
            PrivateKey::from_der(secret.as_bytes()).map_err(|_| failed(()))?,
            [p12_keystore::Certificate::from_der(&cert).map_err(|_| failed(()))?],
        );
        let mut store = KeyStore::new();
        store.add_entry(name, KeyStoreEntry::PrivateKeyChain(chain));
        store.writer(password).write().map_err(|_| failed(()))
    }

    /// Whose certificate it is.
    pub fn name(&self) -> &str {
        self.certs
            .first()
            .map(|c| c.name.as_str())
            .unwrap_or_default()
    }

    /// Who vouches for it.
    pub fn issuer(&self) -> &str {
        self.certs
            .first()
            .map(|c| c.by.as_str())
            .unwrap_or_default()
    }

    /// Nobody else vouches for it, as with one made by the app: other
    /// programs show it as not trusted.
    pub fn is_own(&self) -> bool {
        self.certs.first().is_some_and(|c| c.own)
    }

    /// The last moment it can be used, in seconds since 1970.
    pub fn until(&self) -> i64 {
        self.certs.first().map_or(0, |c| c.until)
    }

    /// The kind of signature this key makes.
    pub(super) fn method(&self) -> Vec<u8> {
        match self.key {
            Key::Rsa(_) => kind(oid::RSA_SHA256),
            _ => list(SEQ, &[&put(OID, oid::EC_SHA256)]),
        }
    }

    /// Signs a text boiled down with SHA-256.
    pub(super) fn sign(&self, digest: &[u8]) -> Result<Vec<u8>> {
        let failed = "the key could not sign";
        match &self.key {
            Key::Rsa(key) => key
                .pkcs1v15_sign_prehash::<Sha256>(digest)
                .map_err(|_| refuse(failed)),
            Key::P256(key) => {
                use p256::ecdsa::signature::hazmat::PrehashSigner;
                let made: p256::ecdsa::Signature =
                    key.sign_prehash(digest).map_err(|_| refuse(failed))?;
                Ok(made.to_der().as_bytes().to_vec())
            }
            Key::P384(key) => {
                use p384::ecdsa::signature::hazmat::PrehashSigner;
                let made: p384::ecdsa::Signature =
                    key.sign_prehash(digest).map_err(|_| refuse(failed))?;
                Ok(made.to_der().as_bytes().to_vec())
            }
        }
    }
}
