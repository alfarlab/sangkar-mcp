//! The default TOON rendering, the `--json` JSON rendering, and the exit-code mapping: everything the
//! two surfaces say about an envelope once a handler has produced it, in one place so the CLI and
//! the MCP answer cannot disagree about the bytes.
//!
//! Ported from `src/shared/cli/render.ts`. TOON is the default because an agent pays for the tokens
//! of every answer; `--json` stays one-line JSON for a caller that parses stdout. The encoder is
//! `serde_toon_format` 0.2.0, whose defaults (`Spaces(2)`, `Comma`) the Phase 0 spike proved render
//! every envelope byte-identically to `@toon-format/toon` 4.4.0 (`rust/spikes/toon/DECISION.md`).
//!
//! Byte discipline is the contract: [`render_json`] ends in exactly one newline, [`mcp_text`] ends
//! in none, and a stray newline on either is a failure rather than a formatting preference.
//!
//! # The wire projection
//!
//! Every rendering goes through [`project`], which serialises the envelope and hands the value to
//! `sangkar_core::envelope::wire_value`, so JSON, TOON and MCP text carry the same fields in the
//! same order. The in-process [`Envelope`] is untouched: budgeting and recording read it as typed.
//! On the wire, null or empty envelope keys are omitted, `read_status.decisive` and the top-level
//! `next_tools` are withdrawn, and the `index` tool's `coverage` is written as `null`. The tool is
//! named by the caller from the registry, never inferred from the payload.

pub use sangkar_core::envelope::INDEX_TOOL;
use sangkar_core::envelope::{Envelope, Status, wire_value};
use sangkar_core::errors::AppError;
use serde::Serialize;
use serde_json::Value;

/// The code a caller returns when the envelope says the run failed.
pub const EXIT_FAILURE: i32 = 1;

/// The code for the argv or config refusal that happens before there is an envelope to read; it is
/// returned by the argument layer, never derived from a status.
pub const EXIT_USAGE: i32 = 2;

/// The envelope as the wire carries it, with its keys in the envelope's own order.
///
/// The wire rules live in one place, `sangkar_core::envelope::wire_value`; this only serialises
/// the typed envelope so the CLI and MCP surfaces cannot disagree about what is omitted.
fn project<T: Serialize>(envelope: &Envelope<T>, tool: &str) -> Result<Value, AppError> {
    let mut wire = serde_json::to_value(envelope).map_err(|error| {
        AppError::internal(format!("the envelope could not be rendered: {error}"))
    })?;
    wire_value(&mut wire, tool);
    Ok(wire)
}

/// The envelope as one line of compact JSON plus a terminating newline: the `--json` rendering, and
/// the shape a caller that captures stdout can parse without knowing TOON.
///
/// Key order is the envelope's own declaration order and every payload object keeps the order its
/// handler wrote (`preserve_order`).
pub fn render_json<T: Serialize>(envelope: &Envelope<T>, tool: &str) -> Result<String, AppError> {
    let mut line = serde_json::to_string(&project(envelope, tool)?).map_err(|error| {
        AppError::internal(format!(
            "the envelope could not be rendered as JSON: {error}"
        ))
    })?;
    line.push('\n');
    Ok(line)
}

/// The default rendering: the envelope as TOON (`Token-Oriented Object Notation`) plus a terminating
/// newline. TOON spells the same JSON data model in fewer tokens, which is what an agent pays for on
/// every answer, and a decoder turns it back into the same data — with one exception: TOON writes a
/// whole-valued `f64` as an integer (`1.0` renders as `1`), so a decoder reads it back as an integer.
/// `serde_toon_format` trims the fraction, and the reference `@toon-format/toon` encoder writes the
/// same bytes, since JavaScript's one number type prints `1.0` as `1`; the Phase 0 spike compared the
/// two byte for byte on that basis (`rust/spikes/toon/DECISION.md`). A caller comparing this surface
/// against `--json` must therefore compare numbers by value, never as `serde_json::Value`: `search`'s
/// `instability: 1.0` is the first field to carry a whole-valued float, and `search --detail ranking`
/// is where it shows.
pub fn render_toon<T: Serialize>(envelope: &Envelope<T>, tool: &str) -> Result<String, AppError> {
    let mut rendered = serde_toon::to_string(&project(envelope, tool)?).map_err(|error| {
        AppError::internal(format!(
            "the envelope could not be rendered as TOON: {error}"
        ))
    })?;
    rendered.push('\n');
    Ok(rendered)
}

/// One envelope, in whichever of the two forms the caller asked for. The only place a CLI rendering
/// is chosen, so `--json` cannot mean one thing for the tool commands and another for `mcp`.
pub fn render_output<T: Serialize>(
    envelope: &Envelope<T>,
    tool: &str,
    json: bool,
) -> Result<String, AppError> {
    if json {
        render_json(envelope, tool)
    } else {
        render_toon(envelope, tool)
    }
}

/// The MCP `tools/call` text: the same choice without the trailing newline, because a protocol result
/// is a string field rather than a line stream and the JSON it replaces never ended in one.
pub fn mcp_text<T: Serialize>(
    envelope: &Envelope<T>,
    tool: &str,
    json: bool,
) -> Result<String, AppError> {
    let wire = project(envelope, tool)?;
    if json {
        serde_json::to_string(&wire).map_err(|error| {
            AppError::internal(format!(
                "the envelope could not be rendered as JSON: {error}"
            ))
        })
    } else {
        serde_toon::to_string(&wire).map_err(|error| {
            AppError::internal(format!(
                "the envelope could not be rendered as TOON: {error}"
            ))
        })
    }
}

/// One payload as TOON, without a terminating newline: the dashboard's Output toggle shows the same
/// value its JSON tab spells, so the two cannot disagree about what the tool answered.
pub fn payload_toon<T: Serialize>(payload: &T) -> Result<String, AppError> {
    serde_toon::to_string(payload).map_err(|error| {
        AppError::internal(format!(
            "the payload could not be rendered as TOON: {error}"
        ))
    })
}

/// The process code an envelope earns: a positive or negative answer is 0, the two failures are not.
#[must_use]
pub fn exit_code_of<T>(envelope: &Envelope<T>) -> i32 {
    match envelope.status {
        Status::Error | Status::Bootstrapping => EXIT_FAILURE,
        Status::Ok | Status::Ambiguous | Status::NotFound => 0,
    }
}
