//! MEGA's end-to-end encryption, the part a download needs (see [`super::mega`]): a file's bytes
//! are AES-128 in counter mode, so any part of it is decrypted from its place in the file alone
//! (several connections, a resume); a check value in the link's key says whether the whole file,
//! decrypted, is the one its owner uploaded.
//!
//! A file's key is 32 bytes: the AES key XORed with the other half, then that half: 8 bytes that
//! start every counter block, and the 8 bytes of the check value. MEGA's Security White Paper
//! (2nd edition, 2020, sections 4 and 5) describes this layout, how the chunks' check values
//! become one, the names' AES-CBC and the keys' AES-ECB. Not in it, and to be seen against a real
//! link: the counter blocks as written here (it says AES-CCM), the start of each chunk's check,
//! how chunks grow, the names' IV of zeros.

use std::io::{self, Read};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use aes::cipher::{BlockCipherDecrypt, BlockCipherEncrypt, KeyInit};

/// A block of AES.
const BLOCK: usize = 16;
/// Counter blocks made at once: the processor's AES works on several together.
const BATCH: usize = 64;
/// The first chunk of a file that has a check value of its own, and the step the next ones grow
/// by, up to [`CHUNK_MAX`].
const CHUNK_STEP: u64 = 128 << 10;
const CHUNK_MAX: u64 = 1 << 20;

/// A file's key, as its link carries it (or a folder's list, once opened with the folder's key).
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct FileKey {
    aes: [u8; 16],
    nonce: [u8; 8],
    check: [u8; 8],
}

impl std::fmt::Debug for FileKey {
    /// Never the key: it opens the file for whoever reads a log.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("FileKey(..)")
    }
}

impl FileKey {
    pub(crate) fn new(raw: &[u8; 32]) -> FileKey {
        let mut key = FileKey {
            aes: [0; 16],
            nonce: [0; 8],
            check: [0; 8],
        };
        for (i, k) in key.aes.iter_mut().enumerate() {
            *k = raw[i] ^ raw[i + 16];
        }
        key.nonce.copy_from_slice(&raw[16..24]);
        key.check.copy_from_slice(&raw[24..]);
        key
    }

    /// The AES key itself, which the file's name is encrypted with too.
    pub(crate) fn aes(&self) -> &[u8; 16] {
        &self.aes
    }

    /// What decrypts the file's bytes from `at` on.
    pub(crate) fn decipher(&self, at: u64) -> Decipher {
        Decipher {
            aes: aes::Aes128::new((&self.aes).into()),
            nonce: self.nonce,
            at,
        }
    }

    /// Whether the decrypted file at `path` has the check value of this key: each chunk's
    /// CBC-MAC, those chained by another, folded to 8 bytes. An empty file has no chunk, so
    /// nothing to check. `read` counts the bytes as they are read.
    pub(crate) fn matches(&self, path: &Path, read: &AtomicU64) -> io::Result<bool> {
        let file = std::fs::File::open(path)?;
        self.check_of(file, read)
            .map(|found| found.is_none_or(|c| c == self.check))
    }

    /// The check value of the decrypted bytes `from` gives; None when it gives none.
    fn check_of(&self, mut from: impl Read, read: &AtomicU64) -> io::Result<Option<[u8; 8]>> {
        let cipher = aes::Aes128::new((&self.aes).into());
        let mut whole = [0u8; BLOCK];
        let mut buf = vec![0u8; CHUNK_MAX as usize];
        let mut chunk = CHUNK_STEP;
        let mut any = false;
        loop {
            let n = fill(&mut from, &mut buf[..chunk as usize])?;
            if n == 0 {
                break;
            }
            any = true;
            let mut mac = [0u8; BLOCK];
            mac[..8].copy_from_slice(&self.nonce);
            mac[8..].copy_from_slice(&self.nonce);
            for part in buf[..n].chunks(BLOCK) {
                chain(&cipher, &mut mac, part);
            }
            chain(&cipher, &mut whole, &mac);
            read.fetch_add(n as u64, Ordering::Relaxed);
            chunk = (chunk + CHUNK_STEP).min(CHUNK_MAX);
        }
        let mut check = [0u8; 8];
        for i in 0..4 {
            check[i] = whole[i] ^ whole[i + 4];
            check[i + 4] = whole[i + 8] ^ whole[i + 12];
        }
        Ok(any.then_some(check))
    }
}

/// One step of a CBC-MAC: `part` (a block, or a file's last bytes, zeros after them) into `mac`.
fn chain(cipher: &aes::Aes128, mac: &mut [u8; BLOCK], part: &[u8]) {
    for (m, p) in mac.iter_mut().zip(part) {
        *m ^= p;
    }
    let mut block = aes::Block::from(*mac);
    cipher.encrypt_block(&mut block);
    mac.copy_from_slice(&block);
}

/// Reads until `buf` is full or the end; how much.
fn fill(from: &mut impl Read, buf: &mut [u8]) -> io::Result<usize> {
    let mut n = 0;
    while n < buf.len() {
        match from.read(&mut buf[n..]) {
            Ok(0) => break,
            Ok(more) => n += more,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(n)
}

/// Decrypts a file's bytes in order, from a place in it ([`FileKey::decipher`]).
pub(crate) struct Decipher {
    aes: aes::Aes128,
    nonce: [u8; 8],
    /// Where the next byte is in the file.
    at: u64,
}

impl Decipher {
    /// Decrypts `data`, the file's next bytes, in place.
    pub(crate) fn apply(&mut self, data: &mut [u8]) {
        let mut left = data;
        while !left.is_empty() {
            let skip = (self.at % BLOCK as u64) as usize;
            let n = left.len().min(BATCH * BLOCK - skip);
            let first = self.at / BLOCK as u64;
            let used = (skip + n).div_ceil(BLOCK);
            let mut blocks = [aes::Block::default(); BATCH];
            for (i, b) in blocks[..used].iter_mut().enumerate() {
                b[..8].copy_from_slice(&self.nonce);
                b[8..].copy_from_slice(&first.wrapping_add(i as u64).to_be_bytes());
            }
            self.aes.encrypt_blocks(&mut blocks[..used]);
            let (now, rest) = left.split_at_mut(n);
            let stream = blocks[..used].iter().flat_map(|b| b.iter()).skip(skip);
            for (d, k) in now.iter_mut().zip(stream) {
                *d ^= k;
            }
            self.at += n as u64;
            left = rest;
        }
    }
}

/// `data` decrypted block by block (AES-128-ECB: how a folder's key wraps its files' keys). None
/// when it isn't whole blocks.
pub(crate) fn unwrap_key(key: &[u8; 16], data: &[u8]) -> Option<Vec<u8>> {
    cbc(key, data, false)
}

/// `data` decrypted in CBC mode from an IV of zeros (a name's encryption). None when it isn't
/// whole blocks.
pub(crate) fn open_attributes(key: &[u8; 16], data: &[u8]) -> Option<Vec<u8>> {
    cbc(key, data, true)
}

fn cbc(key: &[u8; 16], data: &[u8], chained: bool) -> Option<Vec<u8>> {
    if data.is_empty() || !data.len().is_multiple_of(BLOCK) {
        return None;
    }
    let cipher = aes::Aes128::new(key.into());
    let mut before = [0u8; BLOCK];
    let mut out = Vec::with_capacity(data.len());
    for part in data.as_chunks::<BLOCK>().0 {
        let mut block = aes::Block::from(*part);
        cipher.decrypt_block(&mut block);
        out.extend(block.iter().zip(before).map(|(b, p)| b ^ p));
        if chained {
            before = *part;
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};

    /// The key 01 02 … 20, and what another implementation (OpenSSL, through Python's
    /// cryptography) made with it of [`content`].
    fn key() -> FileKey {
        FileKey::new(&std::array::from_fn(|i| i as u8 + 1))
    }

    fn content(len: usize) -> Vec<u8> {
        (0..len).map(|i| (i * 7 + i / 251) as u8).collect()
    }

    #[test]
    fn the_check_value_is_the_other_implementations() {
        for (len, check) in [
            (1, "2af07a3008e28e96"),
            (16, "64e28638c5050baf"),
            // One chunk exactly, one byte more, and past the chunks that grow.
            (131_072, "7ec77f906aa91ac7"),
            (131_073, "ea42bd1c92baa4e4"),
            (5_000_001, "308488b2b52b062d"),
        ] {
            let read = AtomicU64::new(0);
            let found = key().check_of(&content(len)[..], &read).unwrap();
            assert_eq!(found.map(hex::encode).as_deref(), Some(check), "{len}");
            assert_eq!(read.into_inner(), len as u64);
        }
        let none = key().check_of(&[][..], &AtomicU64::new(0)).unwrap();
        assert_eq!(none, None, "an empty file has nothing to check");
    }

    #[test]
    fn the_encryption_is_the_other_implementations() {
        let mut data = content(5_000_001);
        key().decipher(0).apply(&mut data);
        assert_eq!(
            hex::encode(&data[..24]),
            "f5a48273929e702c839c7aa7ee422e23e046c656170ad9b1"
        );
        assert_eq!(
            hex::encode(Sha256::digest(&data)),
            "80b5a5fad61c8b80c0a497bc70e3c0ac1bc2788da4cda5c6c8002b82374ccd83"
        );
    }

    proptest::proptest! {
        /// From any place in the file, in pieces of any size: the bytes of the whole.
        #[test]
        fn any_part_opens_on_its_own(
            from in 0usize..5000,
            pieces in proptest::collection::vec(0usize..1500, 1..8),
        ) {
            let len = 5000 + 8 * 1500;
            let mut stored = content(len);
            key().decipher(0).apply(&mut stored);
            let mut decipher = key().decipher(from as u64);
            let mut at = from;
            for n in pieces {
                let mut piece = stored[at..at + n].to_vec();
                decipher.apply(&mut piece);
                proptest::prop_assert_eq!(&piece[..], &content(len)[at..at + n]);
                at += n;
            }
        }
    }

    #[test]
    fn data_that_isnt_whole_blocks_doesnt_open() {
        for len in [0, 1, 15, 17] {
            assert_eq!(open_attributes(&[0; 16], &vec![0; len]), None);
            assert_eq!(unwrap_key(&[0; 16], &vec![0; len]), None);
        }
    }

    #[test]
    fn a_key_is_never_printed() {
        assert_eq!(format!("{:?}", key()), "FileKey(..)");
    }
}
