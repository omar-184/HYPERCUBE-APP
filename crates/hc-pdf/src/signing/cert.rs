//! Certificates: who a key belongs to, and what a signature made with the
//! key looks like.

use rsa::pkcs1::DecodeRsaPublicKey;
use sha2::Digest;

use super::asn::{self, BITS, Node, SEQ, oid};

/// What a certificate says.
#[derive(Debug, Clone)]
pub(super) struct Cert {
    pub der: Vec<u8>,
    /// The names as they stand in it, to compare.
    issuer: Vec<u8>,
    subject: Vec<u8>,
    serial: Vec<u8>,
    key_id: Option<Vec<u8>>,
    /// Who it is about, and who says so.
    pub name: String,
    pub by: String,
    /// Nobody else vouches for it.
    pub own: bool,
    pub from: i64,
    pub until: i64,
    /// The kind of key, what the kind needs, and the key.
    kind: Vec<u8>,
    curve: Vec<u8>,
    key: Vec<u8>,
}

/// A name as people read it: the person, or the firm, or the mail address.
fn name(node: &Node) -> String {
    let parts: Vec<(Vec<u8>, String)> = (node.kids().iter())
        .flat_map(Node::kids)
        .filter_map(|part| match part.kids()[..] {
            [kind, value, ..] => Some((kind.body.to_vec(), value.text())),
            _ => None,
        })
        .collect();
    [oid::NAME, oid::ORGANISATION, oid::EMAIL]
        .iter()
        .find_map(|want| parts.iter().find(|(kind, _)| kind == want))
        .or(parts.last())
        .map(|(_, text)| text.trim().to_owned())
        .unwrap_or_default()
}

impl Cert {
    pub fn read(der: &[u8]) -> Option<Cert> {
        let whole = asn::read(der)?.0;
        let inside = *whole.kids().first()?;
        let mut parts = inside.kids().into_iter().peekable();
        // The version, when it is written.
        parts.next_if(|n| n.tag == 0xA0);
        let serial = parts.next()?;
        let _made_with = parts.next()?;
        let issuer = parts.next()?;
        let dates = parts.next()?.kids();
        let subject = parts.next()?;
        let key = parts.next()?.kids();
        let kind = key.first()?.kids();
        // One byte says how many bits at the end do not count: none.
        let bits = key.get(1).filter(|n| n.tag == BITS)?;
        let more = parts.find(|n| n.tag == 0xA3);
        let key_id = more.and_then(|m| {
            let list = m.kids().first()?.kids();
            let one = list
                .iter()
                .map(Node::kids)
                .find(|e| e.first().is_some_and(|k| k.body == oid::KEY_ID))?;
            Some(asn::read(one.last()?.body)?.0.body.to_vec())
        });
        Some(Cert {
            der: whole.whole.to_vec(),
            issuer: issuer.whole.to_vec(),
            subject: subject.whole.to_vec(),
            serial: serial.body.to_vec(),
            key_id,
            name: name(&subject),
            by: name(&issuer),
            own: subject.whole == issuer.whole,
            from: dates.first()?.time()?,
            until: dates.get(1)?.time()?,
            kind: kind.first()?.body.to_vec(),
            curve: kind.get(1).map(|n| n.body.to_vec()).unwrap_or_default(),
            key: bits.body.get(1..)?.to_vec(),
        })
    }

    /// The issuer and the number, by which a signature names a certificate.
    pub fn id(&self) -> Vec<u8> {
        asn::list(SEQ, &[&self.issuer, &asn::put(asn::INTEGER, &self.serial)])
    }

    /// Whether a signature means this certificate.
    pub fn is_meant(&self, who: &Node) -> bool {
        if who.tag == SEQ {
            matches!(who.kids()[..], [issuer, serial]
                if issuer.whole == self.issuer && serial.body == self.serial)
        } else {
            // The number of the key.
            self.key_id.as_deref() == Some(who.octets().as_slice())
        }
    }

    /// Whether the certificate is as its issuer made it, when the issuer's
    /// own certificate is among `all` and the kind of signature is known.
    pub fn vouched(&self, all: &[Cert]) -> Option<bool> {
        let parts = asn::read(&self.der)?.0.kids();
        let [inside, how, signature, ..] = parts[..] else {
            return Some(false);
        };
        let hash = match how.kids().first()?.body {
            oid::RSA_SHA1 | oid::EC_SHA1 => Hash::Sha1,
            oid::RSA_SHA256 | oid::EC_SHA256 => Hash::Sha256,
            oid::RSA_SHA384 | oid::EC_SHA384 => Hash::Sha384,
            oid::RSA_SHA512 | oid::EC_SHA512 => Hash::Sha512,
            _ => return None,
        };
        let digest = hash.of(&[inside.whole]);
        // More than one may go by the same name.
        let tried: Vec<bool> = (all.iter().filter(|c| c.subject == self.issuer))
            .filter_map(|c| c.made(&how, hash, &digest, signature.body.get(1..)?).ok())
            .collect();
        (!tried.is_empty()).then(|| tried.contains(&true))
    }

    /// Whether `signature` was made over a text with this hash, with the key
    /// that belongs to the certificate. An error says what is not known.
    pub fn made(&self, how: &Node, hash: Hash, digest: &[u8], signature: &[u8]) -> Checked {
        let parts = how.kids();
        let method = parts.first().map(|n| n.body).unwrap_or_default();
        if self.kind == oid::RSA || self.kind == oid::RSA_PSS {
            let key = rsa::PublicKey::from_pkcs1_der(&self.key)
                .map_err(|_| "the key of the certificate cannot be read")?;
            if method == oid::RSA_PSS {
                return made_pss(&key, parts.get(1), hash, digest, signature);
            }
            let known = [
                oid::RSA,
                oid::RSA_SHA1,
                oid::RSA_SHA256,
                oid::RSA_SHA384,
                oid::RSA_SHA512,
            ]
            .contains(&method);
            return if known {
                Ok(hash.made_plain(&key, digest, signature))
            } else {
                Err(KIND)
            };
        }
        if self.kind != oid::EC
            || ![
                oid::EC,
                oid::EC_SHA1,
                oid::EC_SHA256,
                oid::EC_SHA384,
                oid::EC_SHA512,
            ]
            .contains(&method)
        {
            return Err(KIND);
        }
        const BAD: &str = "the key of the certificate cannot be read";
        if self.curve == oid::P256 {
            use p256::ecdsa::signature::hazmat::PrehashVerifier;
            let key = p256::ecdsa::VerifyingKey::from_sec1_bytes(&self.key).map_err(|_| BAD)?;
            let sign = p256::ecdsa::Signature::from_der(signature);
            Ok(sign.is_ok_and(|s| key.verify_prehash(digest, &s).is_ok()))
        } else if self.curve == oid::P384 {
            use p384::ecdsa::signature::hazmat::PrehashVerifier;
            let key = p384::ecdsa::VerifyingKey::from_sec1_bytes(&self.key).map_err(|_| BAD)?;
            let sign = p384::ecdsa::Signature::from_der(signature);
            Ok(sign.is_ok_and(|s| key.verify_prehash(digest, &s).is_ok()))
        } else {
            Err(KIND)
        }
    }
}

/// Whether a signature is right, or why that cannot be told.
pub(super) type Checked = Result<bool, &'static str>;

pub(super) const KIND: &str = "it is a kind of signature Hypercube does not know";

/// How a text is boiled down to a few bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Hash {
    Sha1,
    Sha256,
    Sha384,
    Sha512,
}

impl Hash {
    pub fn read(kind: &Node) -> Result<Hash, &'static str> {
        let name = if kind.tag == asn::OID {
            Some(*kind)
        } else {
            kind.kids().first().copied()
        };
        match name.map(|n| n.body) {
            Some(oid::SHA1) => Ok(Hash::Sha1),
            Some(oid::SHA256) => Ok(Hash::Sha256),
            Some(oid::SHA384) => Ok(Hash::Sha384),
            Some(oid::SHA512) => Ok(Hash::Sha512),
            _ => Err(KIND),
        }
    }

    pub fn of(self, parts: &[&[u8]]) -> Vec<u8> {
        fn run<D: Digest>(parts: &[&[u8]]) -> Vec<u8> {
            let mut d = D::new();
            parts.iter().for_each(|p| d.update(p));
            d.finalize().to_vec()
        }
        match self {
            Hash::Sha1 => run::<sha1::Sha1>(parts),
            Hash::Sha256 => run::<sha2::Sha256>(parts),
            Hash::Sha384 => run::<sha2::Sha384>(parts),
            Hash::Sha512 => run::<sha2::Sha512>(parts),
        }
    }

    /// Whether a signature with RSA, made the older and usual way, is right.
    fn made_plain(self, key: &rsa::PublicKey, digest: &[u8], signature: &[u8]) -> bool {
        match self {
            Hash::Sha1 => key.pkcs1v15_verify_prehash::<sha1::Sha1>(digest, signature),
            Hash::Sha256 => key.pkcs1v15_verify_prehash::<sha2::Sha256>(digest, signature),
            Hash::Sha384 => key.pkcs1v15_verify_prehash::<sha2::Sha384>(digest, signature),
            Hash::Sha512 => key.pkcs1v15_verify_prehash::<sha2::Sha512>(digest, signature),
        }
        .is_ok()
    }
}

/// The newer way of signing with RSA. Its settings name the hash and how
/// long the salt is.
fn made_pss(
    key: &rsa::PublicKey,
    settings: Option<&Node>,
    hash: Hash,
    digest: &[u8],
    signature: &[u8],
) -> Checked {
    let parts = settings.map(Node::kids).unwrap_or_default();
    let part = |tag: u8| {
        let part = parts.iter().find(|n| n.tag == tag)?;
        part.kids().first().copied()
    };
    // What is not written is SHA-1 with twenty bytes of salt.
    let own = part(0xA0).map_or(Ok(Hash::Sha1), |n| Hash::read(&n))?;
    let mask = match part(0xA1) {
        Some(n) => Hash::read(n.kids().get(1).ok_or(KIND)?)?,
        None => Hash::Sha1,
    };
    if own != hash || mask != hash {
        return Err(KIND);
    }
    let salt = part(0xA2).map_or(20, |n| {
        (n.body.iter()).fold(0usize, |all, b| all.saturating_mul(256) + usize::from(*b))
    });
    if salt > signature.len() {
        return Ok(false);
    }
    let right = match hash {
        Hash::Sha1 => key.verify(
            rsa::Pss::<sha1::Sha1>::new_with_salt(salt),
            digest,
            signature,
        ),
        Hash::Sha256 => key.verify(
            rsa::Pss::<sha2::Sha256>::new_with_salt(salt),
            digest,
            signature,
        ),
        Hash::Sha384 => key.verify(
            rsa::Pss::<sha2::Sha384>::new_with_salt(salt),
            digest,
            signature,
        ),
        Hash::Sha512 => key.verify(
            rsa::Pss::<sha2::Sha512>::new_with_salt(salt),
            digest,
            signature,
        ),
    };
    Ok(right.is_ok())
}
