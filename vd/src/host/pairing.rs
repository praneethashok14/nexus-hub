//! One-time pairing codes and requests waiting for the user.
//!
//! A code is 10 Crockford base32 characters (50 bits), lives 2 minutes, is used up by
//! the first correct try, and dies after 10 wrong tries. Each address gets 5 tries a
//! minute. A correct code only creates a *request*: nothing is trusted until the user
//! allows it in NEXUS Hub.

use std::collections::HashMap;
use std::net::IpAddr;
use std::time::{Duration, Instant};

pub const CODE_LIFETIME: Duration = Duration::from_secs(120);
pub const REQUEST_LIFETIME: Duration = Duration::from_secs(120);
const ALPHABET: &[u8] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
const MAX_FAILURES: u32 = 10;
const PER_IP_PER_MINUTE: usize = 5;

pub struct Code {
    pub code: String,
    pub expires: Instant,
    pub expires_ms: i64,
    failures: u32,
}

#[derive(Clone, Debug)]
pub struct Request {
    pub id: String,
    pub conn: u64,
    pub name: String,
    pub platform: String,
    pub form: String,
    pub address: IpAddr,
    pub check: String,
    pub caps: serde_json::Value,
    pub received_ms: i64,
    pub expires: Instant,
    pub expires_ms: i64,
}

#[derive(Debug, PartialEq)]
pub enum PairError {
    NoCode,
    Wrong,
    TooMany,
}

impl PairError {
    pub fn text(&self) -> &'static str {
        match self {
            PairError::NoCode => "There is no pairing code open on the computer. Press Add device in NEXUS Hub and try again.",
            PairError::Wrong => "That code is not right, or it has already been used or expired.",
            PairError::TooMany => "Too many tries. Wait a minute, then press Add device in NEXUS Hub again.",
        }
    }
}

#[derive(Default)]
pub struct Pairing {
    pub code: Option<Code>,
    pub requests: HashMap<String, Request>,
    attempts: HashMap<IpAddr, Vec<Instant>>,
    auth_failures: HashMap<IpAddr, Vec<Instant>>,
}

impl Pairing {
    pub fn start(&mut self) -> &Code {
        let mut raw = [0u8; 10];
        super::random_bytes(&mut raw);
        let code: String = raw.iter().map(|b| ALPHABET[(*b & 31) as usize] as char).collect();
        self.code = Some(Code {
            code,
            expires: Instant::now() + CODE_LIFETIME,
            expires_ms: super::now_ms() + CODE_LIFETIME.as_millis() as i64,
            failures: 0,
        });
        self.code.as_ref().unwrap()
    }

    pub fn cancel(&mut self) {
        self.code = None;
    }

    /// Drops an expired code and old rate-limit entries.
    pub fn expire_code(&mut self) {
        let now = Instant::now();
        if self.code.as_ref().is_some_and(|c| c.expires <= now) {
            self.code = None;
        }
        for map in [&mut self.attempts, &mut self.auth_failures] {
            map.retain(|_, v| {
                v.retain(|t| now.duration_since(*t) < Duration::from_secs(60));
                !v.is_empty()
            });
        }
    }

    /// Whether `ip` may try a device secret now (10 wrong secrets a minute per address).
    pub fn auth_allowed(&mut self, ip: IpAddr) -> bool {
        self.expire_code();
        self.auth_failures.get(&ip).map_or(0, |v| v.len()) < 10
    }

    pub fn auth_failed(&mut self, ip: IpAddr) {
        self.auth_failures.entry(ip).or_default().push(Instant::now());
    }

    /// Removes and returns requests nobody answered in time.
    pub fn expire_requests(&mut self) -> Vec<Request> {
        let now = Instant::now();
        let gone: Vec<String> = self.requests.values().filter(|r| r.expires <= now).map(|r| r.id.clone()).collect();
        gone.iter().filter_map(|id| self.requests.remove(id)).collect()
    }

    /// Checks a typed or scanned code from `ip`. On success the code is used up.
    pub fn redeem(&mut self, input: &str, ip: IpAddr) -> Result<(), PairError> {
        self.expire_code();
        let now = Instant::now();
        let tries = self.attempts.entry(ip).or_default();
        if tries.len() >= PER_IP_PER_MINUTE {
            return Err(PairError::TooMany);
        }
        tries.push(now);
        let Some(c) = self.code.as_mut() else { return Err(PairError::NoCode) };
        let given = normalize(input);
        if super::store::ct_eq(given.as_bytes(), c.code.as_bytes()) {
            self.code = None;
            self.attempts.remove(&ip);
            return Ok(());
        }
        c.failures += 1;
        if c.failures >= MAX_FAILURES {
            log::warn!("pairing code closed after {MAX_FAILURES} wrong tries");
            self.code = None;
        }
        Err(PairError::Wrong)
    }

    pub fn add_request(&mut self, mut r: Request) -> Request {
        let mut n = [0u8; 4];
        super::random_bytes(&mut n);
        r.check = format!("{:06}", u32::from_le_bytes(n) % 1_000_000);
        r.expires = Instant::now() + REQUEST_LIFETIME;
        r.expires_ms = super::now_ms() + REQUEST_LIFETIME.as_millis() as i64;
        self.requests.insert(r.id.clone(), r.clone());
        r
    }

    pub fn take_request(&mut self, id: &str) -> Option<Request> {
        self.requests.remove(id)
    }

    pub fn drop_conn(&mut self, conn: u64) -> Vec<String> {
        let ids: Vec<String> = self.requests.values().filter(|r| r.conn == conn).map(|r| r.id.clone()).collect();
        for id in &ids {
            self.requests.remove(id);
        }
        ids
    }
}

/// Upper case, no separators, and the Crockford look-alikes (O→0, I/L→1).
pub fn normalize(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| match c.to_ascii_uppercase() {
            'O' => '0',
            'I' | 'L' => '1',
            c => c,
        })
        .collect()
}

pub fn display_code(code: &str) -> String {
    if code.len() == 10 {
        format!("{}-{}", &code[..5], &code[5..])
    } else {
        code.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(n: u8) -> IpAddr {
        IpAddr::from([192, 168, 1, n])
    }

    #[test]
    fn code_is_single_use() {
        let mut p = Pairing::default();
        let code = p.start().code.clone();
        assert_eq!(code.len(), 10);
        assert!(code.bytes().all(|b| ALPHABET.contains(&b)));
        let typed = format!("{}-{}", code[..5].to_lowercase(), &code[5..]);
        assert_eq!(p.redeem(&typed, ip(2)), Ok(()));
        assert_eq!(p.redeem(&code, ip(3)), Err(PairError::NoCode));
    }

    #[test]
    fn wrong_codes_are_limited() {
        let mut p = Pairing::default();
        let code = p.start().code.clone();
        for _ in 0..5 {
            assert_eq!(p.redeem("WRONGWRONG", ip(9)), Err(PairError::Wrong));
        }
        // the 6th try from the same address within a minute is refused, even if right
        assert_eq!(p.redeem(&code, ip(9)), Err(PairError::TooMany));
        // 10 wrong tries in total close the code
        for n in 10..15 {
            let _ = p.redeem("WRONGWRONG", ip(n));
        }
        assert!(p.code.is_none());
        assert_eq!(p.redeem(&code, ip(20)), Err(PairError::NoCode));
    }

    #[test]
    fn look_alikes_are_forgiven() {
        assert_eq!(normalize("ab0-o1 il"), "AB00111");
        assert_eq!(display_code("ABCDEFGHJK"), "ABCDE-FGHJK");
    }

    #[test]
    fn requests_have_check_numbers_and_follow_connections() {
        let mut p = Pairing::default();
        let r = p.add_request(Request {
            id: "r1".into(),
            conn: 7,
            name: "Phone".into(),
            platform: "Android".into(),
            form: "phone".into(),
            address: ip(4),
            check: String::new(),
            caps: serde_json::Value::Null,
            received_ms: 0,
            expires: Instant::now(),
            expires_ms: 0,
        });
        assert_eq!(r.check.len(), 6);
        assert_eq!(p.drop_conn(7), vec!["r1".to_string()]);
        assert!(p.requests.is_empty());
    }
}
