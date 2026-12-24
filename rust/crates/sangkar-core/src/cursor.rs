//! Stateless, signed pagination cursors (DATABASE.md §8).
//!
//! No cursor table, no server memory: the token *is* the state, so a page boundary survives a
//! restart and a stale token is refused instead of silently addressing a different row.
//!
//! Layout, version 2 — a compact binary payload, not JSON. The version-1 JSON/TypeScript body is
//! deliberately retired (no dual reader): a v1 token is refused as `cursor_invalid`.
//!
//! ```text
//! token      = base64url_nopad(payload) "." base64url_nopad(HMAC_SHA256(key, payload)[0..12])
//! payload    = header generation args_slot [repo_slot] position
//! header     = version(2 bits)=2 | tool id(4 bits) | repo present(1 bit) | generation packed(1 bit)
//! generation = 3 raw bytes for `g-<6 lowercase hex>`; otherwise 1-byte length + UTF-8 bytes
//! args_slot  = 8 bytes: raw bytes of a canonical 16-hex digest, else SHA-256(text)[0..8]
//! repo_slot  = the same 8-byte slot, present only for a facade bound to a non-empty repository
//! position   = canonical unsigned LEB128 varint, at most MAX_SAFE_POSITION
//! ```
//!
//! The MAC covers the decoded payload bytes and is truncated to [`CURSOR_TAG_BYTES`] (96 bits). A
//! canonical `g-<6 hex>` generation packs into three bytes instead of eight ASCII bytes; any other
//! generation string (the webui tree route's caller-supplied names) travels length-prefixed so no
//! identity is lost. A malformed payload, an unknown tool id, an overlong or non-canonical varint
//! and trailing payload bytes are all `cursor_invalid`, checked only after the MAC proved the
//! bytes genuine.
//!
//! The key is a parameter, never read from the environment — `config` is the only module that
//! touches `SANGKAR_CURSOR_KEY` and hands it to [`Cursor::new`].
//!
//! Two hardenings:
//!
//! - `URL_SAFE_NO_PAD` rejects a tag whose final base64 digit carries non-zero trailing bits,
//!   where Node's `Buffer.from(…, "base64url")` silently ignores them. A token a lax decoder
//!   would accept as a byte-identical MAC is refused as `cursor_invalid` here.
//! - [`Cursor::sign`] cannot fail, because the payload's shape is in the type. An empty generation
//!   or args hash still cannot verify: [`decode_payload`] rejects a zero-length generation and the
//!   verifier compares the args slot computed from the expectation.

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use constant_time_eq::constant_time_eq;
use hmac::{Hmac, KeyInit, Mac};
use sha2::{Digest, Sha256};

use crate::errors::{AppError, ErrorCode};

/// Minimum key material. An HMAC-SHA256 key shorter than the hash's 256-bit output buys nothing
/// and is the usual way a "secret" becomes guessable, so a short key is a startup failure.
pub const CURSOR_KEY_MIN_BYTES: usize = 32;

/// Truncated tag width: 96 bits. Shorter than the 128-bit standard floor on purpose — 12 bytes is
/// the chosen trade between forgery resistance and a compact cursor.
pub const CURSOR_TAG_BYTES: usize = 12;

/// The payload format version in the header's top two bits. Version 1 was the JSON body.
const CURSOR_VERSION: u8 = 2;

/// The tool ids the header's four tool bits encode, in a fixed order that is wire contract.
/// Unused ids (from 8 up) never verify.
const TOOL_IDS: [&str; 8] = [
    "status",
    "summary",
    "trace",
    "search",
    "impact",
    "expand",
    "index",
    "webui.tree",
];

/// Ids outside [`TOOL_IDS`] have no name: a token claiming one is malformed.
const TOOL_RESERVED: u8 = 15;

/// Refuse absurd client input before decoding it. Real tokens are under ~60 characters, and a
/// cursor is untrusted input, so its size is bounded like any other.
pub const MAX_TOKEN_CHARS: usize = 1024;

/// DESIGN.md §7.2 fixes this wording: an expired cursor tells the agent to re-run, not to guess.
const HINT_RE_RUN: &str = "re-run the original call";

/// The refusal hint for anything that did not arrive as a genuine token.
const HINT_INVALID: &str = "re-run the original call to mint a fresh cursor";

/// The refusal hint for a genuine token minted for a different call.
const HINT_MISMATCH: &str = "re-run the original call with the same tool and arguments";

/// `Number.isSafeInteger`'s upper bound. A position is an index into a generation's ordering, so a
/// number a JavaScript reader would round is not a position at all.
const MAX_SAFE_POSITION: u64 = 9_007_199_254_740_991;

/// What a cursor pins: the generation it was minted in, the call it belongs to, and the offset.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CursorPayload {
    pub generation: String,
    pub tool: String,
    /// The per-tool argument digest. Every handler computes it with [`args_digest`], so the shape
    /// is uniform: 16 lowercase hex characters, with no prefix.
    pub args_hash: String,
    /// Items already delivered; an index into the generation's stable ordering.
    pub position: u64,
}

/// What the resuming call claims. Anything outside this must not be served.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CursorExpectation {
    pub generation: String,
    pub tool: String,
    pub args_hash: String,
}

/// A cursor that did not verify. `hint` is a `&'static str`, so it is always present and always
/// one of the three fixed sentences — a caller cannot drop it or paraphrase it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CursorRefusal {
    pub code: ErrorCode,
    pub hint: &'static str,
}

/// The result of [`Cursor::verify`]: the position it addressed, or why it was refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CursorResult {
    Accepted { position: u64 },
    Refused(CursorRefusal),
}

impl CursorResult {
    /// The addressed position, or `None` for a refusal.
    #[must_use]
    pub fn position(&self) -> Option<u64> {
        match *self {
            Self::Accepted { position } => Some(position),
            Self::Refused(_) => None,
        }
    }

    /// The refusal, or `None` when the cursor was accepted.
    #[must_use]
    pub fn refusal(&self) -> Option<CursorRefusal> {
        match *self {
            Self::Accepted { .. } => None,
            Self::Refused(refusal) => Some(refusal),
        }
    }
}

/// The cursor seam a tool receives: bound to one key and one repository, so no handler ever holds
/// the HMAC secret or has to name a repo.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cursor {
    key: Vec<u8>,
    /// `None` is the unbound, single-repository facade; `Some` carries [`repo_digest`] of the
    /// bound path, never the path itself. An empty stamp means the same as `None` on the wire.
    repo: Option<String>,
}

/// The first 16 lowercase hex characters of SHA-256 over a canonical argument string.
///
/// Handlers hash their canonical argument text through this function so `argsHash` has one shape
/// across every tool.
#[must_use]
pub fn args_digest(canonical: &str) -> String {
    short_sha256(canonical)
}

/// The first 16 lowercase hex characters of SHA-256 over a repository path; `""` stays `""` for
/// the unbound facade.
#[must_use]
pub fn repo_digest(path: &str) -> String {
    if path.is_empty() {
        String::new()
    } else {
        short_sha256(path)
    }
}

fn short_sha256(text: &str) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let digest = Sha256::digest(text.as_bytes());
    let mut out = String::with_capacity(16);
    for &byte in &digest[..8] {
        out.push(char::from(DIGITS[usize::from(byte >> 4)]));
        out.push(char::from(DIGITS[usize::from(byte & 0x0f)]));
    }
    out
}

fn hex_digit(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        _ => None,
    }
}

/// The 8 bytes of a canonical 16-character lowercase hex digest, or `None` for any other text.
fn decode_hex16(text: &str) -> Option<[u8; 8]> {
    let bytes = text.as_bytes();
    if bytes.len() != 16 {
        return None;
    }
    let mut out = [0_u8; 8];
    for (index, slot) in out.iter_mut().enumerate() {
        let high = hex_digit(bytes[index * 2])?;
        let low = hex_digit(bytes[index * 2 + 1])?;
        *slot = (high << 4) | low;
    }
    Some(out)
}

/// The 8-byte slot that binds an identity string: a canonical 16-hex digest travels as its own
/// raw bytes; any other non-empty string (legacy digest shapes) is SHA-256'd down to 8 bytes so
/// the exact string is still bound.
fn slot_of(text: &str) -> [u8; 8] {
    if let Some(bytes) = decode_hex16(text) {
        return bytes;
    }
    let digest = Sha256::digest(text.as_bytes());
    let mut slot = [0_u8; 8];
    slot.copy_from_slice(&digest[..8]);
    slot
}

/// A canonical `g-<6 lowercase hex>` generation packs into three bytes.
fn packed_generation(generation: &str) -> Option<[u8; 3]> {
    let hex = generation.strip_prefix("g-")?;
    if hex.len() != 6 {
        return None;
    }
    let bytes = hex.as_bytes();
    let mut out = [0_u8; 3];
    for (index, slot) in out.iter_mut().enumerate() {
        let high = hex_digit(bytes[index * 2])?;
        let low = hex_digit(bytes[index * 2 + 1])?;
        *slot = (high << 4) | low;
    }
    Some(out)
}

fn tool_id_of(tool: &str) -> Option<u8> {
    TOOL_IDS
        .iter()
        .position(|candidate| *candidate == tool)
        .map(|index| u8::try_from(index).expect("eight tools fit in four bits"))
}

fn encode_position(mut value: u64, out: &mut Vec<u8>) {
    loop {
        let mut byte = u8::try_from(value & 0x7f).expect("seven bits fit a byte");
        value >>= 7;
        if value != 0 {
            byte |= 0x80;
        }
        out.push(byte);
        if value == 0 {
            break;
        }
    }
}

/// Decodes one canonical unsigned LEB128 varint that must span `bytes` entirely.
fn decode_position(bytes: &[u8]) -> Option<u64> {
    let mut value = 0_u64;
    for (index, &byte) in bytes.iter().enumerate() {
        if index >= 10 {
            return None;
        }
        let payload = u64::from(byte & 0x7f);
        if index == 9 && payload > 1 {
            return None;
        }
        value |= payload << (7 * index);
        if byte & 0x80 == 0 {
            // The varint must consume the rest of the payload and be canonically minimal.
            if index != bytes.len() - 1 || (index > 0 && payload == 0) {
                return None;
            }
            return (value <= MAX_SAFE_POSITION).then_some(value);
        }
    }
    None
}

/// The payload bytes: header, generation, args slot, optional repo slot, position.
///
/// An unknown tool name is written as the reserved id 15, which [`decode_payload`] refuses; the
/// verifier never compares tool names by string any more, only by id.
fn encode_payload(payload: &CursorPayload, repo: &str) -> Vec<u8> {
    let tool = tool_id_of(&payload.tool).unwrap_or(TOOL_RESERVED);
    let repo_slot = (!repo.is_empty()).then(|| slot_of(repo));
    let packed = packed_generation(&payload.generation);
    let mut out = Vec::with_capacity(32);
    let header = (CURSOR_VERSION << 6)
        | (tool << 2)
        | (u8::from(repo_slot.is_some()) << 1)
        | u8::from(packed.is_some());
    out.push(header);
    if let Some(bytes) = packed {
        out.extend_from_slice(&bytes);
    } else {
        let bytes = payload.generation.as_bytes();
        let length = u8::try_from(bytes.len()).expect("a generation id fits a byte length");
        out.push(length);
        out.extend_from_slice(bytes);
    }
    out.extend_from_slice(&slot_of(&payload.args_hash));
    if let Some(slot) = repo_slot {
        out.extend_from_slice(&slot);
    }
    encode_position(payload.position, &mut out);
    out
}

/// One decoded v2 payload.
struct Decoded {
    generation: String,
    tool: u8,
    args_hash: [u8; 8],
    repo: Option<[u8; 8]>,
    position: u64,
}

fn decode_payload(bytes: &[u8]) -> Option<Decoded> {
    let header = *bytes.first()?;
    if header >> 6 != CURSOR_VERSION {
        return None;
    }
    let tool = (header >> 2) & 0b1111;
    if usize::from(tool) >= TOOL_IDS.len() {
        return None;
    }
    let repo_present = header & 0b10 != 0;
    let generation_packed = header & 0b1 != 0;
    let mut at = 1_usize;

    let generation = if generation_packed {
        const DIGITS: &[u8; 16] = b"0123456789abcdef";
        let packed = bytes.get(at..at + 3)?;
        at += 3;
        let mut text = String::with_capacity(8);
        text.push_str("g-");
        for &byte in packed {
            text.push(char::from(DIGITS[usize::from(byte >> 4)]));
            text.push(char::from(DIGITS[usize::from(byte & 0x0f)]));
        }
        text
    } else {
        let length = usize::from(*bytes.get(at)?);
        at += 1;
        if length == 0 {
            return None;
        }
        let text = std::str::from_utf8(bytes.get(at..at + length)?).ok()?;
        at += length;
        text.to_owned()
    };

    let args_hash: [u8; 8] = bytes.get(at..at + 8)?.try_into().ok()?;
    at += 8;
    let repo = if repo_present {
        let slot: [u8; 8] = bytes.get(at..at + 8)?.try_into().ok()?;
        at += 8;
        Some(slot)
    } else {
        None
    };
    let position = decode_position(bytes.get(at..)?)?;
    Some(Decoded {
        generation,
        tool,
        args_hash,
        repo,
        position,
    })
}

/// The first [`CURSOR_TAG_BYTES`] of `HMAC-SHA256(key, payload)`.
fn tag_for(key: &[u8], payload: &[u8]) -> [u8; CURSOR_TAG_BYTES] {
    let mut mac = Hmac::<Sha256>::new_from_slice(key).expect("HMAC accepts a key of any length");
    mac.update(payload);
    let digest = mac.finalize().into_bytes();
    let mut tag = [0_u8; CURSOR_TAG_BYTES];
    tag.copy_from_slice(&digest[..CURSOR_TAG_BYTES]);
    tag
}

impl Cursor {
    /// Binds the key and the repository once, at the composition root. The key-length check happens
    /// here so a misconfigured server fails at startup rather than at the first truncation.
    ///
    /// # Errors
    ///
    /// `AppError` with code `internal` when the key is shorter than [`CURSOR_KEY_MIN_BYTES`]: that
    /// is a configuration bug, never client input.
    pub fn new(key: impl Into<Vec<u8>>, repo: Option<String>) -> Result<Self, AppError> {
        let key = key.into();
        if key.len() < CURSOR_KEY_MIN_BYTES {
            return Err(AppError::new(
                ErrorCode::INTERNAL,
                format!("cursor key must be at least {CURSOR_KEY_MIN_BYTES} bytes of key material"),
            )
            .with_hint("set SANGKAR_CURSOR_KEY to a random value of 32 bytes or more"));
        }
        Ok(Self {
            key,
            repo: repo.map(|path| repo_digest(&path)),
        })
    }

    /// Mints a cursor. Signing is deterministic for a given `(payload, key)` — there is no
    /// issued-at field, because expiry is generation-bound (DATABASE.md §8) and a timestamp
    /// nothing reads would only make the token un-reproducible in tests.
    #[must_use]
    pub fn sign(&self, payload: &CursorPayload) -> String {
        let repo = self.repo.as_deref().unwrap_or("");
        let payload_bytes = encode_payload(payload, repo);
        let body = URL_SAFE_NO_PAD.encode(&payload_bytes);
        let tag = tag_for(&self.key, &payload_bytes);
        format!("{body}.{}", URL_SAFE_NO_PAD.encode(tag))
    }

    /// Verifies a cursor in the order DATABASE.md §8 fixes: shape, then MAC, then generation, then
    /// call identity. The order is load-bearing — a token from an older generation must read as
    /// `cursor_expired` (re-run) rather than `cursor_mismatch`, and a tampered token as
    /// `cursor_invalid` rather than either.
    #[must_use]
    pub fn verify(&self, token: &str, expected: &CursorExpectation) -> CursorResult {
        // UTF-16 length, which is what the TypeScript's `token.length` counted: for the limit to
        // differ, a token would have to carry astral characters, and it would then be refused by
        // the base64 decoder instead. Same code, same hint, same order.
        if token.is_empty() || token.encode_utf16().count() > MAX_TOKEN_CHARS {
            return refuse(ErrorCode::CURSOR_INVALID, HINT_INVALID);
        }
        let Some(dot) = token.find('.') else {
            return refuse(ErrorCode::CURSOR_INVALID, HINT_INVALID);
        };
        if dot == 0 || dot == token.len() - 1 || token[dot + 1..].contains('.') {
            return refuse(ErrorCode::CURSOR_INVALID, HINT_INVALID);
        }
        let (body, tag_text) = (&token[..dot], &token[dot + 1..]);

        // Shape first: both segments must decode strictly, and the tag has a fixed width.
        let Ok(payload) = URL_SAFE_NO_PAD.decode(body) else {
            return refuse(ErrorCode::CURSOR_INVALID, HINT_INVALID);
        };
        let Ok(tag) = URL_SAFE_NO_PAD.decode(tag_text) else {
            return refuse(ErrorCode::CURSOR_INVALID, HINT_INVALID);
        };
        // Length before the compare, never a compare of different-length slices: `constant_time_eq`
        // is only defined on equal lengths, and `timingSafeEqual` throws on a mismatch.
        if tag.len() != CURSOR_TAG_BYTES || !constant_time_eq(&tag, &tag_for(&self.key, &payload)) {
            return refuse(ErrorCode::CURSOR_INVALID, HINT_INVALID);
        }

        // Only a key holder can reach this; a signed-but-unparseable payload is still not a page.
        let Some(decoded) = decode_payload(&payload) else {
            return refuse(ErrorCode::CURSOR_INVALID, HINT_INVALID);
        };

        if decoded.generation != expected.generation {
            return refuse(ErrorCode::CURSOR_EXPIRED, HINT_RE_RUN);
        }
        // Repo is part of the call's identity — the same tool and arguments in another repository
        // are still another page — so it joins the mismatch check, after the MAC proved the stamp
        // genuine.
        let wanted_repo = self
            .repo
            .as_deref()
            .filter(|repo| !repo.is_empty())
            .map(slot_of);
        if decoded.repo != wanted_repo {
            return refuse(ErrorCode::CURSOR_MISMATCH, HINT_MISMATCH);
        }
        if Some(decoded.tool) != tool_id_of(&expected.tool)
            || decoded.args_hash != slot_of(&expected.args_hash)
        {
            return refuse(ErrorCode::CURSOR_MISMATCH, HINT_MISMATCH);
        }
        CursorResult::Accepted {
            position: decoded.position,
        }
    }
}

fn refuse(code: ErrorCode, hint: &'static str) -> CursorResult {
    CursorResult::Refused(CursorRefusal { code, hint })
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "0123456789abcdef0123456789abcdef";

    fn payload(position: u64) -> CursorPayload {
        CursorPayload {
            generation: "g-7f3a91".to_owned(),
            tool: "trace".to_owned(),
            args_hash: args_digest("canonical-args"),
            position,
        }
    }

    fn expectation(payload: &CursorPayload) -> CursorExpectation {
        CursorExpectation {
            generation: payload.generation.clone(),
            tool: payload.tool.clone(),
            args_hash: payload.args_hash.clone(),
        }
    }

    #[test]
    fn the_payload_packs_header_generation_slots_and_varint() {
        let payload = payload(37);
        let repo = repo_digest("/srv/repos/alpha");
        let bytes = encode_payload(&payload, &repo);
        // version 2 (2 bits), trace = id 2 (4 bits), repo present, packed generation
        assert_eq!(bytes[0], (2 << 6) | (2 << 2) | 0b10 | 0b01);
        assert_eq!(&bytes[1..4], &[0x7f, 0x3a, 0x91]);
        assert_eq!(
            &bytes[4..12],
            &decode_hex16(&payload.args_hash).expect("hex")
        );
        assert_eq!(
            &bytes[12..20],
            &decode_hex16(&repo).expect("16-hex repo digest")
        );
        assert_eq!(&bytes[20..], &[37]);
        assert_eq!(bytes.len(), 21);
    }

    #[test]
    fn an_arbitrary_generation_and_args_shape_still_round_trip() {
        let cursor = Cursor::new(KEY, None).expect("32 bytes is enough");
        let odd = CursorPayload {
            generation: "gen-1".to_owned(),
            tool: "trace".to_owned(),
            args_hash: format!("sha256:{}", "a".repeat(64)),
            position: 300,
        };
        let token = cursor.sign(&odd);
        assert_eq!(
            cursor.verify(&token, &expectation(&odd)),
            CursorResult::Accepted { position: 300 }
        );
        // Length-prefixed generation: `gen-1` is 5 bytes after a length byte, and the varint for
        // 300 is two bytes (`ac 02`).
        let bytes = URL_SAFE_NO_PAD
            .decode(token.split_once('.').expect("one dot").0)
            .expect("body is base64url");
        assert_eq!(bytes[0] & 0b1, 0, "not packed");
        assert_eq!(bytes[1], 5);
        assert_eq!(&bytes[2..7], b"gen-1");
        assert_eq!(&bytes[7 + 8..], &[0xac, 0x02]);
    }

    #[test]
    fn the_token_is_base64url_without_padding() {
        let cursor = Cursor::new(KEY, None).expect("32 bytes is enough");
        let token = cursor.sign(&payload(0));
        let (body, tag) = token.split_once('.').expect("one dot");
        assert!(!token.ends_with('='), "no padding: {tag}");
        assert!(
            body.chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        );
        assert_eq!(tag.len(), 16, "12 tag bytes are 16 base64url digits");
        // Unbound position 0: header(1) + generation(3) + args(8) + position(1) = 13 bytes = 18
        // digits; bound position 37: 21 bytes = 28 digits + 1 dot + 16 tag digits = 45.
        assert_eq!(token.len(), 35);
        let bound = Cursor::new(KEY, Some("/srv/repos/alpha".to_owned())).expect("key");
        let minted = bound.sign(&payload(37));
        assert_eq!(minted.len(), 45);
    }

    #[test]
    fn args_digest_is_sixteen_lowercase_hex_of_sha256() {
        assert_eq!(args_digest("hello"), "2cf24dba5fb0a30e");
        assert_eq!(args_digest("hello").len(), 16);
        assert!(
            args_digest("hello")
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        );
        assert_ne!(args_digest("hello"), args_digest("hello!"));
        assert_eq!(repo_digest(""), "");
        assert_eq!(
            repo_digest("/srv/repos/sangkar-fixture"),
            "84420df5da4f3b25"
        );
    }

    #[test]
    fn a_bound_token_is_tied_to_its_repo() {
        let repo_a = "/srv/repos/alpha";
        let repo_b = "/srv/repos/beta";
        let a = Cursor::new(KEY, Some(repo_a.to_owned())).expect("32 bytes is enough");
        let b = Cursor::new(KEY, Some(repo_b.to_owned())).expect("32 bytes is enough");
        let same_path = Cursor::new(KEY, Some(repo_a.to_owned())).expect("32 bytes is enough");
        let minted = payload(37);
        let token = a.sign(&minted);

        assert_eq!(
            same_path.verify(&token, &expectation(&minted)),
            CursorResult::Accepted { position: 37 }
        );
        let refusal = b
            .verify(&token, &expectation(&minted))
            .refusal()
            .expect("another repo must refuse");
        assert_eq!(refusal.code, ErrorCode::CURSOR_MISMATCH);
        assert_eq!(refusal.hint, HINT_MISMATCH);
    }

    #[test]
    fn a_short_key_is_an_internal_error() {
        let error = Cursor::new(&KEY[..CURSOR_KEY_MIN_BYTES - 1], None).expect_err("31 bytes");
        assert_eq!(error.code, ErrorCode::INTERNAL);
        assert_eq!(error.code.as_str(), "internal");
        assert_eq!(
            error.hint.as_deref(),
            Some("set SANGKAR_CURSOR_KEY to a random value of 32 bytes or more")
        );
        assert!(Cursor::new(KEY, None).is_ok());
    }

    #[test]
    fn a_non_canonical_varint_or_trailing_byte_is_invalid() {
        assert_eq!(decode_position(&[0x00]), Some(0));
        assert_eq!(decode_position(&[0x25]), Some(37));
        assert_eq!(decode_position(&[0xac, 0x02]), Some(300));
        // Trailing byte after the varint ended.
        assert_eq!(decode_position(&[0x25, 0x00]), None);
        // Two-byte encoding of a value that fits one byte.
        assert_eq!(decode_position(&[0x80, 0x00]), None);
        // Unterminated continuation.
        assert_eq!(decode_position(&[0x80]), None);
        // Above the safe-integer ceiling.
        let over = MAX_SAFE_POSITION + 1;
        let mut encoded = Vec::new();
        encode_position(over, &mut encoded);
        assert_eq!(decode_position(&encoded), None);
        let mut safe = Vec::new();
        encode_position(MAX_SAFE_POSITION, &mut safe);
        assert_eq!(decode_position(&safe), Some(MAX_SAFE_POSITION));
    }

    #[test]
    fn an_unknown_tool_or_bad_version_never_verifies() {
        let cursor = Cursor::new(KEY, None).expect("key");
        let unknown = CursorPayload {
            tool: "some-other-tool".to_owned(),
            ..payload(0)
        };
        let token = cursor.sign(&unknown);
        assert_eq!(
            cursor
                .verify(&token, &expectation(&unknown))
                .refusal()
                .expect("reserved tool id refuses")
                .code,
            ErrorCode::CURSOR_INVALID
        );

        // A validly signed payload with a version-1 header is refused as invalid.
        let mut bytes = encode_payload(&payload(0), "");
        bytes[0] = (1 << 6) | (bytes[0] & 0b0011_1111);
        let body = URL_SAFE_NO_PAD.encode(&bytes);
        let tag = URL_SAFE_NO_PAD.encode(tag_for(KEY.as_bytes(), &bytes));
        let forged = format!("{body}.{tag}");
        assert_eq!(
            cursor
                .verify(&forged, &expectation(&payload(0)))
                .refusal()
                .expect("bad version refuses")
                .code,
            ErrorCode::CURSOR_INVALID
        );
    }
}
