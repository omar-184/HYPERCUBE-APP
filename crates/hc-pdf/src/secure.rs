//! Passwords and document information, done on the file's bytes with lopdf
//! (PDFium can read these but not write them).

use std::collections::BTreeMap;
use std::sync::Arc;

use lopdf::encryption::crypt_filters::{Aes256CryptFilter, CryptFilter};
use lopdf::{EncryptionState, EncryptionVersion, Object, Permissions};

use crate::{PdfError, Result};

fn fail(e: impl Into<Box<dyn std::error::Error>>) -> PdfError {
    crate::told::working(e)
}

fn load(bytes: &[u8]) -> Result<lopdf::Document> {
    lopdf::Document::load_mem(bytes).map_err(crate::told::opening)
}

fn write(mut doc: lopdf::Document) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    doc.save_to(&mut out).map_err(fail)?;
    Ok(out)
}

/// What someone who opens the file with the open password may do. The
/// owner password always allows everything.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Allow {
    /// Print the file.
    pub print: bool,
    /// Copy text and pictures out of it.
    pub copy: bool,
    /// Change it (pages, forms, comments).
    pub edit: bool,
}

impl Default for Allow {
    fn default() -> Self {
        Allow {
            print: true,
            copy: true,
            edit: true,
        }
    }
}

/// Whether the file is protected with a password.
pub fn is_protected(bytes: &[u8]) -> bool {
    lopdf::Document::load_mem(bytes).is_ok_and(|d| d.is_encrypted())
        || lopdf::Document::load_mem(bytes)
            .is_err_and(|e| e.to_string().to_lowercase().contains("password"))
}

/// Whether the file has a certificate signature, which any change breaks.
/// A signature says which bytes it covers, and that stands in the file as it
/// is, never packed.
pub fn is_signed(bytes: &[u8]) -> bool {
    const RANGE: &[u8] = b"/ByteRange";
    bytes.windows(RANGE.len()).any(|w| w == RANGE)
}

/// Protects a file with AES-256. `open` is asked for when the file is
/// opened (empty: anyone can open it but only do what `allow` says);
/// `owner` unlocks everything (empty: the same as `open`, or, when
/// something is not allowed, a random one nobody knows: a reader given the
/// owner's password lifts every limit).
pub fn protect(bytes: &[u8], open: &str, owner: &str, allow: Allow) -> Result<Vec<u8>> {
    if open.is_empty() && owner.is_empty() {
        return Err(fail("give a password"));
    }
    let limits = !(allow.print && allow.copy && allow.edit);
    let mut unknown = String::new();
    if limits && owner.is_empty() {
        let mut bytes = [0u8; 16];
        getrandom::fill(&mut bytes).map_err(|e| fail(e.to_string()))?;
        unknown = bytes.iter().map(|b| format!("{b:02x}")).collect();
    } else if limits && owner == open {
        return Err(fail(
            "the two passwords must differ, or whoever opens the file may do everything",
        ));
    }
    let owner = match (owner.is_empty(), unknown.is_empty()) {
        (false, _) => owner,
        (true, false) => &unknown,
        (true, true) => open,
    };
    let mut doc = load(bytes)?;
    if doc.is_encrypted() {
        return Err(fail("the file already has a password; unlock it first"));
    }
    let mut permissions = Permissions::COPYABLE_FOR_ACCESSIBILITY;
    if allow.print {
        permissions |= Permissions::PRINTABLE | Permissions::PRINTABLE_IN_HIGH_QUALITY;
    }
    if allow.copy {
        permissions |= Permissions::COPYABLE;
    }
    if allow.edit {
        permissions |= Permissions::MODIFIABLE
            | Permissions::ANNOTABLE
            | Permissions::FILLABLE
            | Permissions::ASSEMBLABLE;
    }
    let mut key = [0u8; 32];
    getrandom::fill(&mut key).map_err(|e| fail(e.to_string()))?;
    let filter: Arc<dyn CryptFilter> = Arc::new(Aes256CryptFilter);
    let state = EncryptionState::try_from(EncryptionVersion::V5 {
        encrypt_metadata: true,
        crypt_filters: BTreeMap::from([(b"StdCF".to_vec(), filter)]),
        file_encryption_key: &key,
        stream_filter: b"StdCF".to_vec(),
        string_filter: b"StdCF".to_vec(),
        owner_password: owner,
        user_password: open,
        permissions,
    })
    .map_err(|e| {
        if e.to_string().contains("bidirectional") {
            fail(
                "a password with Arabic letters must start and end with an Arabic letter \
                 and not mix in Latin letters (a rule of the PDF standard)",
            )
        } else {
            fail(e)
        }
    })?;
    doc.encrypt(&state).map_err(fail)?;
    write(doc)
}

/// What the owner of a file asks its readers not to do.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Limits {
    /// Not to copy its text and pictures.
    pub no_copy: bool,
    /// Not to change it.
    pub no_edit: bool,
}

/// The limits of a file that opens without a password.
pub fn limits(bytes: &[u8]) -> Limits {
    lopdf::Document::load_mem(bytes)
        .ok()
        .and_then(|doc| doc.encryption_state.as_ref().map(|s| s.permissions()))
        .map_or_else(Limits::default, |p| Limits {
            no_copy: !p.contains(Permissions::COPYABLE),
            no_edit: !p.contains(Permissions::MODIFIABLE),
        })
}

/// Removes the password, given either the open or the owner password.
pub fn unlock(bytes: &[u8], password: &str) -> Result<Vec<u8>> {
    let mut doc =
        lopdf::Document::load_mem_with_options(bytes, lopdf::LoadOptions::with_password(password))
            .map_err(|e| {
                hc_core::raw::note(&format!("{e:?}"));
                PdfError::Open("the password is wrong, or it is damaged".into())
            })?;
    if !doc.was_encrypted() && !doc.is_encrypted() {
        return Err(fail(
            "the file has no password, so there is nothing to unlock",
        ));
    }
    if doc.trailer.get(b"Encrypt").is_ok() {
        doc.decrypt(password)
            .map_err(|_| PdfError::Open("wrong password".into()))?;
    }
    doc.trailer.remove(b"Encrypt");
    write(doc)
}

/// The document information fields Hypercube edits.
pub const FIELDS: [&str; 5] = ["Title", "Author", "Subject", "Keywords", "Creator"];

fn info_id(doc: &mut lopdf::Document) -> lopdf::ObjectId {
    if let Ok(Object::Reference(id)) = doc.trailer.get(b"Info") {
        return *id;
    }
    let id = doc.add_object(lopdf::Dictionary::new());
    doc.trailer.set("Info", Object::Reference(id));
    id
}

/// Reads the document information (title, author, ...), as (field, value).
pub fn metadata(bytes: &[u8]) -> Result<Vec<(String, String)>> {
    let doc = load(bytes)?;
    let Ok(Object::Reference(id)) = doc.trailer.get(b"Info") else {
        return Ok(Vec::new());
    };
    let Ok(dict) = doc.get_dictionary(*id) else {
        return Ok(Vec::new());
    };
    Ok(dict
        .iter()
        .filter_map(|(k, v)| {
            let value = lopdf::decode_text_string(v).ok()?;
            Some((String::from_utf8_lossy(k).into_owned(), value))
        })
        .collect())
}

/// Sets document information fields; an empty value removes the field. The
/// file's second copy of them (XMP) goes, since it would keep the old ones.
pub fn set_metadata(bytes: &[u8], fields: &[(&str, &str)]) -> Result<Vec<u8>> {
    let mut doc = load(bytes)?;
    let id = info_id(&mut doc);
    let dict = doc
        .get_object_mut(id)
        .and_then(Object::as_dict_mut)
        .map_err(fail)?;
    for (key, value) in fields {
        if value.is_empty() {
            dict.remove(key.as_bytes());
        } else {
            dict.set(*key, lopdf::text_string(value));
        }
    }
    if fields.iter().any(|(key, _)| FIELDS.contains(key))
        && let Ok(catalog) = doc.catalog_mut()
        && catalog.remove(b"Metadata").is_some()
    {
        doc.prune_objects();
    }
    write(doc)
}

/// Removes all document information and the XMP metadata.
pub fn clear_metadata(bytes: &[u8]) -> Result<Vec<u8>> {
    let mut doc = load(bytes)?;
    doc.trailer.remove(b"Info");
    if let Ok(catalog) = doc.catalog_mut() {
        catalog.remove(b"Metadata");
    }
    doc.prune_objects();
    write(doc)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Document, PageSize};

    fn sample() -> Vec<u8> {
        let size = PageSize {
            width: 200.0,
            height: 300.0,
        };
        Document::blank(&[size, size]).unwrap().to_bytes().unwrap()
    }

    #[test]
    fn a_certificate_signature_is_seen() {
        let mut bytes = sample();
        assert!(!is_signed(&bytes));
        bytes.extend(b"9 0 obj\n<</Type/Sig/ByteRange [0 10 20 30]>>\nendobj\n");
        assert!(is_signed(&bytes));
    }

    #[test]
    fn protect_then_unlock() {
        let plain = sample();
        assert!(!is_protected(&plain));
        assert!(protect(&plain, "سر-123", "", Allow::default()).is_err());
        // Nothing to unlock is said, not passed over.
        assert!(
            unlock(&plain, "x")
                .unwrap_err()
                .to_string()
                .contains("no password")
        );
        let locked = protect(&plain, "كلمة1سر", "owner", Allow::default()).unwrap();
        assert!(is_protected(&locked));
        assert!(Document::from_bytes(locked.clone()).is_err());
        let opened = Document::from_bytes_with_password(locked.clone(), "كلمة1سر").unwrap();
        assert_eq!(opened.page_count(), 2);
        assert!(unlock(&locked, "wrong").is_err());
        let back = unlock(&locked, "owner").unwrap();
        assert!(!is_protected(&back));
        assert_eq!(Document::from_bytes(back).unwrap().page_count(), 2);
        assert!(protect(&locked, "a", "", Allow::default()).is_err());
    }

    #[test]
    fn limits_hold_with_one_password() {
        let no_printing = Allow {
            print: false,
            ..Allow::default()
        };
        let locked = protect(&sample(), "open", "", no_printing).unwrap();
        // The open password must not count as the owner's.
        let doc = lopdf::Document::load_mem(&locked).unwrap();
        assert!(doc.is_encrypted());
        assert!(doc.authenticate_user_password("open").is_ok());
        assert!(doc.authenticate_owner_password("open").is_err());
        assert!(protect(&sample(), "same", "same", no_printing).is_err());
        assert_eq!(
            Document::from_bytes(unlock(&locked, "open").unwrap())
                .unwrap()
                .page_count(),
            2
        );
    }

    #[test]
    fn a_new_author_leaves_no_old_one() {
        let mut doc = load(&sample()).unwrap();
        let xmp = b"<x:xmpmeta><dc:creator>Old Name</dc:creator></x:xmpmeta>".to_vec();
        let id = doc.add_object(lopdf::Stream::new(lopdf::dictionary! {}, xmp));
        doc.catalog_mut()
            .unwrap()
            .set("Metadata", Object::Reference(id));
        let bytes = set_metadata(&write(doc).unwrap(), &[("Author", "New Name")]).unwrap();
        assert!(!bytes.windows(8).any(|w| w == b"Old Name"));
    }

    #[test]
    fn metadata_set_read_and_clear() {
        let bytes =
            set_metadata(&sample(), &[("Title", "تقرير المختبر"), ("Author", "Omar")]).unwrap();
        let fields = metadata(&bytes).unwrap();
        assert!(
            fields.contains(&("Title".into(), "تقرير المختبر".into())),
            "{fields:?}"
        );
        assert_eq!(
            Document::from_bytes(bytes.clone())
                .unwrap()
                .title()
                .as_deref(),
            Some("تقرير المختبر")
        );
        let removed = set_metadata(&bytes, &[("Author", "")]).unwrap();
        assert!(
            !metadata(&removed)
                .unwrap()
                .iter()
                .any(|(k, _)| k == "Author")
        );
        let cleared = clear_metadata(&bytes).unwrap();
        assert!(metadata(&cleared).unwrap().is_empty());
        assert_eq!(Document::from_bytes(cleared).unwrap().page_count(), 2);
    }
}
