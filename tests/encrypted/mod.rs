//! A page with text under a bar, encrypted in each common way, with and without a password that is
//! needed to open it. The library that reads the files also writes them here.
use lopdf::encryption::crypt_filters::{Aes128CryptFilter, Aes256CryptFilter, CryptFilter};
use lopdf::{Document, EncryptionState, EncryptionVersion, Object, Permissions, StringFormat};
use std::collections::BTreeMap;
use std::sync::Arc;

/// The name of each file and its bytes.
pub fn all(plain: &[u8]) -> Vec<(String, Vec<u8>)> {
    let mut files = Vec::new();
    for revision in [2, 3, 4, 6] {
        for (kind, password) in [("opens", ""), ("password", "tern")] {
            let name = format!("r{revision}_{kind}");
            files.push((name, encrypt(plain, revision, password)));
        }
    }
    // The dictionary may also be written into the trailer itself.
    for (revision, version) in [(3, 2), (4, 4)] {
        let entry = format!(
            "/Root 1 0 R /ID [(0123456789abcdef) (0123456789abcdef)] /Encrypt << /Filter /Standard \
             /V {version} /R {revision} /Length 128 /P -4 /O ({}) /U ({}) >>",
            "o".repeat(32),
            "u".repeat(32)
        );
        let at = plain.windows(11).rposition(|w| w == b"/Root 1 0 R");
        let (before, after) = plain.split_at(at.unwrap());
        let bytes = [before, entry.as_bytes(), &after[11..]].concat();
        files.push((format!("r{revision}_in_trailer"), bytes));
    }
    files
}

fn encrypt(plain: &[u8], revision: u8, user_password: &str) -> Vec<u8> {
    let mut doc = Document::load_mem(plain).unwrap();
    let id = Object::String(b"0123456789abcdef".to_vec(), StringFormat::Literal);
    doc.trailer.set("ID", vec![id.clone(), id]);
    let permissions = Permissions::PRINTABLE;
    let owner_password = "owner";
    let filter = |f: Arc<dyn CryptFilter>| BTreeMap::from([(b"StdCF".to_vec(), f)]);
    let version = match revision {
        2 => EncryptionVersion::V1 {
            document: &doc,
            owner_password,
            user_password,
            permissions,
        },
        3 => EncryptionVersion::V2 {
            document: &doc,
            owner_password,
            user_password,
            key_length: 128,
            permissions,
        },
        4 => EncryptionVersion::V4 {
            document: &doc,
            encrypt_metadata: true,
            crypt_filters: filter(Arc::new(Aes128CryptFilter)),
            stream_filter: b"StdCF".to_vec(),
            string_filter: b"StdCF".to_vec(),
            owner_password,
            user_password,
            permissions,
        },
        _ => EncryptionVersion::V5 {
            encrypt_metadata: true,
            crypt_filters: filter(Arc::new(Aes256CryptFilter)),
            file_encryption_key: &[7; 32],
            stream_filter: b"StdCF".to_vec(),
            string_filter: b"StdCF".to_vec(),
            owner_password,
            user_password,
            permissions,
        },
    };
    let state = EncryptionState::try_from(version).unwrap();
    doc.encrypt(&state).unwrap();
    let mut out = Vec::new();
    doc.save_to(&mut out).unwrap();
    out
}
