//! The shipped guide and the tool routing table. The routing expectations originate from the
//! TypeScript capture; the guide tracks the current behavior.

use sangkar_core::instructions::{INSTRUCTIONS_TEXT, TOOL_NAMES, next_tools_for};

/// The byte count of `sangkar-core/assets/INSTRUCTIONS.md`, which `INSTRUCTIONS_TEXT` embeds,
/// trailing newline included. Pinned as a literal so an edit to either side fails the build.
const INSTRUCTIONS_BYTES: usize = 7131;

/// The same text counted in characters. A byte count alone would accept a swap of a two-byte dash
/// for two ASCII bytes; the pair of pins closes the cheap way to keep the byte count and lose the
/// guide.
const INSTRUCTIONS_CHARS: usize = 7131;

#[test]
fn the_guide_embeds_the_pinned_bytes() {
    assert_eq!(INSTRUCTIONS_TEXT.len(), INSTRUCTIONS_BYTES);
    assert_eq!(
        INSTRUCTIONS_TEXT.chars().count(),
        INSTRUCTIONS_CHARS,
        "INSTRUCTIONS_TEXT has the pinned byte count but not the pinned character count"
    );
}

#[test]
fn the_guide_is_the_published_text_and_nothing_else() {
    // The TypeScript constant is the same text with the trailing newline trimmed
    // (`tests/instructions.test.ts` calls `.trimEnd()`), so the include carries exactly one
    // newline at the end and the guide opens on its title.
    assert!(
        INSTRUCTIONS_TEXT.starts_with("# Using the graph: five rules, seven tools"),
        "the guide starts with its title"
    );
    assert!(
        INSTRUCTIONS_TEXT.ends_with("`expand` and `index`.\n"),
        "the guide ends with its closing sentence and one newline"
    );
    assert_eq!(
        INSTRUCTIONS_TEXT.trim_end(),
        &INSTRUCTIONS_TEXT[..INSTRUCTIONS_BYTES - 1],
        "exactly one byte is trailing whitespace"
    );
}

#[test]
fn the_seven_tools_are_the_published_surface_in_order() {
    assert_eq!(
        TOOL_NAMES,
        [
            "status", "summary", "trace", "search", "impact", "expand", "index"
        ]
    );
}

#[test]
fn next_tools_routes_each_of_the_seven_tools() {
    // Element by element, in the order `src/shared/instructions.ts` declares them: an envelope that
    // reordered or dropped a suggestion would be a different routing promise.
    assert_eq!(next_tools_for("status"), ["summary", "search"]);
    assert_eq!(next_tools_for("summary"), ["impact", "trace", "expand"]);
    assert_eq!(next_tools_for("trace"), ["expand"]);
    assert_eq!(next_tools_for("search"), ["trace", "expand"]);
    assert_eq!(next_tools_for("impact"), ["trace", "expand"]);
    assert_eq!(next_tools_for("expand"), ["trace"]);
    assert_eq!(next_tools_for("index"), ["status"]);
}

#[test]
fn every_tool_routes_within_the_surface_and_never_to_itself() {
    let surface: Vec<&str> = TOOL_NAMES.to_vec();
    for tool in TOOL_NAMES {
        let next = next_tools_for(tool);
        // A tool added to `TOOL_NAMES` without a route would arrive here as an empty list, which is
        // the case the TypeScript's exhaustive `Record<ToolName, …>` makes a type error.
        assert!(!next.is_empty(), "{tool} suggests nothing");
        let outside: Vec<&String> = next
            .iter()
            .filter(|suggestion| !surface.contains(&suggestion.as_str()))
            .collect();
        assert!(
            outside.is_empty(),
            "{tool} names tools outside the surface: {outside:?}"
        );
        assert!(
            !next.iter().any(|suggestion| suggestion == tool),
            "{tool} suggests itself"
        );
    }
}

#[test]
fn index_is_the_follow_up_after_a_repair() {
    assert_eq!(next_tools_for("index"), ["status"]);
}

#[test]
fn a_tool_outside_the_surface_gets_no_suggestion_rather_than_a_guess() {
    for unknown in ["", "index_repository", "Status", "status ", "summar"] {
        assert_eq!(
            next_tools_for(unknown),
            Vec::<String>::new(),
            "{unknown:?} is not a published tool"
        );
    }
}

#[test]
fn every_call_returns_a_fresh_vector_so_one_envelope_cannot_mutate_the_table() {
    let mut first = next_tools_for("summary");
    first.push("index".to_owned());
    first.clear();
    assert_eq!(next_tools_for("summary"), ["impact", "trace", "expand"]);
}

#[test]
fn the_guide_names_no_retired_wire_field() {
    // `next_tools` and `read_status.decisive` are not on the wire after the cutover, so the guide
    // may not teach a reader to decode either of them.
    for retired in ["next_tools", "decisive"] {
        assert!(
            !INSTRUCTIONS_TEXT.contains(retired),
            "the guide still names the retired field `{retired}`"
        );
    }
}

#[test]
fn the_guide_judges_exactness_from_freshness_coverage_totals_and_truncation() {
    for field in [
        "`read_status.stale`",
        "`coverage.complete`",
        "`coverage.unresolved_edges`",
        "`totals.total_relation`",
        "`truncated`",
        "`truncation_reason`",
        "`eq` is exact",
        "`gte` is a lower bound",
    ] {
        assert!(INSTRUCTIONS_TEXT.contains(field), "guide omits {field}");
    }
}

#[test]
fn the_guide_states_each_useful_tool_chain() {
    // Each chain is one sentence the agent can act on; the guide is the only place it is published
    // now that responses stop carrying routing hints.
    for chain in [
        "Call `status` when freshness or coverage decides the claim.",
        "pass `scope: area` and the path as `target`",
        "Without a name yet, call `search`.",
        "Then call `trace` with one `query`",
        "Run `impact` before editing and before merging",
        "pass it back as `cursor`",
        "Call `index` only when `status` says the graph is broken",
    ] {
        assert!(
            INSTRUCTIONS_TEXT.contains(chain),
            "guide omits the chain: {chain}"
        );
    }
}

#[test]
fn the_guide_keeps_index_a_repair_and_source_verification() {
    assert!(INSTRUCTIONS_TEXT.contains("Do not use `index` as a query."));
    assert!(INSTRUCTIONS_TEXT.contains("Read the file with your own"));
    assert!(INSTRUCTIONS_TEXT.contains("Its top-level `coverage` is not graph"));
}

#[test]
fn the_guide_does_not_grant_absence_from_a_stale_or_partial_answer() {
    assert!(INSTRUCTIONS_TEXT.contains("Claim \"none exists\" only from `eq`"));
    assert!(INSTRUCTIONS_TEXT.contains("Do not claim absence from a stale or partial answer."));
}
