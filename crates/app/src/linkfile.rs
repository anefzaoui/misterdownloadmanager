//! Link container files (#2740): the lists of links file hosts' forums share as one file.
//!
//! - **.rsdf** is read here. Its layout and fixed key are public (described at
//!   <https://blog.posativ.org/2011/rsdf-dlc-ccf-decryption/>): hexadecimal text, holding one
//!   base64 line per link; each line is AES-192 in 8-bit cipher feedback, and opens to `CCF: `
//!   and the address. The key hides nothing: it is the same in every file.
//! - **.dlc** needs a key that a service gives to programs registered with it. MDM is not one,
//!   and never uses another program's identity: the file is refused with the reason.
//! - **.ccf** has no public description to build it from: refused the same way.

use std::path::Path;

use aes::cipher::{BlockCipherEncrypt, KeyInit};
use base64::Engine as _;

/// The key every .rsdf file is written with.
const KEY: [u8; 24] = [
    0x8c, 0x35, 0x19, 0x2d, 0x96, 0x4d, 0xc3, 0x18, 0x2c, 0x6f, 0x84, 0xf3, 0x25, 0x22, 0x39, 0xeb,
    0x4a, 0x32, 0x0d, 0x25, 0, 0, 0, 0,
];

/// What stands before each address inside the file.
const MARK: &[u8] = b"CCF: ";

/// A kind of link container, by its file's extension.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Rsdf,
    /// .dlc or .ccf, which MDM can't open.
    Closed,
}

pub fn kind(path: &Path) -> Option<Kind> {
    let ext = path.extension()?.to_string_lossy().to_ascii_lowercase();
    match ext.as_str() {
        "rsdf" => Some(Kind::Rsdf),
        "dlc" | "ccf" => Some(Kind::Closed),
        _ => None,
    }
}

/// The addresses in an .rsdf file, in order, and how many of its lines couldn't be read.
pub fn open_rsdf(file: &[u8]) -> (Vec<String>, usize) {
    let Some(text) = unhex(file) else {
        return (Vec::new(), 0);
    };
    let cipher = aes::Aes192::new(&KEY.into());
    let mut start = [0xff; 16];
    encrypt(&cipher, &mut start);
    // Programs write the lines as one stream or each from the start: a line opens one way only,
    // and its mark tells which.
    let mut stream = start;
    let mut links = Vec::new();
    let mut unread = 0;
    for line in text.split(|b| matches!(b, b'\r' | b'\n')) {
        let line = line.trim_ascii();
        if line.is_empty() {
            continue;
        }
        let Ok(sealed) = base64::engine::general_purpose::STANDARD.decode(line) else {
            unread += 1;
            continue;
        };
        let link = address(&decipher(&cipher, stream, &sealed))
            .or_else(|| address(&decipher(&cipher, start, &sealed)));
        stream = after(stream, &sealed);
        match link {
            Some(link) => links.push(link),
            None => unread += 1,
        }
    }
    (links, unread)
}

/// Hexadecimal text as its bytes, white space left out; `None` when it is anything else.
fn unhex(text: &[u8]) -> Option<Vec<u8>> {
    let digits = text
        .iter()
        .filter(|b| !b.is_ascii_whitespace())
        .map(|b| char::from(*b).to_digit(16).map(|d| d as u8))
        .collect::<Option<Vec<u8>>>()?;
    let (pairs, rest) = digits.as_chunks::<2>();
    rest.is_empty()
        .then(|| pairs.iter().map(|[high, low]| (high << 4) | low).collect())
}

/// An opened line's address: what follows its mark, plain text without control characters.
fn address(line: &[u8]) -> Option<String> {
    let link = std::str::from_utf8(line.strip_prefix(MARK)?).ok()?.trim();
    (!link.is_empty() && !link.contains(char::is_control)).then(|| link.to_owned())
}

fn encrypt(cipher: &aes::Aes192, block: &mut [u8; 16]) {
    let mut b = aes::Block::from(*block);
    cipher.encrypt_block(&mut b);
    *block = b.into();
}

/// 8-bit cipher feedback: each byte is hidden by the first byte of the enciphered register,
/// which then takes the hidden byte in at its end.
fn decipher(cipher: &aes::Aes192, mut register: [u8; 16], sealed: &[u8]) -> Vec<u8> {
    sealed
        .iter()
        .map(|&byte| {
            let mut pad = register;
            encrypt(cipher, &mut pad);
            register = after(register, &[byte]);
            byte ^ pad[0]
        })
        .collect()
}

/// The register once `sealed` went through it: its last 16 bytes.
fn after(register: [u8; 16], sealed: &[u8]) -> [u8; 16] {
    let mut next = register;
    for &byte in &sealed[sealed.len().saturating_sub(16)..] {
        next.rotate_left(1);
        next[15] = byte;
    }
    next
}

#[cfg(test)]
pub mod tests {
    use super::*;

    // Three links, sealed by OpenSSL (not by this module): as one stream, and each line from
    // the start.
    pub const STREAM: &str = "696D6C56663748616451373068367347767A4543306342616D71484B49744A496A6F2B7456444644 \
         596F787445596339474A453858413D3D0D0A5A4765497374774B4E62374259726A2F6A50756A3741 \
         503246685035384141443369766F337457486A5750785865365771445856586A4D44555339556C62 \
         6668506E58560D0A44495842336777756438455365613548694F38644C71314E4D6A513769553767 \
         65554C5967774D5A7133594D41775679315A453068673D3D0D0A";
    const LINES: &str = "696D6C56663748616451373068367347767A4543306342616D71484B49744A496A6F2B7456444644 \
         596F787445596339474A453858413D3D0D0A696D6C5666374861645137307A6C466C56754C6F6643 \
         5A6A6F2F4253784F6532384271787A694B787951636C494E4F43397A4778756C717A4E2F736A3155 \
         2F547145636D0D0A696D6C56663748616451373068367347767A4543306342616D71484B49744A49 \
         6A6F2B7456444644596F78744559632F432B474B71673D3D0D0A";
    pub const LINKS: [&str; 3] = [
        "https://files.example.org/part1.rar",
        "http://files.example.org/dir/part2.rar?x=1&y=2",
        "https://files.example.org/part3.rar",
    ];

    #[test]
    fn an_rsdf_file_opens_to_its_links_either_way_it_was_written() {
        for file in [STREAM, LINES] {
            let (links, unread) = open_rsdf(file.as_bytes());
            assert_eq!(
                (links.as_slice(), unread),
                (&LINKS.map(String::from)[..], 0)
            );
        }
        // Lower case, and broken into lines by a mail program.
        let folded: Vec<String> = STREAM
            .to_ascii_lowercase()
            .as_bytes()
            .chunks(76)
            .map(|c| String::from_utf8_lossy(c).into_owned())
            .collect();
        assert_eq!(open_rsdf(folded.join("\r\n").as_bytes()).0, LINKS);
    }

    /// A damaged line is counted, and the lines after it still open.
    #[test]
    fn a_damaged_line_is_counted_and_the_others_open() {
        let mut bytes = unhex(LINES.as_bytes()).unwrap();
        bytes[2] = b'?';
        let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
        let (links, unread) = open_rsdf(hex.as_bytes());
        assert_eq!(links, LINKS[1..]);
        assert_eq!(unread, 1);
    }

    #[test]
    fn what_is_no_rsdf_gives_nothing() {
        for file in [
            &b""[..],
            b"abc",
            b"https://files.example.org/a.zip",
            b"\xff\x00",
        ] {
            assert_eq!(open_rsdf(file), (Vec::new(), 0));
        }
        // Hexadecimal, but nothing sealed inside.
        assert_eq!(open_rsdf(b"41414141"), (Vec::new(), 1));
    }

    #[test]
    fn kinds_go_by_the_extension() {
        assert_eq!(kind(Path::new("a/Links.RSDF")), Some(Kind::Rsdf));
        assert_eq!(kind(Path::new("a.dlc")), Some(Kind::Closed));
        assert_eq!(kind(Path::new("a.CCF")), Some(Kind::Closed));
        assert_eq!(kind(Path::new("a.txt")), None);
        assert_eq!(kind(Path::new("rsdf")), None);
    }

    /// Whatever a file holds, reading it ends without a panic: each cut of a good file, and
    /// every byte of it changed.
    #[test]
    fn a_cut_or_changed_file_is_read_without_a_panic() {
        let whole = unhex(STREAM.as_bytes()).unwrap();
        let hex = |bytes: &[u8]| -> String { bytes.iter().map(|b| format!("{b:02x}")).collect() };
        for at in 0..whole.len() {
            let (links, _) = open_rsdf(hex(&whole[..at]).as_bytes());
            assert!(links.len() <= LINKS.len());
            open_rsdf(&STREAM.as_bytes()[..at]);
            let mut changed = whole.clone();
            changed[at] ^= 0x55;
            open_rsdf(hex(&changed).as_bytes());
        }
    }
}
