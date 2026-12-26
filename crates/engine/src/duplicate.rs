//! Reads the mirrors a server announces in `Link` headers (RFC 8288, RFC 6249). Only the addresses
//! are checked here. DNS and content are checked by the download.

use reqwest::header::{HeaderMap, LINK};
use url::{Host, Url};

const MAX_FIELDS: usize = 16;
/// A longer field is skipped whole, since a cut one could parse as a valid link.
const MAX_FIELD_LEN: usize = 8 * 1024;
const MAX_TOTAL_LEN: usize = 32 * 1024;
const MAX_LINKS: usize = 64;
const MAX_CANDIDATES: usize = 4;
/// The lowest priority in RFC 6249, also used when `pri` is missing.
const MAX_PRI: u32 = 999_999;

const OWS: &[char] = &[' ', '\t'];

const MAX_SAID: usize = 4;
const MAX_HOST_SAID: usize = 100;
const MAX_HOST_LEN: usize = 253;

#[derive(Debug, Default)]
pub struct Survey {
    pub candidates: Vec<Url>,
    rejected: Vec<(String, &'static str)>,
    more: usize,
}

impl Survey {
    fn reject(&mut self, host: String, why: &'static str) {
        if self.rejected.len() < MAX_SAID {
            self.rejected.push((host, why));
        } else {
            self.more += 1;
        }
    }

    pub fn said(&self) -> Option<String> {
        if self.candidates.is_empty() && self.rejected.is_empty() {
            return None;
        }
        let hosts: Vec<String> = self.candidates.iter().map(host_said).collect();
        let mut line = match hosts.is_empty() {
            true => "Announced mirrors found: none usable".to_owned(),
            false => format!("Announced mirrors found: {}", hosts.join(", ")),
        };
        if !self.rejected.is_empty() {
            let each: Vec<String> = self
                .rejected
                .iter()
                .map(|(host, why)| format!("{host} ({why})"))
                .collect();
            line.push_str(&format!("; rejected: {}", each.join(", ")));
            if self.more > 0 {
                line.push_str(&format!(" and {} more", self.more));
            }
        }
        Some(line)
    }
}

pub fn host_said(url: &Url) -> String {
    let host = url.host_str().unwrap_or("?");
    match host.char_indices().nth(MAX_HOST_SAID) {
        Some((cut, _)) => format!("{}...", &host[..cut]),
        None => host.to_owned(),
    }
}

/// At most `MAX_CANDIDATES` mirrors, one per host, best `pri` first.
pub fn candidates(base: &Url, headers: &HeaderMap) -> Vec<Url> {
    survey(base, headers).candidates
}

pub fn survey(base: &Url, headers: &HeaderMap) -> Survey {
    let mut out = Survey::default();
    let mut found: Vec<(u32, Url)> = Vec::new();
    let mut total = 0;
    let mut links = 0;
    'fields: for value in headers.get_all(LINK).iter().take(MAX_FIELDS) {
        if value.len() > MAX_FIELD_LEN {
            continue;
        }
        total += value.len();
        if total > MAX_TOTAL_LEN {
            break;
        }
        let Ok(field) = value.to_str() else { continue };
        for link in split_links(field) {
            if link.trim_matches(OWS).is_empty() {
                continue;
            }
            links += 1;
            if links > MAX_LINKS {
                break 'fields;
            }
            if let Some((pri, target)) = parse_link(link) {
                match accept(base, target) {
                    Ok(url) => found.push((pri, url)),
                    Err((host, why)) => out.reject(host, why),
                }
            }
        }
    }
    // Stable, so equal priorities keep header order.
    found.sort_by_key(|(pri, _)| *pri);
    for (_, url) in found {
        if out.candidates.iter().any(|u| host_key(u) == host_key(&url)) {
            out.reject(host_said(&url), "named twice");
        } else if out.candidates.len() == MAX_CANDIDATES {
            out.reject(host_said(&url), "enough others");
        } else {
            out.candidates.push(url);
        }
    }
    out
}

/// Splits at commas outside `<...>` and quotes.
fn split_links(field: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let (mut start, mut angle, mut quote, mut escape) = (0, false, false, false);
    for (i, b) in field.bytes().enumerate() {
        if quote {
            if escape {
                escape = false;
            } else if b == b'\\' {
                escape = true;
            } else if b == b'"' {
                quote = false;
            }
        } else if angle {
            angle = b != b'>';
        } else {
            match b {
                b'<' => angle = true,
                b'"' => quote = true,
                b',' => {
                    parts.push(&field[start..i]);
                    start = i + 1;
                }
                _ => {}
            }
        }
    }
    parts.push(&field[start..]);
    parts
}

/// Only the first `rel` counts (RFC 8288).
fn parse_link(link: &str) -> Option<(u32, &str)> {
    let rest = link.trim_start_matches(OWS).strip_prefix('<')?;
    let end = rest.find('>')?;
    let target = &rest[..end];
    let mut rest = &rest[end + 1..];
    let mut rel: Option<bool> = None;
    let mut pri: Option<u32> = None;
    loop {
        rest = rest.trim_start_matches(OWS);
        if rest.is_empty() {
            break;
        }
        rest = rest.strip_prefix(';')?.trim_start_matches(OWS);
        let name_len = token_len(rest);
        if name_len == 0 {
            return None;
        }
        let name = &rest[..name_len];
        rest = rest[name_len..].trim_start_matches(OWS);
        let mut value = None;
        if let Some(after) = rest.strip_prefix('=') {
            let (v, after) = param_value(after.trim_start_matches(OWS))?;
            value = Some(v);
            rest = after;
        }
        if name.eq_ignore_ascii_case("anchor") {
            return None;
        }
        if name.eq_ignore_ascii_case("rel") && rel.is_none() {
            rel = Some(value.as_deref().is_some_and(|v| {
                v.split_ascii_whitespace()
                    .any(|t| t.eq_ignore_ascii_case("duplicate"))
            }));
        } else if name.eq_ignore_ascii_case("pri") && pri.is_none() {
            pri = Some(parse_pri(value.as_deref()?)?);
        }
    }
    (rel == Some(true)).then_some((pri.unwrap_or(MAX_PRI), target))
}

fn param_value(s: &str) -> Option<(String, &str)> {
    let Some(body) = s.strip_prefix('"') else {
        let len = token_len(s);
        return (len > 0).then(|| (s[..len].to_owned(), &s[len..]));
    };
    let mut out = String::new();
    let mut chars = body.char_indices();
    while let Some((i, c)) = chars.next() {
        match c {
            '"' => return Some((out, &body[i + 1..])),
            '\\' => out.push(chars.next()?.1),
            _ => out.push(c),
        }
    }
    None
}

fn token_len(s: &str) -> usize {
    s.bytes()
        .take_while(|&b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
        .count()
}

fn parse_pri(v: &str) -> Option<u32> {
    if v.is_empty() || v.len() > 6 || !v.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let n: u32 = v.parse().ok()?;
    (1..=MAX_PRI).contains(&n).then_some(n)
}

fn accept(base: &Url, target: &str) -> Result<Url, (String, &'static str)> {
    let unreadable = || ("?".to_owned(), "not a valid address");
    // `Url::join` would quietly repair these.
    if target.bytes().any(|b| {
        b.is_ascii_whitespace() || b.is_ascii_control() || matches!(b, b'\\' | b'"' | b'<')
    }) {
        return Err(unreadable());
    }
    let url = base.join(target).map_err(|_| unreadable())?;
    let name = host_key(&url);
    let why = if url.scheme() != "https" {
        "not HTTPS"
    } else if !url.username().is_empty() || url.password().is_some() {
        "a login in its address"
    } else if url.port().is_some() {
        // The url crate drops a default port, so `:443` still passes.
        "not on the usual port"
    } else if !matches!(url.host(), Some(Host::Domain(_))) {
        "no host name"
    } else if name.len() > MAX_HOST_LEN {
        "its name is too long"
    } else if crate::dns::local_name(name) {
        "a local name"
    } else if name == host_key(base) {
        "the download's own server"
    } else {
        return Ok(url);
    };
    Err((host_said(&url), why))
}

/// `a.test.` and `a.test` are the same host.
pub fn host_key(url: &Url) -> &str {
    url.host_str().unwrap_or("").trim_end_matches('.')
}

/// Stricter than `verify`: only an unambiguous SHA256 or SHA512 counts.
pub fn digest(headers: &HeaderMap) -> Option<crate::verify::Hash> {
    use crate::verify::{Algo, Hash, Origin};
    use base64::Engine as _;

    let (mut sha256, mut sha512) = (None, None);
    for name in ["repr-digest", "digest"] {
        for field in headers.get_all(name) {
            for part in field.to_str().ok()?.split(',') {
                let (key, raw) = part.trim().split_once('=')?;
                let (algo, len, slot) = match key.trim().to_ascii_lowercase().as_str() {
                    "sha-256" => (Algo::Sha256, 32, &mut sha256),
                    "sha-512" => (Algo::Sha512, 64, &mut sha512),
                    _ => continue,
                };
                let raw = raw.trim();
                let raw = if name == "repr-digest" {
                    raw.strip_prefix(':')?.strip_suffix(':')?
                } else {
                    raw
                };
                if raw.len() > 88 {
                    return None;
                }
                let value = base64::engine::general_purpose::STANDARD.decode(raw).ok()?;
                let hash = Hash {
                    algo,
                    value,
                    origin: Origin::Server,
                };
                if hash.value.len() != len || slot.as_ref().is_some_and(|prev| *prev != hash) {
                    return None;
                }
                *slot = Some(hash);
            }
        }
    }
    sha512.or(sha256)
}

#[cfg(test)]
mod tests {
    use super::*;
    use reqwest::header::HeaderValue;

    const BASE: &str = "https://origin.test/dir/file.bin";

    fn fields(raw: &str) -> HeaderMap {
        let mut lines: Vec<String> = Vec::new();
        for line in raw.lines().map(str::trim_end).filter(|l| !l.is_empty()) {
            match lines.last_mut() {
                Some(last) if line.starts_with(char::is_whitespace) => {
                    last.push(' ');
                    last.push_str(line.trim_start());
                }
                _ => lines.push(line.trim_start().to_string()),
            }
        }
        let mut h = HeaderMap::new();
        for line in lines {
            let (name, value) = line.split_once(':').unwrap();
            h.append(
                reqwest::header::HeaderName::from_bytes(name.trim().as_bytes()).unwrap(),
                value.trim().parse().unwrap(),
            );
        }
        h
    }

    // Captured from download.documentfoundation.org on 23 December 2026.
    const MIRRORBRAIN: &str = "\
Link: <http://download.documentfoundation.org/libreoffice/stable/26.8.4/mac/aarch64/LibreOffice_26.8.4_MacOS_aarch64.dmg.meta4>; rel=describedby; type=\"application/metalink4+xml\"
Link: <http://download.documentfoundation.org/libreoffice/stable/26.8.4/mac/aarch64/LibreOffice_26.8.4_MacOS_aarch64.dmg.asc>; rel=describedby; type=\"application/pgp-signature\"
Link: <http://download.documentfoundation.org/libreoffice/stable/26.8.4/mac/aarch64/LibreOffice_26.8.4_MacOS_aarch64.dmg.torrent>; rel=describedby; type=\"application/x-bittorrent\"
Link: <https://ftp.halifax.rwth-aachen.de/tdf/libreoffice/stable/26.8.4/mac/aarch64/LibreOffice_26.8.4_MacOS_aarch64.dmg>; rel=duplicate; pri=1; geo=de
Link: <https://ftp.gwdg.de/pub/tdf/libreoffice/stable/26.8.4/mac/aarch64/LibreOffice_26.8.4_MacOS_aarch64.dmg>; rel=duplicate; pri=2; geo=de
Link: <https://tdf.mirror.liquidtelecom.com/libreoffice/stable/26.8.4/mac/aarch64/LibreOffice_26.8.4_MacOS_aarch64.dmg>; rel=duplicate; pri=3; geo=ke
Link: <https://mirror.xcobean.co.ke/tdf/libreoffice/stable/26.8.4/mac/aarch64/LibreOffice_26.8.4_MacOS_aarch64.dmg>; rel=duplicate; pri=4; geo=ke
Link: <https://mirror.aptus.co.tz/pub/tdf/libreoffice/stable/26.8.4/mac/aarch64/LibreOffice_26.8.4_MacOS_aarch64.dmg>; rel=duplicate; pri=5; geo=tz
Digest: MD5=9bmDdsnRqeZ2aGzcLwbwBQ==
Digest: SHA=ay5YJpi2WFXGbioYg0hKRxRulDM=
Digest: SHA-256=8Sun/WcEo8GLDbV67M22suf13TJCJkUIZqwsXOrwxa4=
";

    #[test]
    fn a_mirrorbrain_answer_names_its_https_mirrors_and_its_sha256() {
        let base = Url::parse("https://download.documentfoundation.org/libreoffice/stable/26.8.4/mac/aarch64/LibreOffice_26.8.4_MacOS_aarch64.dmg").unwrap();
        let h = fields(MIRRORBRAIN);
        let hosts: Vec<_> = candidates(&base, &h)
            .iter()
            .map(|u| u.host_str().unwrap().to_string())
            .collect();
        assert_eq!(
            hosts,
            [
                "ftp.halifax.rwth-aachen.de",
                "ftp.gwdg.de",
                "tdf.mirror.liquidtelecom.com",
                "mirror.xcobean.co.ke"
            ]
        );
        let hash = digest(&h).unwrap();
        assert_eq!(hash.algo, crate::verify::Algo::Sha256);
        assert_eq!(
            hex::encode(&hash.value),
            "f12ba7fd6704a3c18b0db57aeccdb6b2e7f5dd324226450866ac2c5ceaf0c5ae"
        );
    }

    #[test]
    fn the_rfc_6249_examples_parse_and_their_digest_is_not_a_sha256() {
        // RFC 6249, section 3.
        let example = "\
Link: <http://www2.example.com/example.ext>; rel=duplicate;
   pri=1; pref
Link: <ftp://ftp.example.com/example.ext>; rel=duplicate;
   pri=2; geo=gb; depth=1
";
        let base = Url::parse("https://example.com/example.ext").unwrap();
        assert!(
            candidates(&base, &fields(example)).is_empty(),
            "no HTTPS copy"
        );
        let https = fields(&example.replace("http://www2", "https://www2"));
        assert_eq!(
            candidates(&base, &https),
            [Url::parse("https://www2.example.com/example.ext").unwrap()]
        );
        // The RFC's example encodes the hex text of the hash. Real servers encode the hash itself.
        let digest_example = "\
Digest: SHA-256=MWVkMWQxYTRiMzk5MDQ0MzI3NGU5NDEyZTk5OWY1ZGFmNzgyZTJlO
   DYzYjRjYzFhOTlmNTQwYzI2M2QwM2U2MQ==
";
        let folded = fields(digest_example);
        let joined = folded["digest"].to_str().unwrap().replace(' ', "");
        let mut h = HeaderMap::new();
        h.insert("digest", joined.parse().unwrap());
        assert!(digest(&h).is_none());
    }

    #[test]
    fn strong_digest_must_be_unambiguous_and_cover_the_representation() {
        use base64::{Engine as _, engine::general_purpose::STANDARD};
        let sha256 = STANDARD.encode([1; 32]);
        let sha512 = STANDARD.encode([2; 64]);
        let mut h = HeaderMap::new();
        h.insert(
            "content-digest",
            format!("sha-256=:{sha256}:").parse().unwrap(),
        );
        h.insert("digest", "MD5=AAAAAAAAAAAAAAAAAAAAAA==".parse().unwrap());
        assert!(digest(&h).is_none());
        h.append("digest", format!("SHA-256={sha256}").parse().unwrap());
        assert_eq!(digest(&h).unwrap().value, [1; 32]);
        h.insert(
            "repr-digest",
            format!("sha-512=:{sha512}:, sha-256=:{sha256}:")
                .parse()
                .unwrap(),
        );
        assert_eq!(digest(&h).unwrap().value, [2; 64]);
        h.append(
            "digest",
            format!("SHA-256={}", STANDARD.encode([3; 32]))
                .parse()
                .unwrap(),
        );
        assert!(digest(&h).is_none());
    }

    #[test]
    fn malformed_digest_disables_discovery() {
        for value in [
            "sha-256=:AQID:",
            "sha-512=broken",
            "sha-256=:!:",
            "sha-256=::",
        ] {
            let mut h = HeaderMap::new();
            h.insert("repr-digest", value.parse().unwrap());
            assert!(digest(&h).is_none());
        }
    }

    fn run(fields: &[&str]) -> Vec<String> {
        let mut headers = HeaderMap::new();
        for f in fields {
            headers.append(LINK, HeaderValue::from_str(f).unwrap());
        }
        candidates(&Url::parse(BASE).unwrap(), &headers)
            .iter()
            .map(Url::to_string)
            .collect()
    }

    fn padding(len: usize) -> String {
        let head = "<https://pad.test/>; rel=alternate; title=\"";
        let f = format!("{head}{}\"", "x".repeat(len - head.len() - 1));
        assert_eq!(f.len(), len);
        f
    }

    #[test]
    fn ordered_by_pri_lower_first() {
        let got = run(&["<https://c.test/f>; rel=duplicate; pri=3, \
             <https://a.test/f>; rel=duplicate; pri=1, \
             <https://b.test/f>; rel=duplicate; pri=2"]);
        assert_eq!(
            got,
            ["https://a.test/f", "https://b.test/f", "https://c.test/f"]
        );
    }

    #[test]
    fn without_pri_sorts_last_and_ties_keep_header_order() {
        let got = run(&["<https://none.test/f>; rel=duplicate, \
             <https://five1.test/f>; rel=duplicate; pri=5, \
             <https://five2.test/f>; rel=duplicate; pri=5"]);
        assert_eq!(
            got,
            [
                "https://five1.test/f",
                "https://five2.test/f",
                "https://none.test/f"
            ]
        );
    }

    #[test]
    fn every_link_field_is_read() {
        let got = run(&[
            "<https://a.test/f>; rel=duplicate; pri=2",
            "<https://b.test/f>; rel=duplicate; pri=1",
        ]);
        assert_eq!(got, ["https://b.test/f", "https://a.test/f"]);
    }

    #[test]
    fn commas_inside_brackets_and_quoted_strings_do_not_split() {
        let got = run(&[
            r#"<https://a.test/x,y>; rel=duplicate; title="one, \"two\", three", <https://b.test/f>; rel="duplicate""#,
        ]);
        assert_eq!(got, ["https://a.test/x,y", "https://b.test/f"]);
    }

    #[test]
    fn an_escaped_quote_does_not_end_the_string() {
        let got = run(&[
            r#"<https://a.test/f>; rel=alternate; title="a\", <https://evil.test/f>; rel=duplicate""#,
        ]);
        assert!(got.is_empty(), "{got:?}");
        assert_eq!(
            run(&[r#"<https://a.test/f>; rel="dup\licate""#]),
            ["https://a.test/f"]
        );
    }

    #[test]
    fn rel_tokens_and_names_are_case_insensitive_among_several() {
        let got = run(
            &["<https://a.test/f>; rel=\"describedby DUPLICATE\"; pri=1, \
             <https://b.test/f>\t;\tREL=Duplicate;PRI=2"],
        );
        assert_eq!(got, ["https://a.test/f", "https://b.test/f"]);
    }

    #[test]
    fn other_relations_and_a_repeated_rel_are_not_mirrors() {
        let got = run(&["<https://a.test/f>; rel=alternate, \
             <https://b.test/f>; rel=duplicates, \
             <https://c.test/f>, \
             <https://d.test/f>; rel, \
             <https://e.test/f>; rel=alternate; rel=duplicate"]);
        assert!(got.is_empty(), "{got:?}");
    }

    #[test]
    fn a_link_with_anchor_is_ignored() {
        let got = run(&[
            "<https://a.test/f>; rel=duplicate; anchor=\"https://origin.test/dir/file.bin\", \
             <https://b.test/f>; ANCHOR=\"#x\"; rel=duplicate, \
             <https://c.test/f>; rel=duplicate",
        ]);
        assert_eq!(got, ["https://c.test/f"]);
    }

    #[test]
    fn pri_outside_its_range_or_not_a_number_drops_the_link() {
        for pri in [
            "0", "1000000", "0000001", "-1", "+1", "1.5", "abc", "\"\"", "1e3",
        ] {
            let field = format!("<https://a.test/f>; rel=duplicate; pri={pri}");
            assert!(run(&[&field]).is_empty(), "pri={pri}");
        }
        for pri in ["1", "999999", "\"7\"", "007"] {
            let field = format!("<https://a.test/f>; rel=duplicate; pri={pri}");
            assert_eq!(run(&[&field]), ["https://a.test/f"], "pri={pri}");
        }
    }

    #[test]
    fn malformed_links_are_skipped_and_the_rest_of_the_field_kept() {
        let got = run(&["https://a.test/f; rel=duplicate, \
             <https://b.test/f; rel=duplicate, \
             <https://c.test/f> rel=duplicate, \
             <https://d.test/f>; rel=duplicate garbage, \
             <https://e.test/f>; ; rel=duplicate, \
             <https://f.test/f>; rel=, \
             <https://g.test/f>; rel=duplicate;, \
             <https://h.test/f>; =duplicate, \
             <https://ok.test/f>; rel=duplicate"]);
        assert_eq!(got, ["https://ok.test/f"]);
    }

    #[test]
    fn an_unterminated_quote_ends_its_field_but_not_the_next() {
        let got = run(&[
            "<https://a.test/f>; rel=\"duplicate, <https://b.test/f>; rel=duplicate",
            "<https://c.test/f>; rel=duplicate",
        ]);
        assert_eq!(got, ["https://c.test/f"]);
    }

    #[test]
    fn only_https_named_hosts_on_the_default_port_other_than_the_base() {
        let got = run(&["<http://a.test/f>; rel=duplicate, \
             <ftp://b.test/f>; rel=duplicate, \
             <https://c.test:8443/f>; rel=duplicate, \
             <https://user@d.test/f>; rel=duplicate, \
             <https://user:pw@e.test/f>; rel=duplicate, \
             <https://192.0.2.1/f>; rel=duplicate, \
             <https://0x7f.1/f>; rel=duplicate, \
             <https://[2001:db8::1]/f>; rel=duplicate, \
             <https://printer/f>; rel=duplicate, \
             <https://printer.local/f>; rel=duplicate, \
             <https://test.home.arpa/f>; rel=duplicate, \
             <https://localhost/f>; rel=duplicate, \
             <https://LocalHost./f>; rel=duplicate, \
             <https://x.localhost/f>; rel=duplicate, \
             <https://origin.test/other.bin>; rel=duplicate, \
             <https://ORIGIN.test./f>; rel=duplicate, \
             <other.bin>; rel=duplicate, \
             <https://a b.test/f>; rel=duplicate, \
             <https://ok.test:443/f>; rel=duplicate"]);
        assert_eq!(got, ["https://ok.test/f"]);
    }

    #[test]
    fn a_subdomain_of_the_base_is_another_host() {
        assert_eq!(
            run(&["<https://cdn.origin.test/f>; rel=duplicate"]),
            ["https://cdn.origin.test/f"]
        );
    }

    #[test]
    fn references_resolve_against_the_base() {
        assert_eq!(run(&["<//m.test/f>; rel=duplicate"]), ["https://m.test/f"]);
    }

    #[test]
    fn one_per_host_the_best_pri_kept() {
        let got = run(&["<https://m.test/slow>; rel=duplicate; pri=5, \
             <https://n.test/f>; rel=duplicate; pri=3, \
             <https://M.test./fast>; rel=duplicate; pri=1"]);
        assert_eq!(got, ["https://m.test./fast", "https://n.test/f"]);
    }

    #[test]
    fn at_most_four() {
        let links: Vec<String> = (1..=6)
            .map(|i| format!("<https://m{i}.test/f>; rel=duplicate; pri={}", 7 - i))
            .collect();
        let got = run(&[&links.join(", ")]);
        assert_eq!(
            got,
            [
                "https://m6.test/f",
                "https://m5.test/f",
                "https://m4.test/f",
                "https://m3.test/f"
            ]
        );
    }

    #[test]
    fn an_oversized_field_is_skipped_whole() {
        let big = format!(
            "<https://big.test/f>; rel=duplicate, {}",
            padding(MAX_FIELD_LEN)
        );
        let got = run(&[&big, "<https://ok.test/f>; rel=duplicate"]);
        assert_eq!(got, ["https://ok.test/f"]);
        assert_eq!(
            run(&[
                &padding(MAX_FIELD_LEN),
                "<https://ok.test/f>; rel=duplicate"
            ]),
            ["https://ok.test/f"]
        );
    }

    #[test]
    fn links_past_the_link_bound_are_not_parsed() {
        let field = |n: usize| {
            let mut links = vec!["<https://pad.test/>; rel=alternate"; n];
            links.push("<https://late.test/f>; rel=duplicate");
            links.join(", ")
        };
        assert_eq!(run(&[&field(MAX_LINKS - 1)]), ["https://late.test/f"]);
        assert!(run(&[&field(MAX_LINKS)]).is_empty());
        assert_eq!(
            run(&[&format!(
                "{} <https://a.test/f>; rel=duplicate",
                ",".repeat(200)
            )]),
            ["https://a.test/f"]
        );
    }

    #[test]
    fn fields_past_the_byte_bound_are_not_parsed() {
        let pad = padding(MAX_FIELD_LEN);
        let late = "<https://late.test/f>; rel=duplicate";
        let n = MAX_TOTAL_LEN / MAX_FIELD_LEN;
        let mut fields = vec![pad.as_str(); n - 1];
        fields.push(late);
        assert_eq!(run(&fields), ["https://late.test/f"]);
        let mut fields = vec![pad.as_str(); n];
        fields.push(late);
        assert!(run(&fields).is_empty());
        let rest = padding(MAX_TOTAL_LEN - (n - 1) * MAX_FIELD_LEN - late.len());
        let mut fields = vec![pad.as_str(); n - 1];
        fields.push(&rest);
        fields.push(late);
        assert_eq!(run(&fields), ["https://late.test/f"]);
        let short = padding(MAX_FIELD_LEN - 1);
        let mut fields = vec![short.as_str(); n];
        fields.push(late);
        assert!(run(&fields).is_empty());
    }

    #[test]
    fn fields_past_the_field_bound_are_not_parsed() {
        let late = "<https://late.test/f>; rel=duplicate";
        let mut fields = vec!["<https://pad.test/>; rel=alternate"; MAX_FIELDS - 1];
        fields.push(late);
        assert_eq!(run(&fields), ["https://late.test/f"]);
        let mut fields = vec!["<https://pad.test/>; rel=alternate"; MAX_FIELDS];
        fields.push(late);
        assert!(run(&fields).is_empty());
    }

    #[test]
    fn a_field_that_is_not_ascii_is_skipped() {
        let mut headers = HeaderMap::new();
        headers.append(
            LINK,
            HeaderValue::from_bytes(b"<https://a.test/\xff>; rel=duplicate").unwrap(),
        );
        headers.append(
            LINK,
            HeaderValue::from_static("<https://b.test/f>; rel=duplicate"),
        );
        let got = candidates(&Url::parse(BASE).unwrap(), &headers);
        assert_eq!(got, [Url::parse("https://b.test/f").unwrap()]);
    }

    #[test]
    fn no_link_field_no_candidates() {
        assert!(run(&[]).is_empty());
    }

    fn said(field: &str) -> Option<String> {
        let mut headers = HeaderMap::new();
        headers.insert(LINK, field.parse().unwrap());
        survey(&Url::parse(BASE).unwrap(), &headers).said()
    }

    #[test]
    fn the_log_names_hosts_and_reasons_never_addresses() {
        assert_eq!(said("<https://a.test/f>; rel=preload"), None);
        let line = said(
            "<https://ok.test/private/f?token=hush>; rel=duplicate, \
             <http://plain.test/private/f?token=hush>; rel=duplicate, \
             <https://user:hush@login.test/private/f>; rel=duplicate",
        )
        .unwrap();
        assert_eq!(
            line,
            "Announced mirrors found: ok.test; rejected: plain.test (not HTTPS), \
             login.test (a login in its address)"
        );
    }

    #[test]
    fn the_log_line_is_bounded_whatever_the_header_says() {
        let long = vec!["a".repeat(60); 20].join(".");
        let links: Vec<String> = (0..12)
            .map(|n| format!("<http://m{n}.{long}.test/f>; rel=duplicate"))
            .collect();
        let mut headers = HeaderMap::new();
        for pair in links.chunks(2) {
            headers.append(LINK, pair.join(", ").parse().unwrap());
        }
        let line = survey(&Url::parse(BASE).unwrap(), &headers).said().unwrap();
        assert!(line.starts_with("Announced mirrors found: none usable; rejected: m0."));
        assert!(line.ends_with(" and 8 more"), "{line}");
        assert!(line.len() < 700, "{}", line.len());
        assert!(run(&[&format!("<https://{long}.test/f>; rel=duplicate")]).is_empty());
    }

    fn link_strategy() -> impl proptest::strategy::Strategy<Value = (String, bool)> {
        use proptest::prelude::*;
        let scheme = proptest::sample::select(vec!["https", "HTTPS", "http", "ftp"]);
        let user = proptest::sample::select(vec!["", "u:p@", "u@"]);
        let host = proptest::sample::select(vec![
            "origin.test",
            "a.origin.test",
            "m1.example",
            "m2.example",
            "M2.Example",
            "localhost",
            "x.localhost",
            "127.0.0.1",
            "[::1]",
            "203.0.113.9",
        ]);
        let port = proptest::sample::select(vec!["", ":443", ":8443"]);
        let rel = proptest::sample::select(vec![
            "rel=duplicate",
            "rel=DUPLICATE",
            "rel=\"describedby duplicate\"",
            "rel=describedby",
            "rel=alternate",
            "rel=duplicate; rel=describedby",
        ]);
        let pri = proptest::sample::select(vec![
            "",
            "; pri=1",
            "; pri=5",
            "; pri=999999",
            "; pri=1000000",
            "; pri=x",
        ]);
        let extra = proptest::sample::select(vec![
            "",
            "; geo=de",
            "; pref",
            "; depth=1",
            "; type=\"a,b\"",
        ]);
        (scheme, user, host, port, "[a-z/]{0,12}", rel, pri, extra).prop_map(
            |(scheme, user, host, port, path, rel, pri, extra)| {
                let field = format!("<{scheme}://{user}{host}{port}/{path}>; {rel}{pri}{extra}");
                (field, rel.contains("uplicate") || rel.contains("UPLICATE"))
            },
        )
    }

    fn check_candidates(found: &[Url]) -> Result<(), proptest::test_runner::TestCaseError> {
        use proptest::prop_assert;
        prop_assert!(found.len() <= MAX_CANDIDATES);
        let mut hosts = std::collections::BTreeSet::new();
        for url in found {
            prop_assert!(url.scheme() == "https", "{url}");
            prop_assert!(url.port().is_none(), "{url}");
            prop_assert!(
                url.username().is_empty() && url.password().is_none(),
                "{url}"
            );
            let Some(url::Host::Domain(name)) = url.host() else {
                return Err(proptest::test_runner::TestCaseError::fail(format!("{url}")));
            };
            prop_assert!(
                name != "origin.test" && name != "localhost" && !name.ends_with(".localhost")
            );
            prop_assert!(
                hosts.insert(host_key(url).to_string()),
                "two on one host: {found:?}"
            );
        }
        Ok(())
    }

    proptest::proptest! {
        #[test]
        fn generated_links_give_only_safe_distinct_https_copies(
            links in proptest::collection::vec(link_strategy(), 0..12),
            split in proptest::bool::ANY,
        ) {
            let base = Url::parse(BASE).unwrap();
            let mut one = HeaderMap::new();
            let mut several = HeaderMap::new();
            let joined = links.iter().map(|(f, _)| f.as_str()).collect::<Vec<_>>().join(", ");
            if !joined.is_empty() {
                one.insert(LINK, joined.parse().unwrap());
            }
            for (field, _) in &links {
                several.append(LINK, field.parse().unwrap());
            }
            let found = candidates(&base, if split { &several } else { &one });
            check_candidates(&found)?;
            proptest::prop_assert_eq!(&found, &candidates(&base, if split { &one } else { &several }));
            for url in &found {
                proptest::prop_assert!(links.iter().any(|(f, dup)| *dup
                    && Url::parse(&f[1..f.find('>').unwrap()]).is_ok_and(|u| &u == url)));
            }
        }

        #[test]
        fn any_printable_field_parses_without_panic_or_unsafe_copy(raw in "[ -~]{0,400}") {
            let mut h = HeaderMap::new();
            h.insert(LINK, raw.parse().unwrap());
            check_candidates(&candidates(&Url::parse(BASE).unwrap(), &h))?;
        }
    }
}
