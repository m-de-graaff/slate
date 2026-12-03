//! Pure: DNS questions and answers in the form sent over HTTPS (RFC 1035 messages, RFC 8484).

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

pub const TYPE_A: u16 = 1;
pub const TYPE_AAAA: u16 = 28;

#[derive(Debug, PartialEq)]
pub enum DnsError {
    /// Not a name that can be asked about.
    BadName,
    /// Not a well-formed DNS response.
    Malformed,
    /// The server answered with this error code.
    Failed(u8),
}

/// The addresses in an answer and how long they may be kept, in seconds. No addresses means
/// the name has none of the kind asked for, or does not exist.
#[derive(Debug, PartialEq)]
pub struct Answer {
    pub addrs: Vec<IpAddr>,
    pub ttl: u32,
}

/// A question for the addresses of `name`.
pub fn query(name: &str, qtype: u16) -> Result<Vec<u8>, DnsError> {
    let name = name.trim_end_matches('.');
    if name.is_empty() || name.len() > 253 {
        return Err(DnsError::BadName);
    }
    // Header: id 0 (as RFC 8484 asks), recursion desired, one question.
    let mut message = vec![0, 0, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0];
    for label in name.split('.') {
        let plain = label.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
        if label.is_empty() || label.len() > 63 || !plain {
            return Err(DnsError::BadName);
        }
        message.push(label.len() as u8);
        message.extend_from_slice(label.as_bytes());
    }
    message.push(0);
    message.extend_from_slice(&qtype.to_be_bytes());
    message.extend_from_slice(&[0, 1]);
    Ok(message)
}

fn number(message: &[u8], at: usize) -> Result<u16, DnsError> {
    match message.get(at..at + 2) {
        Some(bytes) => Ok(u16::from_be_bytes([bytes[0], bytes[1]])),
        None => Err(DnsError::Malformed),
    }
}

/// The position after the name that starts at `at`. Names are skipped, never followed, so a
/// hostile answer cannot send this in circles.
fn skip_name(message: &[u8], mut at: usize) -> Result<usize, DnsError> {
    loop {
        let length = *message.get(at).ok_or(DnsError::Malformed)? as usize;
        if length & 0xC0 == 0xC0 {
            return Ok(at + 2);
        }
        if length == 0 {
            return Ok(at + 1);
        }
        if length > 63 {
            return Err(DnsError::Malformed);
        }
        at += 1 + length;
    }
}

/// Reads the addresses out of a response. Records of other kinds (aliases) are skipped.
pub fn parse(message: &[u8]) -> Result<Answer, DnsError> {
    if message.len() < 12 || message[2] & 0x80 == 0 {
        return Err(DnsError::Malformed);
    }
    match message[3] & 0x0F {
        0 => {}
        // "No such name" is an answer, not a failure.
        3 => return Ok(Answer { addrs: Vec::new(), ttl: 0 }),
        code => return Err(DnsError::Failed(code)),
    }
    let (questions, answers) = (number(message, 4)?, number(message, 6)?);
    let mut at = 12;
    for _ in 0..questions {
        at = skip_name(message, at)? + 4;
    }
    let mut addrs = Vec::new();
    let mut ttl = u32::MAX;
    for _ in 0..answers {
        at = skip_name(message, at)?;
        let kind = number(message, at)?;
        let seconds = ((number(message, at + 4)? as u32) << 16) | number(message, at + 6)? as u32;
        let length = number(message, at + 8)? as usize;
        let data = message.get(at + 10..at + 10 + length).ok_or(DnsError::Malformed)?;
        let addr = match (kind, length) {
            (TYPE_A, 4) => Some(IpAddr::V4(Ipv4Addr::new(data[0], data[1], data[2], data[3]))),
            (TYPE_AAAA, 16) => {
                let mut bytes = [0u8; 16];
                bytes.copy_from_slice(data);
                Some(IpAddr::V6(Ipv6Addr::from(bytes)))
            }
            _ => None,
        };
        if let Some(addr) = addr {
            addrs.push(addr);
            ttl = ttl.min(seconds);
        }
        at += 10 + length;
    }
    if addrs.is_empty() {
        ttl = 0;
    }
    Ok(Answer { addrs, ttl })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What Cloudflare answered for `example.com` on 2026-12-03.
    const REAL: [u8; 61] = [
        0, 0, 129, 128, 0, 1, 0, 2, 0, 0, 0, 0, 7, 101, 120, 97, 109, 112, 108, 101, 3, 99, 111,
        109, 0, 0, 1, 0, 1, 192, 12, 0, 1, 0, 1, 0, 0, 0, 151, 0, 4, 172, 66, 147, 243, 192, 12,
        0, 1, 0, 1, 0, 0, 0, 151, 0, 4, 104, 20, 23, 154,
    ];

    fn record(kind: u16, ttl: u32, data: &[u8]) -> Vec<u8> {
        let mut record = vec![0xC0, 12];
        record.extend_from_slice(&kind.to_be_bytes());
        record.extend_from_slice(&[0, 1]);
        record.extend_from_slice(&ttl.to_be_bytes());
        record.extend_from_slice(&(data.len() as u16).to_be_bytes());
        record.extend_from_slice(data);
        record
    }

    #[test]
    fn a_question_is_built_as_the_wire_format_asks() {
        // The question is the first 29 bytes of the real answer, with the answer's flags and
        // counts replaced by a question's.
        let mut expected = REAL[..29].to_vec();
        expected[2..8].copy_from_slice(&[1, 0, 0, 1, 0, 0]);
        assert_eq!(query("example.com", TYPE_A).unwrap(), expected);
        assert_eq!(query("example.com.", TYPE_A).unwrap(), expected);
        let v6 = query("example.com", TYPE_AAAA).unwrap();
        assert_eq!(&v6[v6.len() - 4..], &[0, 28, 0, 1]);
    }

    #[test]
    fn names_that_cannot_be_asked_about_are_refused() {
        for name in ["", ".", "a..b", "has space.example", "bad/char.example", &"a".repeat(64), &"a.".repeat(130)] {
            assert_eq!(query(name, TYPE_A), Err(DnsError::BadName), "{name:?}");
        }
        assert!(query("_dmarc.xn--bcher-kva.example", TYPE_A).is_ok());
    }

    #[test]
    fn a_real_answer_gives_its_addresses_and_lifetime() {
        let answer = parse(&REAL).unwrap();
        let expected: Vec<IpAddr> = vec!["172.66.147.243".parse().unwrap(), "104.20.23.154".parse().unwrap()];
        assert_eq!(answer, Answer { addrs: expected, ttl: 151 });
    }

    #[test]
    fn a_cut_off_answer_is_malformed() {
        for cut in 0..REAL.len() {
            assert_eq!(parse(&REAL[..cut]), Err(DnsError::Malformed), "cut at {cut}");
        }
    }

    #[test]
    fn an_alias_is_skipped_and_ipv6_is_read() {
        let mut message = REAL[..29].to_vec();
        let v6: Ipv6Addr = "2606:4700::1111".parse().unwrap();
        // An alias with a long lifetime, then the address with a short one.
        message.extend(record(5, 9000, &[0xC0, 12]));
        message.extend(record(TYPE_AAAA, 60, &v6.octets()));
        // A record that claims to be an address but has the wrong size is ignored.
        message.extend(record(TYPE_A, 5, &[1, 2, 3]));
        message[7] = 3;
        assert_eq!(parse(&message).unwrap(), Answer { addrs: vec![IpAddr::V6(v6)], ttl: 60 });
    }

    #[test]
    fn errors_and_missing_names_are_told_apart() {
        let mut missing = REAL[..29].to_vec();
        missing[3] = 0x83;
        missing[7] = 0;
        assert_eq!(parse(&missing).unwrap(), Answer { addrs: Vec::new(), ttl: 0 });
        let mut failed = missing.clone();
        failed[3] = 0x82;
        assert_eq!(parse(&failed), Err(DnsError::Failed(2)));
        // A question is not an answer.
        assert_eq!(parse(&query("example.com", TYPE_A).unwrap()), Err(DnsError::Malformed));
        // An answer with no records at all.
        let mut empty = REAL[..29].to_vec();
        empty[7] = 0;
        assert_eq!(parse(&empty).unwrap(), Answer { addrs: Vec::new(), ttl: 0 });
    }
}
