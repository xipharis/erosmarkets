//! `HostLib`: URL and host rules for Layer 1 feeds and allow-lists. Codes match `BadFeed`:
//! 1 https, 2 host, 3 {id}, 4 urlParam.

use alloc::vec::Vec;

pub const OK: u8 = 0;
pub const NOT_HTTPS: u8 = 1;
pub const BAD_HOST: u8 = 2;
pub const BAD_ID: u8 = 3;
pub const BAD_URL_PARAM: u8 = 4;
pub const SCHEME: &[u8] = b"https://";
pub const ID: &[u8] = b"{id}";
const MAX_LABEL: usize = 63;
const MAX_URL_PARAM: usize = 128;

fn is_lower_alnum(c: u8) -> bool {
    c.is_ascii_lowercase() || c.is_ascii_digit()
}

/// Index of `needle` in `hay` at or after `from`.
pub fn index_of(hay: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    if needle.is_empty() || from > hay.len() {
        return None;
    }
    hay.get(from..)?
        .windows(needle.len())
        .position(|w| w == needle)
        .and_then(|p| p.checked_add(from))
}

/// Lowercase labels of `[a-z0-9-]`, 1-63 bytes each, no edge hyphen, at least two labels.
pub fn is_valid_host(h: &[u8]) -> bool {
    let mut labels = 0usize;
    for label in h.split(|c| *c == b'.') {
        let (Some(first), Some(last)) = (label.first(), label.last()) else {
            return false;
        };
        if label.len() > MAX_LABEL || *first == b'-' || *last == b'-' {
            return false;
        }
        if !label.iter().all(|c| is_lower_alnum(*c) || *c == b'-') {
            return false;
        }
        labels = labels.saturating_add(1);
    }
    labels >= 2
}

fn host_end(url: &[u8]) -> usize {
    url.iter()
        .enumerate()
        .skip(SCHEME.len())
        .find(|(_, c)| matches!(**c, b'/' | b'?' | b'#'))
        .map_or(url.len(), |(i, _)| i)
}

/// The host of an `https://` URL: `(OK | NOT_HTTPS | BAD_HOST, host)`.
pub fn host_of(url: &[u8]) -> (u8, &[u8]) {
    if !url.starts_with(SCHEME) {
        return (NOT_HTTPS, &[]);
    }
    let host = url.get(SCHEME.len()..host_end(url)).unwrap_or(&[]);
    if !is_valid_host(host) {
        return (BAD_HOST, &[]);
    }
    (OK, host)
}

/// Scheme, host, and `{id}` at most once and after the first `/` that follows the host.
pub fn check_template(t: &[u8]) -> u8 {
    let (code, _) = host_of(t);
    if code != OK {
        return code;
    }
    let Some(id) = index_of(t, ID, 0) else {
        return OK;
    };
    if index_of(t, ID, id.saturating_add(1)).is_some() {
        return BAD_ID;
    }
    match index_of(t, b"/", host_end(t)) {
        Some(slash) if id >= slash => OK,
        _ => BAD_ID,
    }
}

/// `[A-Za-z0-9._~-]{1,128}`.
pub fn is_valid_url_param(p: &[u8]) -> bool {
    !p.is_empty()
        && p.len() <= MAX_URL_PARAM
        && p.iter()
            .all(|c| c.is_ascii_alphanumeric() || matches!(*c, b'.' | b'_' | b'~' | b'-'))
}

/// Replaces every `{id}` with `param` (callers check the template first: at most one).
pub fn substitute(t: &[u8], param: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(t.len().saturating_add(param.len()));
    let mut i = 0;
    while let Some(at) = index_of(t, ID, i) {
        out.extend_from_slice(t.get(i..at).unwrap_or(&[]));
        out.extend_from_slice(param);
        i = at.saturating_add(ID.len());
    }
    out.extend_from_slice(t.get(i..).unwrap_or(&[]));
    out
}
