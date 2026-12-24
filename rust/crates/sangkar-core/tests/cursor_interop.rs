//! Cursor format vectors (DATABASE.md §8): the six pinned tokens, the v2 binary layout, and the
//! refusal order.
//!
//! Version 2 is a compact binary payload signed with a 96-bit HMAC tag. The version-1 JSON body
//! (the TypeScript port's byte-identical format) is retired: a v1 token has no v2 header and is
//! refused as `cursor_invalid`. The vectors pin exact tokens so a changed header bit, slot width,
//! varint or tag length fails here rather than in a client.
//!
//! The refusals are checked for **order**, not just for codes: a tampered tag must read as
//! `cursor_invalid` even when the caller also expects an older generation, and an expired token
//! must read as `cursor_expired` rather than as invalid. Swapping two refusals is a change
//! nothing else in the suite would notice.

use std::collections::BTreeSet;
use std::path::Path;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use sangkar_core::cursor::{
    CURSOR_KEY_MIN_BYTES, CURSOR_TAG_BYTES, Cursor, CursorExpectation, CursorPayload,
    CursorRefusal, CursorResult, MAX_TOKEN_CHARS, repo_digest,
};
use sangkar_core::errors::{AppError, ErrorCode};

/// The key the vectors are signed with. 32 ASCII bytes, the exact floor. Not a secret: a vector
/// only pins a format if both sides hold the same bytes.
const KEY: &str = "0123456789abcdef0123456789abcdef";

/// The path the bound vectors were minted for; the vector file stores only the digest stamp.
const BOUND_REPO: &str = "/srv/repos/sangkar-fixture";

/// The three hints, verbatim from DESIGN.md §7.2.
const HINT_RE_RUN: &str = "re-run the original call";
const HINT_INVALID: &str = "re-run the original call to mint a fresh cursor";
const HINT_MISMATCH: &str = "re-run the original call with the same tool and arguments";

/// One vector as the printer wrote it: the payload, the repo stamp, and the minted token.
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
struct Vector {
    /// What the vector covers, quoted in a failing assertion so the message names the payload.
    label: String,
    generation: String,
    tool: String,
    #[serde(rename = "argsHash")]
    args_hash: String,
    position: u64,
    /// `""` is the unbound facade; anything else is the [`repo_digest`] a bound facade stamps.
    repo: String,
    token: String,
}

impl Vector {
    fn payload(&self) -> CursorPayload {
        CursorPayload {
            generation: self.generation.clone(),
            tool: self.tool.clone(),
            args_hash: self.args_hash.clone(),
            position: self.position,
        }
    }

    fn expectation(&self) -> CursorExpectation {
        CursorExpectation {
            generation: self.generation.clone(),
            tool: self.tool.clone(),
            args_hash: self.args_hash.clone(),
        }
    }

    /// The facade this vector was minted by: unbound for `""`, bound to the repo otherwise.
    fn binding(&self) -> Option<String> {
        if self.repo.is_empty() {
            None
        } else {
            Some(BOUND_REPO.to_owned())
        }
    }

    fn cursor(&self) -> Cursor {
        Cursor::new(KEY, self.binding()).expect("the vector key is 32 bytes")
    }

    /// The two halves of a token: the encoded payload and the encoded tag.
    fn segments(&self) -> (&str, &str) {
        self.token
            .split_once('.')
            .expect("a token is one dot and no more")
    }
}

fn vectors_path() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/vectors/cursor_vectors.json")
}

fn vectors() -> Vec<Vector> {
    let path = vectors_path();
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("{} is unreadable: {error}", path.display()));
    serde_json::from_str(&text)
        .unwrap_or_else(|error| panic!("{} is not a vector array: {error}", path.display()))
}

fn refusal_of(result: CursorResult) -> CursorRefusal {
    match result {
        CursorResult::Refused(refusal) => refusal,
        CursorResult::Accepted { position } => {
            panic!("expected a refusal, got acceptance at position {position}")
        }
    }
}

/// Replaces the character at `index` with a different base64url digit, so the token keeps its
/// shape and length and only the byte it encodes changes.
fn flip(text: &str, index: usize) -> String {
    let byte = text.as_bytes()[index];
    let replacement = if byte == b'A' { 'B' } else { 'A' };
    let mut out = text.to_owned();
    out.replace_range(index..=index, &replacement.to_string());
    out
}

fn decode_segment(segment: &str) -> Vec<u8> {
    URL_SAFE_NO_PAD
        .decode(segment)
        .expect("a vector segment is base64url")
}

#[test]
#[ignore = "printer: regenerates the tokens in rust/tests/vectors/cursor_vectors.json"]
fn print_vectors() {
    let mut output = Vec::new();
    for vector in vectors() {
        let repo = vector
            .binding()
            .as_deref()
            .map(repo_digest)
            .unwrap_or_default();
        let mut entry = vector;
        entry.repo = repo;
        entry.token = entry.cursor().sign(&entry.payload());
        output.push(entry);
    }
    println!(
        "{}",
        serde_json::to_string_pretty(&output).expect("vectors are serialisable")
    );
}

#[test]
fn the_vector_set_covers_tools_repos_and_positions() {
    let all = vectors();
    assert_eq!(all.len(), 6, "six vectors");
    let tools: BTreeSet<&str> = all.iter().map(|v| v.tool.as_str()).collect();
    assert_eq!(tools.len(), 4, "four tools: {tools:?}");
    let repos: BTreeSet<&str> = all
        .iter()
        .map(|v| {
            if v.repo.is_empty() {
                "unbound"
            } else {
                "bound"
            }
        })
        .collect();
    assert_eq!(repos, BTreeSet::from(["unbound", "bound"]));
    let positions: BTreeSet<u64> = all.iter().map(|v| v.position).collect();
    assert_eq!(positions, BTreeSet::from([0, 37]));
}

#[test]
fn bound_vectors_stamp_the_repo_digest() {
    let expected = repo_digest(BOUND_REPO);
    let mut bound = 0;
    for vector in &vectors() {
        if vector.repo.is_empty() {
            continue;
        }
        bound += 1;
        assert_eq!(vector.repo, expected, "{}", vector.label);
        assert_eq!(
            vector
                .cursor()
                .verify(&vector.token, &vector.expectation())
                .position(),
            Some(vector.position),
            "{}: the digest stamp must be the one the facade binds",
            vector.label
        );
    }
    assert_eq!(bound, 3, "three bound vectors");
}

#[test]
fn six_vectors_mint_byte_identical_tokens() {
    for vector in &vectors() {
        assert_eq!(
            vector.cursor().sign(&vector.payload()),
            vector.token,
            "{}",
            vector.label
        );
    }
}

#[test]
fn every_vector_verifies_to_its_position() {
    for vector in &vectors() {
        let result = vector.cursor().verify(&vector.token, &vector.expectation());
        assert_eq!(result.position(), Some(vector.position), "{}", vector.label);
        // Deterministic: no clock, no salt, no server memory.
        assert_eq!(vector.cursor().sign(&vector.payload()), vector.token);
    }
}

#[test]
fn the_payload_is_the_binary_v2_layout() {
    for vector in &vectors() {
        let (body, tag) = vector.segments();
        let bytes = decode_segment(body);
        assert_eq!(bytes[0] >> 6, 2, "{}: version bits", vector.label);
        assert_eq!(
            tag.len(),
            16,
            "{}: {CURSOR_TAG_BYTES} tag bytes are 16 base64url digits",
            vector.label
        );
        assert_eq!(decode_segment(tag).len(), CURSOR_TAG_BYTES);
        // Bound payloads carry the 8-byte repo slot, unbound ones do not.
        let bound = !vector.repo.is_empty();
        assert_eq!(bytes[0] & 0b10 != 0, bound, "{}: repo bit", vector.label);
        assert!(bytes[0] & 0b01 != 0, "{}: packed generation", vector.label);
        assert_eq!(bytes.len(), if bound { 21 } else { 13 }, "{}", vector.label);
        assert!(!vector.token.contains('='), "no padding: {}", vector.label);
        for segment in [body, tag] {
            assert!(
                segment
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'),
                "{}: base64url alphabet",
                vector.label
            );
        }
    }
}

#[test]
fn tokens_are_base64url_without_padding() {
    // The alphabet, pinned independently of luck: 0xfb 0xff encodes to `-_` in the URL-safe
    // alphabet and `+/` in the standard one, and a wrong alphabet makes every token differ.
    assert_eq!(URL_SAFE_NO_PAD.encode([0xfb_u8, 0xff]), "-_8");
    for vector in &vectors() {
        assert!(!vector.token.contains('='), "no padding: {}", vector.label);
        assert!(!vector.token.contains('+') && !vector.token.contains('/'));
    }
}

#[test]
fn a_flipped_body_byte_is_cursor_invalid() {
    for vector in &vectors() {
        let cursor = vector.cursor();
        let (body, tag) = vector.segments();
        let forged = format!("{}.{tag}", flip(body, body.len() / 2));
        let refusal = refusal_of(cursor.verify(&forged, &vector.expectation()));
        assert_eq!(refusal.code, ErrorCode::CURSOR_INVALID, "{}", vector.label);
        assert_eq!(refusal.hint, HINT_INVALID);
        // The order again: same forged token, an expected generation it does not carry, and the
        // MAC still has to be the refusal that fires.
        let expired_view = CursorExpectation {
            generation: "g-000000".to_owned(),
            ..vector.expectation()
        };
        assert_eq!(
            refusal_of(cursor.verify(&forged, &expired_view)).code,
            ErrorCode::CURSOR_INVALID,
            "{}: a bad tag must never report cursor_expired",
            vector.label
        );
    }
}

#[test]
fn a_flipped_tag_byte_is_cursor_invalid() {
    for vector in &vectors() {
        let cursor = vector.cursor();
        let (body, tag) = vector.segments();
        for at in [0, tag.len() / 2, tag.len() - 1] {
            let forged = format!("{body}.{}", flip(tag, at));
            let refusal = refusal_of(cursor.verify(&forged, &vector.expectation()));
            assert_eq!(
                refusal.code,
                ErrorCode::CURSOR_INVALID,
                "{}: tag digit {at}",
                vector.label
            );
            assert_eq!(refusal.hint, HINT_INVALID);
        }
        // A tag of the wrong length is refused before the compare, not compared as a prefix.
        let short = &tag[..tag.len() - 1];
        assert_eq!(
            refusal_of(cursor.verify(&format!("{body}.{short}"), &vector.expectation())).code,
            ErrorCode::CURSOR_INVALID
        );
    }
}

#[test]
fn another_generation_is_cursor_expired() {
    for vector in &vectors() {
        let cursor = vector.cursor();
        let expectation = CursorExpectation {
            generation: "g-000000".to_owned(),
            ..vector.expectation()
        };
        let refusal = refusal_of(cursor.verify(&vector.token, &expectation));
        assert_eq!(refusal.code, ErrorCode::CURSOR_EXPIRED, "{}", vector.label);
        assert_eq!(refusal.hint, HINT_RE_RUN, "the expired hint, verbatim");
        // An expired-but-validly-signed token must not read as invalid or as a mismatch.
        assert_ne!(refusal.code, ErrorCode::CURSOR_INVALID);
        assert_ne!(refusal.code, ErrorCode::CURSOR_MISMATCH);
    }
}

#[test]
fn another_repo_is_cursor_mismatch() {
    let other = "/srv/repos/sangkar-fixture-other";
    for vector in &vectors() {
        let elsewhere = if vector.repo.is_empty() {
            Some(other.to_owned())
        } else {
            None
        };
        let cursor = Cursor::new(KEY, elsewhere).expect("the vector key is 32 bytes");
        let refusal = refusal_of(cursor.verify(&vector.token, &vector.expectation()));
        assert_eq!(refusal.code, ErrorCode::CURSOR_MISMATCH, "{}", vector.label);
        assert_eq!(refusal.hint, HINT_MISMATCH, "the mismatch hint, verbatim");
        // The repo check comes after the generation check and before the tool check.
        assert_ne!(refusal.code, ErrorCode::CURSOR_EXPIRED);
        assert_ne!(refusal.code, ErrorCode::CURSOR_INVALID);
    }
}

#[test]
fn another_tool_or_args_hash_is_cursor_mismatch() {
    for vector in &vectors() {
        let cursor = vector.cursor();
        let other_tool = CursorExpectation {
            tool: "some-other-tool".to_owned(),
            ..vector.expectation()
        };
        let refusal = refusal_of(cursor.verify(&vector.token, &other_tool));
        assert_eq!(
            refusal.code,
            ErrorCode::CURSOR_MISMATCH,
            "{}: tool",
            vector.label
        );
        assert_eq!(refusal.hint, HINT_MISMATCH);
        let other_args = CursorExpectation {
            args_hash: format!("{}-other", vector.args_hash),
            ..vector.expectation()
        };
        let refusal = refusal_of(cursor.verify(&vector.token, &other_args));
        assert_eq!(refusal.code, ErrorCode::CURSOR_MISMATCH, "{}", vector.label);
        assert_eq!(refusal.hint, HINT_MISMATCH);
    }
}

#[test]
fn malformed_shapes_are_cursor_invalid() {
    let vector = &vectors()[0];
    let cursor = vector.cursor();
    let (body, tag) = vector.segments();
    let cases = [
        String::new(),
        body.to_owned(),
        format!(".{tag}"),
        format!("{body}."),
        format!("{body}.{tag}.{tag}"),
        format!("{body}|{tag}"),
        // A v1 JSON body signed with the v2 tag width is not accepted: there is no dual reader.
        format!(
            "{}.{tag}",
            URL_SAFE_NO_PAD.encode(
                br#"{"generation":"g-7f3a91","tool":"trace","argsHash":"x","position":0,"repo":""}"#
            )
        ),
    ];
    for case in cases {
        let refusal = refusal_of(cursor.verify(&case, &vector.expectation()));
        assert_eq!(refusal.code, ErrorCode::CURSOR_INVALID, "case {case:?}");
        assert_eq!(refusal.hint, HINT_INVALID);
    }
}

#[test]
fn an_oversized_token_is_refused_before_decoding() {
    let cursor = Cursor::new(KEY, None).expect("the vector key is 32 bytes");
    let oversized = format!("{}.{}", "A".repeat(MAX_TOKEN_CHARS), "A".repeat(16));
    assert!(oversized.len() > MAX_TOKEN_CHARS);
    assert_eq!(
        refusal_of(cursor.verify(&oversized, &vectors()[0].expectation())).code,
        ErrorCode::CURSOR_INVALID
    );
    // The limit is a ceiling, not a floor: exactly `MAX_TOKEN_CHARS` characters of junk is refused
    // for its shape, not for its length (both are `cursor_invalid`, so this only pins the boundary
    // does not panic or allocate past it).
    let at_limit = "A".repeat(MAX_TOKEN_CHARS);
    assert_eq!(
        refusal_of(cursor.verify(&at_limit, &vectors()[0].expectation())).code,
        ErrorCode::CURSOR_INVALID
    );
}

#[test]
fn a_short_key_is_refused_by_new_but_a_32_byte_key_is_accepted() {
    let error = Cursor::new("k".repeat(CURSOR_KEY_MIN_BYTES - 1), None).expect_err("31 bytes");
    assert_eq!(error.code, ErrorCode::INTERNAL);
    assert!(Cursor::new("k".repeat(CURSOR_KEY_MIN_BYTES), None).is_ok());
    let error: AppError = Cursor::new("short", Some(BOUND_REPO.to_owned())).expect_err("short");
    assert_eq!(error.code.as_str(), "internal");
}
