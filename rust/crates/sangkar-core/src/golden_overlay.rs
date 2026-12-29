//! The declared table of expected payload changes the parity suite applies on top of a golden.
//!
//! A capture is never edited to match the port — `rust/tests/parity/README.md`: "What is never
//! correct is editing a golden to match the port." A change this build deliberately makes is declared
//! here instead, one row per site naming the pointer it touches, so the captured bytes keep saying
//! exactly what the TypeScript wrote and the change is reviewed as a list of expected sites rather
//! than as a rewritten oracle. `sangkar-cli`'s `tests/support/tools_list.rs` is the same idea for the
//! `tools/list` capture, and the guards below use its wording.
//!
//! **Apply an amendment after the golden's round-trip gate, never before.** That gate re-serialises
//! the parsed capture and holds the result against the captured text; a document amended first can
//! never match, so the harness drops to a structural comparison and the byte assertion that reads
//! key order and number spelling silently skips.
//!
//! Three rules the table is built on, each proved in `crates/sangkar-core/tests/golden_overlay.rs`:
//!
//! - an `append` row's target key must be absent: a key the capture already carries is an error, not
//!   an overwrite, because the capture is the authority and an overlay that replaced a recorded key
//!   would hide the drift it exists to expose;
//! - a `replace` row's site must hold exactly its `from`: the capture is the authority there too, so
//!   a capture that has drifted past the declared move fails loudly instead of being silently moved;
//! - a `remove` row's key must be present: a field this build no longer emits is declared per site so
//!   the missing key is expected, and a capture that never carried it fails rather than passing
//!   silently;
//! - a new key lands last in its object unless the row names a `before` sibling, because this
//!   serialiser (`preserve_order`) appends what it has just been given, and the byte assertion
//!   compares positions as well as values; a `before` sibling that the capture lacks fails loudly;
//! - [`added_keys`] lists what the table has to declare: the dotted paths a run's answer carries
//!   that its golden does not.

use serde::Deserialize;
use serde_json::{Map, Value};

/// One amendment to one golden: a key this build adds, a recorded value it moves, or a recorded key
/// it no longer emits.
///
/// The three shapes are told apart by their fields, so the table stays one array per golden; unknown
/// fields are refused, so a mistyped row cannot silently parse as a `remove`.
/// `pointer` is an RFC 6901 pointer: `/payload/health` names a key one level under `payload`, and
/// `/payload/risk/score` names the number itself. Values are written verbatim, so the table reads
/// the way the payload will.
#[derive(Clone, Debug, Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum Amendment {
    /// A key the capture does not carry, appended last in its object with this value — or
    /// immediately before the named sibling when `before` is set.
    Append {
        pointer: String,
        value: Value,
        #[serde(default)]
        before: Option<String>,
    },
    /// A value the capture does carry, which this build answers differently: moved from `from` to
    /// `to`, and only while the capture holds exactly `from`.
    Replace {
        pointer: String,
        from: Value,
        to: Value,
    },
    /// A key the capture carries and this build no longer emits: removed from its object, and only
    /// while the capture still carries it.
    Remove { pointer: String },
}

impl Amendment {
    /// The RFC 6901 pointer this row amends.
    fn pointer(&self) -> &str {
        match self {
            Self::Append { pointer, .. }
            | Self::Replace { pointer, .. }
            | Self::Remove { pointer } => pointer,
        }
    }
}

/// Reads the amendment table, grouped by the golden file each row amends.
///
/// The text is one object keyed by a golden's file name under `rust/tests/golden/` —
/// `{"polyglot/status.json": [{"pointer": "/payload/health", "value": {…}}]}` — and the rows come
/// back in the order the file declares them, so a diff of the table reads like a list of what the
/// port changed.
///
/// # Errors
///
/// The text is not one JSON object of file name → array, an entry is neither `{pointer, value}` nor
/// `{pointer, from, to}`, a pointer is not an RFC 6901 pointer, or a key is not a
/// `<fixture>/<name>.json` golden file name — that last one names no file, so it would amend nothing
/// and leave the golden looking stale.
pub fn amendments_from(text: &str) -> Result<Vec<(String, Vec<Amendment>)>, String> {
    let table: Value = serde_json::from_str(text)
        .map_err(|error| format!("the amendment table is not JSON: {error}"))?;
    let Value::Object(table) = table else {
        return Err(format!(
            "the amendment table must be one object keyed by golden file name; it is {}",
            kind(&table)
        ));
    };
    table
        .into_iter()
        .map(|(file, rows)| {
            check_file_name(&file)?;
            let Value::Array(rows) = rows else {
                return Err(format!(
                    "{file} must hold an array of amendments; it holds {}",
                    kind(&rows)
                ));
            };
            let amendments = rows
                .into_iter()
                .enumerate()
                .map(|(index, row)| {
                    // The three shapes share field sets that tell them apart, so the parse error is
                    // all `serde` reports; naming all three shapes is what makes it actionable.
                    let amendment: Amendment = serde_json::from_value(row).map_err(|error| {
                        format!(
                            "{file} entry {index}: an amendment is {{\"pointer\", \"value\"}} \
                             or {{\"pointer\", \"value\", \"before\"}} (append), \
                             {{\"pointer\", \"from\", \"to\"}} (replace) or \
                             {{\"pointer\"}} (remove): {error}"
                        )
                    })?;
                    pointer_tokens(amendment.pointer())
                        .map_err(|error| format!("{file} entry {index}: {error}"))?;
                    Ok(amendment)
                })
                .collect::<Result<Vec<_>, String>>()?;
            Ok((file, amendments))
        })
        .collect()
}

/// Applies every amendment to `expected`, in the order the table declares them.
///
/// An `append` creates a parent the capture does not carry yet as an empty object, so its pointer
/// names a site whether or not the golden reaches it today; the key itself must be absent, and a
/// site that already carries it is an error rather than a replacement. When the row names a
/// `before` sibling, the new key is inserted immediately before it and a capture without that
/// sibling fails loudly. A `replace` names an existing
/// site and moves it, but only while that site holds exactly `from`. A `remove` names an existing
/// key and takes it out of its object; a capture that no longer carries the key fails loudly.
///
/// # Errors
///
/// A pointer that is not an RFC 6901 pointer, an empty one (it names the whole document, not a site
/// inside it), a segment that would have to descend through a non-object, an `append` site that
/// already carries the key, and a `replace` or `remove` site that is absent (or, for `replace`,
/// holds anything but `from`).
pub fn apply(expected: &mut Value, amendments: &[Amendment]) -> Result<(), String> {
    for amendment in amendments {
        match amendment {
            Amendment::Append {
                pointer,
                value,
                before,
            } => append(expected, pointer, value, before.as_deref())?,
            Amendment::Replace { pointer, from, to } => replace(expected, pointer, from, to)?,
            Amendment::Remove { pointer } => remove(expected, pointer)?,
        }
    }
    Ok(())
}

/// Appends `value` at the key `pointer` names, last in that object or immediately before `before`.
fn append(
    expected: &mut Value,
    pointer: &str,
    value: &Value,
    before: Option<&str>,
) -> Result<(), String> {
    let mut tokens = pointer_tokens(pointer)?;
    let Some(key) = tokens.pop() else {
        return Err(format!(
            "{pointer:?} names the whole document; an amendment names one site inside it"
        ));
    };
    insert(expected, &tokens, &key, pointer, value, before)
}

/// Moves the value `pointer` names from `from` to `to`, refusing unless the capture holds `from`.
fn replace(expected: &mut Value, pointer: &str, from: &Value, to: &Value) -> Result<(), String> {
    let tokens = pointer_tokens(pointer)?;
    if tokens.is_empty() {
        return Err(format!(
            "{pointer:?} names the whole document; an amendment names one site inside it"
        ));
    }
    let Some(site) = node_at(expected, &tokens) else {
        return Err(format!(
            "the capture carries nothing at {pointer}; a replace moves the recorded {from} and never \
             creates a site"
        ));
    };
    let held = (*site).clone();
    if held != *from {
        return Err(format!(
            "{pointer} holds {held} in the capture, not the declared {from}; a capture that has \
             drifted past this amendment must fail, never be silently moved to {to}"
        ));
    }
    *site = to.clone();
    Ok(())
}

/// Takes the key `pointer` names out of its object, refusing unless the capture carries it.
fn remove(expected: &mut Value, pointer: &str) -> Result<(), String> {
    let mut tokens = pointer_tokens(pointer)?;
    let Some(key) = tokens.pop() else {
        return Err(format!(
            "{pointer:?} names the whole document; an amendment names one site inside it"
        ));
    };
    let Some(parent) = node_at(expected, &tokens) else {
        return Err(format!(
            "the capture carries no object holding {pointer}; a remove takes out a recorded key and \
             never invents a site"
        ));
    };
    let Value::Object(object) = parent else {
        return Err(format!(
            "{pointer} removes a key from an object, but the site it reaches is {}",
            kind(parent)
        ));
    };
    if object.shift_remove(&key).is_none() {
        return Err(format!(
            "the capture carries nothing at {pointer}; a remove takes out a recorded key, so a \
             capture that never carried it has drifted from this amendment"
        ));
    }
    Ok(())
}

/// The node `tokens` reaches, borrowed mutably, or `None` when the document does not carry it.
fn node_at<'a>(site: &'a mut Value, tokens: &[String]) -> Option<&'a mut Value> {
    match tokens.split_first() {
        None => Some(site),
        Some((segment, rest)) => node_at(site.as_object_mut()?.get_mut(segment)?, rest),
    }
}

/// The dotted paths `actual` carries that `expected` does not, in `actual`'s own order.
///
/// This is what an amendment has to declare, so it names the shallowest new key and stops: a
/// subtree the golden lacks entirely is one path, not one per key inside it. Arrays are compared as
/// leaves — a differing element is a value problem, not a missing key.
#[must_use]
pub fn added_keys(expected: &Value, actual: &Value) -> Vec<String> {
    let mut keys = Vec::new();
    collect_added("", expected, actual, &mut keys);
    keys
}

fn collect_added(prefix: &str, expected: &Value, actual: &Value, keys: &mut Vec<String>) {
    let (Some(expected), Some(actual)) = (expected.as_object(), actual.as_object()) else {
        return;
    };
    for (key, value) in actual {
        let path = if prefix.is_empty() {
            key.clone()
        } else {
            format!("{prefix}.{key}")
        };
        match expected.get(key) {
            None => keys.push(path),
            Some(expected) => collect_added(&path, expected, value, keys),
        }
    }
}

/// Appends `key` to the object `path` reaches, creating each missing parent on the way down.
fn insert(
    site: &mut Value,
    path: &[String],
    key: &str,
    pointer: &str,
    value: &Value,
    before: Option<&str>,
) -> Result<(), String> {
    let Value::Object(object) = site else {
        return Err(format!(
            "{pointer} appends a key under an object, but the site it reaches is {}",
            kind(site)
        ));
    };
    match path {
        [] => {
            if object.contains_key(key) {
                return Err(format!(
                    "the capture already carries {key:?} at {pointer}; the overlay would hide drift"
                ));
            }
            if let Some(sibling) = before {
                if !object.contains_key(sibling) {
                    return Err(format!(
                        "{pointer} appends before {sibling:?}, but the capture carries no such sibling"
                    ));
                }
                let previous = std::mem::take(object);
                for (existing, held) in previous {
                    if existing == sibling {
                        object.insert(key.to_owned(), value.clone());
                    }
                    object.insert(existing, held);
                }
            } else {
                object.insert(key.to_owned(), value.clone());
            }
            Ok(())
        }
        [segment, rest @ ..] => {
            if let Some(sibling) = before
                && !object.contains_key(segment)
            {
                return Err(format!(
                    "{pointer} appends before {sibling:?}, but the capture carries no such sibling"
                ));
            }
            insert(
                object
                    .entry(segment.clone())
                    .or_insert_with(|| Value::Object(Map::new())),
                rest,
                key,
                pointer,
                value,
                before,
            )
        }
    }
}

/// The reference tokens of an RFC 6901 pointer, unescaped; `""` is the whole document.
fn pointer_tokens(pointer: &str) -> Result<Vec<String>, String> {
    if pointer.is_empty() {
        return Ok(Vec::new());
    }
    let Some(rest) = pointer.strip_prefix('/') else {
        return Err(format!(
            "{pointer:?} is not a JSON pointer; it must be empty or start with /"
        ));
    };
    rest.split('/')
        .map(|token| {
            let mut unescaped = String::with_capacity(token.len());
            let mut chars = token.chars();
            while let Some(character) = chars.next() {
                if character != '~' {
                    unescaped.push(character);
                    continue;
                }
                match chars.next() {
                    Some('0') => unescaped.push('~'),
                    Some('1') => unescaped.push('/'),
                    Some(other) => {
                        return Err(format!(
                            "{token:?} carries the escape ~{other}; RFC 6901 defines ~0 and ~1 only"
                        ));
                    }
                    None => {
                        return Err(format!(
                            "{token:?} ends in a bare ~; RFC 6901 defines ~0 and ~1 only"
                        ));
                    }
                }
            }
            Ok(unescaped)
        })
        .collect()
}

fn check_file_name(file: &str) -> Result<(), String> {
    let well_formed = file.split_once('/').is_some_and(|(fixture, name)| {
        !fixture.is_empty()
            && !fixture.contains('/')
            && name
                .strip_suffix(".json")
                .is_some_and(|stem| !stem.is_empty() && !stem.contains('/'))
    });
    if well_formed {
        Ok(())
    } else {
        Err(format!(
            "{file:?} is not a <fixture>/<name>.json golden file name"
        ))
    }
}

fn kind(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "a boolean",
        Value::Number(_) => "a number",
        Value::String(_) => "a string",
        Value::Array(_) => "an array",
        Value::Object(_) => "an object",
    }
}
