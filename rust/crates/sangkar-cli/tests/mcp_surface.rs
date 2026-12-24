//! The MCP surface against the recorded session: `tools/list` field for field, every failure in
//! band, and stdout carrying nothing but one JSON object per response.
//!
//! The oracle is `rust/tests/vectors/` — the frames `@modelcontextprotocol/sdk` really sent and the
//! answers this repository's TypeScript server really gave (`mcp_session.ndjson`, recorded by
//! TASK-011; `mcp_session_ts_only.json`, its answer half). Neither file is edited by this test: a
//! replay that rewrote its own oracle would prove nothing.
//!
//! Two things shape the assertions:
//!
//! - **`rmcp` dispatches concurrently**, so arrival order is not request order (the decision in
//!   `rust/spikes/mcp/DECISION.md` measured ids `1,5,3,2,4`). Every comparison here is keyed by the
//!   JSON-RPC `id`, which is the only thing a conforming client may rely on.
//! - **the recording was taken on a temp data dir**, so the one answer that embeds a path
//!   (`status` before the first publish) is compared with the recording's path substituted for this
//!   run's. Everything else is byte-identical but the handshake's `serverInfo.version`, which is the
//!   version this binary was built as and so moves with every release.
//!
//! The server runs as a real child process with real pipes, because that is the claim: not "the
//! handler returned this string" but "the process put exactly these bytes on stdout".

use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{BufRead, BufReader, Write};
// The signal case is the one that reads a drained `stderr` in this process.
#[cfg(unix)]
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use sangkar_cli::mcp::Surface;
use sangkar_core::config;
use sangkar_core::envelope::{Envelope, wire_value};
use sangkar_core::errors::AppError;
use sangkar_store::migrate::migrate;
use sangkar_store::migrations::schema_version;
use sangkar_store::publish::{begin_write, with_stage};
use sangkar_store::read::context::ToolContext;
use sangkar_tools::registry::{Args, Descriptor, RegisteredTool, TOOLS};
use serde_json::{Map, Value};

#[path = "support/tools_list.rs"]
mod tools_list;

/// The binary this suite drives. Cargo builds it for an integration test of the package that
/// declares it, so the bytes on trial are the ones an installed `sangkar` would run.
const SANGGAR: &str = env!("CARGO_BIN_EXE_sangkar");

/// The path the recording was taken on, as it appears in its `status` answer.
const RECORDED_DATA_DIR: &str = "/tmp/sangkar-parity-mcp-session";

/// A temporary directory that removes itself, so the suite leaves no home, tree or database behind.
struct TempDir(PathBuf);

impl TempDir {
    fn new(label: &str) -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos())
            .unwrap_or(0);
        let unique = format!(
            "sangkar-mcp-{label}-{}-{nanos}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        );
        let path = std::env::temp_dir().join(unique);
        fs::create_dir_all(&path).expect("create the temp directory");
        let path = fs::canonicalize(&path).expect("canonicalise the temp directory");
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// One machine and the tree it serves: a home, a repository that looks indexed, and a data dir.
struct Machine {
    root: TempDir,
    tree: PathBuf,
    data_dir: PathBuf,
}

impl Machine {
    fn new(label: &str) -> Self {
        let root = TempDir::new(label);
        let tree = root.path().join("tree");
        fs::create_dir_all(tree.join(".git")).expect("create the tree");
        let data_dir = root.path().join("data");
        fs::create_dir_all(&data_dir).expect("create the data dir");
        Self {
            root,
            tree,
            data_dir,
        }
    }

    fn home(&self) -> &Path {
        self.root.path()
    }

    /// The environment the server resolves its home and key from: the machine's own, so no test
    /// touches the developer's registry or config.
    fn env(&self, name: &str) -> Option<String> {
        match name {
            "SANGKAR_HOME" | "HOME" => Some(self.home().display().to_string()),
            _ => None,
        }
    }

    /// The two globals every session in this file passes, so no session ever opens the almost-real
    /// `.sangkar/graph.db` a checkout of this repository may be carrying.
    fn globals(&self) -> Vec<String> {
        vec![
            "--repo-root".to_owned(),
            self.tree.display().to_string(),
            "--data-dir".to_owned(),
            self.data_dir.display().to_string(),
        ]
    }

    /// The data dir with the path the recording was taken on, for the one answer that embeds it.
    fn recorded_text(&self, text: &str) -> String {
        text.replace(
            &format!("{RECORDED_DATA_DIR}/graph.db"),
            &self.data_dir.join("graph.db").display().to_string(),
        )
    }

    /// One full session: every byte written, stdin closed, the process waited for.
    fn session(&self, extra_globals: &[&str], stdin: &str) -> Session {
        let mut argv = vec!["mcp".to_owned()];
        argv.extend(self.globals());
        argv.extend(extra_globals.iter().map(|arg| (*arg).to_owned()));
        let mut child = Command::new(SANGGAR)
            .args(&argv)
            .env("SANGKAR_HOME", self.home())
            .env("HOME", self.home())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn the server");
        {
            let mut pipe = child.stdin.take().expect("stdin is piped");
            pipe.write_all(stdin.as_bytes()).expect("write the session");
            // Closed, not flushed: EOF is the client-gone signal this server shuts down on.
        }
        let output = child.wait_with_output().expect("wait for the server");
        Session {
            code: output.status.code(),
            stdout: output.stdout,
            stderr: String::from_utf8(output.stderr).expect("stderr is UTF-8"),
        }
    }

    /// One session on an explicit `--repo-root`/`--data-dir` pair the machine's own globals do not
    /// name, with an environment this test owns entirely: the two home variables, the caller's
    /// variables, and nothing inherited. An inherited `SANGKAR_WORKER_CMD` would make "no worker
    /// was called" untestable, so the child gets no host environment at all.
    fn session_on(
        &self,
        tree: &Path,
        data_dir: &Path,
        extra_globals: &[&str],
        env: &[(&str, &OsStr)],
        stdin: &str,
    ) -> Session {
        let mut argv: Vec<OsString> = vec![
            OsString::from("mcp"),
            OsString::from("--repo-root"),
            tree.as_os_str().to_owned(),
            OsString::from("--data-dir"),
            data_dir.as_os_str().to_owned(),
        ];
        argv.extend(extra_globals.iter().map(|arg| OsString::from(*arg)));
        let mut command = Command::new(SANGGAR);
        command
            .args(&argv)
            .env_clear()
            .env("SANGKAR_HOME", self.home())
            .env("HOME", self.home());
        for (name, value) in env {
            command.env(name, value);
        }
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn the server");
        {
            let mut pipe = child.stdin.take().expect("stdin is piped");
            pipe.write_all(stdin.as_bytes()).expect("write the session");
            // Closed, not flushed: EOF is the client-gone signal this server shuts down on.
        }
        let output = child.wait_with_output().expect("wait for the server");
        Session {
            code: output.status.code(),
            stdout: output.stdout,
            stderr: String::from_utf8(output.stderr).expect("stderr is UTF-8"),
        }
    }
}

/// What one session left behind.
struct Session {
    code: Option<i32>,
    stdout: Vec<u8>,
    stderr: String,
}

impl Session {
    /// The responses, keyed by JSON-RPC `id` — never by arrival order (`rmcp` dispatches
    /// concurrently, which the decision recorded).
    fn answers(&self) -> Map<String, Value> {
        let mut answers = Map::new();
        for frame in self.frames() {
            let id = frame["id"]
                .as_u64()
                .expect("every recorded answer has a numeric id");
            assert!(
                answers.insert(id.to_string(), frame).is_none(),
                "id {id} answered twice"
            );
        }
        answers
    }

    /// The response frames, with the framing rules this suite exists to enforce.
    fn frames(&self) -> Vec<Value> {
        assert!(
            !self.stdout.is_empty(),
            "the session wrote nothing to stdout; stderr was: {}",
            self.stderr
        );
        assert!(
            !self.stdout.contains(&b'\r'),
            "stdout carried a carriage return, which no MCP frame may"
        );
        let text = std::str::from_utf8(&self.stdout).expect("stdout is UTF-8");
        assert!(
            !text.contains("Content-Length"),
            "the transport framed with Content-Length instead of a newline"
        );
        assert!(
            text.ends_with('\n'),
            "stdout did not end on a frame terminator: {:?}",
            &text[text.len().saturating_sub(80)..]
        );
        let body = &text[..text.len() - 1];
        assert!(
            !body.contains("\n\n"),
            "stdout carried a blank line between frames"
        );
        let mut frames = Vec::new();
        for line in text.lines() {
            let frame: Value = serde_json::from_str(line).unwrap_or_else(|error| {
                panic!("a stdout line is not a JSON object ({error}): {line}")
            });
            assert!(
                frame.is_object(),
                "every response is one JSON object, not {frame}"
            );
            assert_eq!(
                frame["jsonrpc"], "2.0",
                "every frame is a JSON-RPC 2.0 message"
            );
            frames.push(frame);
        }
        frames
    }

    fn answer(&self, id: u64) -> Value {
        self.answers()
            .get(&id.to_string())
            .cloned()
            .unwrap_or_else(|| panic!("no answer for id {id}; stderr was: {}", self.stderr))
    }
}

/// The recorded session, split into the frames the client sent and the answers the TypeScript server
/// gave, keyed by id. Both halves come from `rust/tests/vectors/`.
fn recorded() -> (Vec<Value>, Map<String, Value>) {
    let vectors = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("tests")
        .join("vectors");
    let session =
        fs::read_to_string(vectors.join("mcp_session.ndjson")).expect("read the recorded session");
    let mut sent = Vec::new();
    let mut tc_only = Map::new();
    for line in session.lines().filter(|line| !line.trim().is_empty()) {
        let record: Value = serde_json::from_str(line).expect("a recorded line");
        let raw = record["raw"].as_str().expect("a recorded frame");
        if record["dir"] == "c2s" {
            sent.push(serde_json::from_str(raw).expect("a client frame"));
        }
    }
    // The answer half, read from the file that holds nothing but the TypeScript server's frames.
    let answers = fs::read_to_string(vectors.join("mcp_session_ts_only.json"))
        .expect("read the TypeScript answers");
    let answers: Value = serde_json::from_str(&answers).expect("a JSON document");
    for response in answers["responses"]
        .as_array()
        .expect("the recorded answers")
    {
        tc_only.insert(
            response["id"].as_u64().expect("a numeric id").to_string(),
            serde_json::from_str(response["raw"].as_str().expect("a frame"))
                .expect("a JSON-RPC frame"),
        );
    }
    (sent, tc_only)
}

/// A recorded TOON envelope normalised through the shared wire projection: the recording was
/// captured before nulls, empty skip lists and the two aliases were withdrawn. Re-serialising the
/// projected value makes the comparison byte for byte against what this surface writes.
fn recorded_without_aliases(text: &str) -> String {
    let mut envelope: Value = serde_toon::from_str(text).expect("a recorded TOON envelope");
    wire_value(&mut envelope, "status");
    serde_toon::to_string(&envelope).expect("the envelope reserialises")
}

/// The recorded session as the bytes a client writes: one frame per line, in the recorded order.
fn recorded_stdin(sent: &[Value]) -> String {
    let mut stdin = String::new();
    for frame in sent {
        stdin.push_str(&serde_json::to_string(frame).expect("a client frame serialises"));
        stdin.push('\n');
    }
    stdin
}

/// Publishes one generation the way the worker does — a stage, `migrate`, one batch writing the
/// generation row plus the `meta` keys a reader reads back, then `with_stage`'s seal and rename over
/// the live file. `project_root` is the tree the answer will claim to serve, so the identity guard
/// has something to compare.
fn publish(live: &Path, generation: &str, project_root: &Path) {
    with_stage(live, false, |staged| {
        let mut scope = begin_write(&staged.path)?;
        migrate(scope.conn_mut().connection_mut())?;
        let sql = format!(
            "INSERT OR REPLACE INTO generation \
               (id, seq, published_at, base_commit, worktree_dirty, files_indexed, nodes, edges, \
                duration_ms, mode, status) \
             VALUES ('{generation}', 1, '2026-11-19T09:00:00.000Z', NULL, 0, 0, 0, 0, 12, \
                'full', 'ok');\
             INSERT OR REPLACE INTO meta (key, value) VALUES ('generation', '{generation}');\
             INSERT OR REPLACE INTO meta (key, value) VALUES ('project_name', 'mcp-fixture');\
             INSERT OR REPLACE INTO meta (key, value) VALUES ('project_root', '{}');\
             INSERT OR REPLACE INTO meta (key, value) VALUES ('schema_version', '{}');",
            project_root.display(),
            schema_version(),
        );
        scope.transaction(|tx| {
            tx.execute_batch(&sql)
                .map_err(|error| AppError::internal(format!("writing {generation}: {error}")))
        })?;
        scope.close()
    })
    .expect("publish a generation");
}

#[test]
fn the_replayed_tools_list_equals_the_typescript_capture_field_by_field() {
    let machine = Machine::new("tools-list");
    let (sent, recorded) = recorded();
    let session = machine.session(&[], &recorded_stdin(&sent));
    assert_eq!(
        session.code,
        Some(0),
        "a session that ends on stdin EOF exits 0; stderr was: {}",
        session.stderr
    );

    let ours = session.answer(2);
    let theirs = recorded["2"].clone();
    let (ours, theirs) = (&ours["result"], &theirs["result"]);
    let expected = Value::Array(tools_list::with_detail_additions(
        theirs["tools"]
            .as_array()
            .expect("the recorded tools array"),
    ));

    // Field for field, as parsed JSON: the members, their values and their nesting.
    assert_eq!(
        ours["tools"], expected,
        "the published tools differ from the recorded surface"
    );
    // And as one serialisation, so a re-ordered key inside a schema is a failure too: `serde_json`'s
    // `preserve_order` feature is what keeps the manifest's declaration order on the wire.
    assert_eq!(
        serde_json::to_string(&ours["tools"]).expect("a serialisation"),
        serde_json::to_string(&expected).expect("a serialisation"),
        "the tools parse equal but do not serialise identically"
    );
    assert_eq!(
        ours["tools"].as_array().map(Vec::len),
        Some(TOOLS.len()),
        "the surface publishes every registered tool"
    );
}

#[test]
fn the_handshake_reports_this_process_and_the_published_guide() {
    let machine = Machine::new("handshake");
    let (sent, recorded) = recorded();
    let session = machine.session(&[], &recorded_stdin(&sent));
    let ours = session.answer(1);
    let ours = &ours["result"];
    let theirs = recorded["1"].clone();
    let theirs = &theirs["result"];

    assert_eq!(ours["protocolVersion"], theirs["protocolVersion"]);
    assert_eq!(ours["capabilities"], theirs["capabilities"]);
    assert_eq!(ours["capabilities"]["tools"], Value::Object(Map::new()));
    // Every key of `serverInfo` but `version` is the recording's. The version is this build's and it
    // moves with every release, so the recording's one is substituted before the comparison: an
    // extra or missing key still fails, which skipping the field outright would not catch.
    let mut recorded_info = theirs["serverInfo"]
        .as_object()
        .expect("the recording's serverInfo is an object")
        .clone();
    recorded_info.insert(
        "version".to_owned(),
        Value::String(env!("CARGO_PKG_VERSION").to_owned()),
    );
    assert_eq!(ours["serverInfo"], Value::Object(recorded_info));
    assert_eq!(ours["serverInfo"]["name"], "sangkar");
    assert_eq!(
        ours["serverInfo"]["version"],
        env!("CARGO_PKG_VERSION"),
        "the handshake must report the version this binary was built as"
    );
    // The guide, byte for byte: the only long string this surface publishes.
    assert_eq!(
        ours["instructions"],
        Value::from(sangkar_core::instructions::INSTRUCTIONS_TEXT.trim_end()),
        "the instructions text differs from the published guide"
    );
}

#[test]
fn an_unknown_flag_is_a_usage_refusal_with_nothing_on_stdout() {
    let machine = Machine::new("usage");
    let session = machine.session(&["--mode", "fast"], "");
    assert_eq!(
        session.code,
        Some(2),
        "a verb that takes no argument refuses one"
    );
    assert!(
        session.stdout.is_empty(),
        "a refusal writes no byte to stdout: {:?}",
        String::from_utf8_lossy(&session.stdout)
    );
    assert!(
        session.stderr.contains("takes no arguments"),
        "the refusal names the reason: {}",
        session.stderr
    );
    assert!(
        session.stderr.contains("usage: sangkar mcp"),
        "the refusal shows the block: {}",
        session.stderr
    );
}

#[test]
fn stdout_carries_one_json_object_per_response_and_no_other_bytes() {
    let machine = Machine::new("stdout");
    let (sent, _) = recorded();
    let session = machine.session(&[], &recorded_stdin(&sent));

    // The whole claim: the bytes are exactly the frames, each terminated by one newline, and the
    // count matches the client's requests that expected an answer (the `notifications/initialized`
    // frame expects none).
    let requests = sent.iter().filter(|frame| frame["id"].is_u64()).count();
    let frames = session.frames();
    assert_eq!(frames.len(), requests, "one frame per request, and no more");
    let expected: usize = frames
        .iter()
        .map(|frame| {
            serde_json::to_string(frame)
                .expect("a frame serialises")
                .len()
                + 1
        })
        .sum();
    assert_eq!(
        session.stdout.len(),
        expected,
        "every byte on stdout belongs to a frame or its terminator"
    );
    assert_eq!(session.code, Some(0), "stderr was: {}", session.stderr);
}

#[test]
fn an_invalid_argument_is_the_recorded_in_band_error_envelope() {
    let machine = Machine::new("invalid-argument");
    let (sent, recorded) = recorded();
    let session = machine.session(&[], &recorded_stdin(&sent));

    // The recorded id 4: `status` with a string `budget`. A manifest refusal, so the answer comes
    // from the boundary spec — and it is a JSON-RPC *result* with `isError`, never a protocol error.
    let answer = session.answer(4);
    assert!(
        answer.get("error").is_none(),
        "a refused argument must not be a JSON-RPC error: {answer}"
    );
    let result = &answer["result"];
    assert_eq!(result["isError"], Value::Bool(true));
    assert!(
        result.get("structuredContent").is_none(),
        "the envelope is the only content: {result}"
    );
    let content = result["content"]
        .as_array()
        .expect("one content block per answer");
    assert_eq!(content.len(), 1, "exactly one text block");
    assert_eq!(content[0]["type"], "text");
    let text = content[0]["text"].as_str().expect("the text block");
    assert!(
        !text.ends_with('\n'),
        "an MCP text block carries no trailing newline"
    );
    assert_eq!(
        text,
        recorded_without_aliases(
            recorded["4"]["result"]["content"][0]["text"]
                .as_str()
                .expect("the recorded text"),
        ),
        "the refusal's envelope differs from the recorded one"
    );
    assert!(text.contains("code: internal"));
    assert!(text.contains("must be an integer"));
}

#[test]
fn an_absent_graph_is_a_bootstrapping_envelope_in_band() {
    let machine = Machine::new("absent");
    let (sent, recorded) = recorded();
    let session = machine.session(&[], &recorded_stdin(&sent));

    // The recorded id 3: `status` on a data dir with no graph. The summary embeds the path, so the
    // recording's own data dir is substituted before the comparison; every other byte is the same.
    let answer = session.answer(3);
    assert!(answer.get("error").is_none());
    let result = &answer["result"];
    assert_eq!(
        result["isError"],
        Value::Bool(true),
        "bootstrapping is a failure"
    );
    let text = result["content"][0]["text"]
        .as_str()
        .expect("the text block");
    let recorded = recorded_without_aliases(
        recorded["3"]["result"]["content"][0]["text"]
            .as_str()
            .expect("the recorded text"),
    );
    let recorded = machine.recorded_text(&recorded);

    // The envelope up to its `error` object is byte-identical, which is the part this surface
    // builds. The error block carries the same three-plus-one lines in a different order here,
    // because `sangkar_core::envelope::bootstrapping` writes `hint` before `retry_after_ms` where
    // the TypeScript's `bootstrapping()` appends the hint last; that is the envelope constructor's
    // order (TASK-025), not this surface's, so the fields are compared as a set and the difference
    // is stated rather than hidden.
    let (ours_head, ours_error) = text.split_once("error:\n").expect("the recorded shape");
    let (recorded_head, recorded_error) =
        recorded.split_once("error:\n").expect("the recorded shape");
    assert_eq!(
        ours_head, recorded_head,
        "the envelope above `error` differs"
    );
    assert_eq!(
        sorted_lines(ours_error),
        sorted_lines(recorded_error),
        "the error block carries different fields"
    );
}

fn sorted_lines(text: &str) -> Vec<&str> {
    let mut lines: Vec<&str> = text.lines().collect();
    lines.sort_unstable();
    lines
}

#[test]
fn an_unknown_tool_is_an_error_envelope_that_names_the_surface() {
    let machine = Machine::new("unknown-tool");
    let stdin = format!(
        "{}\n{}\n",
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"mcp-surface-test","version":"1.0.0"}}}"#,
        r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"nosuchtool","arguments":{}}}"#
    );
    let session = machine.session(&["--json"], &stdin);
    let answer = session.answer(2);
    assert!(
        answer.get("error").is_none(),
        "an unknown tool must not be a JSON-RPC error: {answer}"
    );
    let result = &answer["result"];
    assert_eq!(result["isError"], Value::Bool(true));
    let text = result["content"][0]["text"]
        .as_str()
        .expect("the text block");
    // `--json`: the answer text is the JSON envelope, and it is still one object with no newline.
    let envelope: Value = serde_json::from_str(text).expect("the JSON envelope");
    assert_eq!(envelope["status"], "error");
    assert_eq!(envelope["error"]["code"], "not_found");
    assert_eq!(envelope["read_status"]["stale"], Value::Bool(true));
    assert!(envelope["read_status"].get("decisive").is_none());
    assert_eq!(envelope["coverage"]["complete"], Value::Bool(false));
    assert!(envelope.get("next_tools").is_none());
    let hint = envelope["error"]["hint"].as_str().expect("the hint");
    for tool in &TOOLS {
        assert!(
            hint.contains(tool.name),
            "the hint names `{}`: {hint}",
            tool.name
        );
    }
}

#[test]
fn a_refused_cursor_is_the_handlers_own_envelope() {
    let machine = Machine::new("cursor");
    publish(
        &machine.data_dir.join("graph.db"),
        "g-cursor01",
        &machine.tree,
    );
    let stdin = format!(
        "{}\n{}\n",
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"mcp-surface-test","version":"1.0.0"}}}"#,
        r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"trace","arguments":{"query":"anything","cursor":"not-a-token"}}}"#
    );
    let session = machine.session(&["--json"], &stdin);
    let answer = session.answer(2);
    assert!(
        answer.get("error").is_none(),
        "a refused cursor must not be a JSON-RPC error: {answer}"
    );
    let result = &answer["result"];
    assert_eq!(result["isError"], Value::Bool(true));
    let envelope: Value = serde_json::from_str(
        result["content"][0]["text"]
            .as_str()
            .expect("the text block"),
    )
    .expect("the JSON envelope");
    assert_eq!(envelope["status"], "error");
    assert_eq!(envelope["error"]["code"], "cursor_invalid");
    // The handler answered, so the envelope carries the graph it read and the route's own promise.
    assert_eq!(envelope["read_status"]["generation"], "g-cursor01");
    assert_eq!(envelope["read_status"]["stale"], Value::Bool(false));
    assert!(envelope["read_status"].get("decisive").is_none());
    assert!(envelope.get("next_tools").is_none());
}

#[test]
fn the_answer_is_toon_by_default_and_json_with_the_global() {
    let machine = Machine::new("answer-form");
    publish(
        &machine.data_dir.join("graph.db"),
        "g-form0001",
        &machine.tree,
    );
    let call = r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"status","arguments":{}}}"#;
    let initialize = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"mcp-surface-test","version":"1.0.0"}}}"#;
    let stdin = format!("{initialize}\n{call}\n");

    let toon = machine.session(&[], &stdin);
    let toon_text = toon.answer(2)["result"]["content"][0]["text"]
        .as_str()
        .expect("the text block")
        .to_owned();
    assert_eq!(
        toon.answer(2)["result"]["isError"],
        Value::Bool(false),
        "a published graph answers: {}",
        toon.stderr
    );
    assert!(
        toon_text.starts_with("status: ok"),
        "the default answer is TOON: {toon_text}"
    );

    let json = machine.session(&["--json"], &stdin);
    let json_text = json.answer(2)["result"]["content"][0]["text"]
        .as_str()
        .expect("the text block")
        .to_owned();
    let envelope: Value = serde_json::from_str(&json_text).expect("the JSON envelope");
    assert_eq!(envelope["status"], "ok");
    assert_eq!(envelope["read_status"]["generation"], "g-form0001");
    assert!(
        !json_text.ends_with('\n'),
        "an MCP text block carries no trailing newline"
    );
}

/// One `tools/call` frame, after the initialize frame every session in this file sends first.
fn tool_call(id: u64, name: &str, arguments: &str) -> String {
    format!(
        r#"{{"jsonrpc":"2.0","id":{id},"method":"tools/call","params":{{"name":"{name}","arguments":{arguments}}}}}"#
    )
}

/// The stdin of a session: initialize, then each call in order, one frame per line.
fn session_frames(calls: &[String]) -> String {
    let initialize = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"mcp-surface-test","version":"1.0.0"}}}"#;
    let mut stdin = format!("{initialize}\n");
    for call in calls {
        stdin.push_str(call);
        stdin.push('\n');
    }
    stdin
}

/// An envelope with the per-process values removed: `read_status.stale_checked_at` is the wall clock
/// of the call, and the `health` counters are this process's own timings and cache, so two sessions
/// over one graph never carry the same values for them.
fn without_clock(mut envelope: Value) -> Value {
    if let Some(Value::Object(read_status)) = envelope.get_mut("read_status") {
        read_status.shift_remove("stale_checked_at");
    }
    if let Some(Value::Object(health)) = envelope.pointer_mut("/payload/health") {
        health.shift_remove("last_publish_ms");
        health.shift_remove("statement_cache_entries");
    }
    envelope
}

/// The text block of one answer, the form a client parses.
fn text_of(answer: &Value) -> String {
    answer["result"]["content"][0]["text"]
        .as_str()
        .expect("the text block")
        .to_owned()
}

/// Indexes `machine.tree` through the real binary as JSON and returns the one envelope line.
fn index_tree(machine: &Machine) -> Value {
    fs::create_dir_all(machine.tree.join("src")).expect("create the source dir");
    fs::write(
        machine.tree.join("src").join("lib.rs"),
        "pub fn alpha(x: u32) -> u32 {\n    beta(x)\n}\n\npub fn beta(x: u32) -> u32 {\n    x + 1\n}\n",
    )
    .expect("write the source");
    let indexed = Command::new(SANGGAR)
        .args(["index", "--yes", "--json"])
        .args(machine.globals())
        .env_clear()
        .env("SANGKAR_HOME", machine.home())
        .env("HOME", machine.home())
        .output()
        .expect("run index");
    assert!(indexed.status.success(), "index failed");
    let stdout = String::from_utf8(indexed.stdout).expect("UTF-8 stdout");
    serde_json::from_str(stdout.trim_end()).expect("one JSON envelope line")
}

#[test]
fn index_publishes_with_coverage_null_on_the_wire() {
    let machine = Machine::new("index-coverage");
    let indexed = index_tree(&machine);
    assert_eq!(indexed["status"], "ok");
    assert_eq!(
        indexed["coverage"],
        Value::Null,
        "index makes no coverage claim"
    );
    assert!(indexed.get("next_tools").is_none());
    assert!(indexed["read_status"].get("decisive").is_none());
}

#[test]
fn an_unregistered_linked_worktree_answers_only_from_its_own_index() {
    let machine = Machine::new("linked-worktree");
    // Git and the public registry use plain paths even when canonicalize adds a Windows prefix.
    let main_root = sangkar_core::paths::strip_verbatim(&machine.tree);
    let git = |root: &Path, args: &[&str]| {
        let output = Command::new("git")
            .args([
                "-c",
                "user.name=Fixture",
                "-c",
                "user.email=fixture@example.org",
            ])
            .args(args)
            .current_dir(root)
            .env("HOME", machine.home())
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .output()
            .expect("run git");
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    };
    git(&main_root, &["init", "-b", "main"]);
    fs::create_dir_all(main_root.join("src")).unwrap();
    fs::write(main_root.join("src/lib.rs"), "pub fn main_only() {}\n").unwrap();
    git(&main_root, &["add", "src/lib.rs"]);
    git(&main_root, &["commit", "-m", "main"]);
    let main_commit = git(&main_root, &["rev-parse", "HEAD"]);

    // Same basename makes an accidental basename fallback return the main checkout.
    let worktree = main_root.with_file_name("linked checkout").join("tree");
    fs::create_dir_all(worktree.parent().unwrap()).unwrap();
    let worktree_path = worktree.to_str().unwrap();
    git(
        &main_root,
        &["worktree", "add", "-b", "feature", worktree_path],
    );
    fs::write(worktree.join("src/lib.rs"), "pub fn worktree_only() {}\n").unwrap();
    git(&worktree, &["commit", "-am", "linked checkout"]);
    let linked_commit = git(&worktree, &["rev-parse", "HEAD"]);

    let index = |root: &Path| {
        let mut command = Command::new(SANGGAR);
        command.args(["index", "--json", "--repo-root"]).arg(root);
        if root == main_root {
            command.arg("--data-dir").arg(&machine.data_dir);
        } else {
            command.arg("--no-register");
        }
        let result = command
            .env("HOME", machine.home())
            .env("SANGKAR_HOME", machine.home())
            .env("SANGKAR_TELEMETRY", "off")
            .output()
            .expect("run sangkar index");
        assert!(result.status.success(), "index failed: {result:?}");
    };
    index(&main_root);
    let unrelated = main_root.with_file_name("unrelated").join("tree");
    fs::create_dir_all(&unrelated).unwrap();
    // An actual gitfile does not make another directory a member of the worktree family.
    fs::copy(worktree.join(".git"), unrelated.join(".git")).unwrap();
    let unrelated_status = serde_json::json!({"repo": unrelated}).to_string();
    let worktree_status = serde_json::json!({"repo": worktree_path}).to_string();
    let worktree_search =
        |symbol| serde_json::json!({"repo": worktree_path, "query": symbol}).to_string();
    let calls = session_frames(&[
        tool_call(2, "status", &worktree_status),
        tool_call(3, "search", &worktree_search("worktree_only")),
        tool_call(4, "search", &worktree_search("main_only")),
        tool_call(5, "status", r#"{"repo":"tree"}"#),
        tool_call(6, "status", &unrelated_status),
    ]);
    let cold = machine.session(&["--json"], &calls);
    let envelope = |session: &Session, id| -> Value {
        serde_json::from_str(&text_of(&session.answer(id))).unwrap()
    };
    for id in [2, 3] {
        let cold_answer = envelope(&cold, id);
        assert_eq!(cold_answer["status"], "bootstrapping", "{cold_answer}");
        assert!(
            cold_answer["summary"]
                .as_str()
                .unwrap()
                .contains(worktree_path)
        );
    }
    let main = envelope(&cold, 5);
    assert_eq!(main["status"], "ok", "{main}");
    assert_eq!(
        main["payload"]["project"]["root"],
        main_root.to_str().unwrap()
    );
    assert_eq!(main["payload"]["project"]["branch"], "main");
    assert_eq!(main["payload"]["project"]["commit"], main_commit);
    let unrelated = envelope(&cold, 6);
    assert_eq!(unrelated["error"]["code"], "not_found", "{unrelated}");

    index(&worktree);
    let warm = machine.session(&["--json"], &calls);
    let status = envelope(&warm, 2);
    assert_eq!(status["status"], "ok", "{status}");
    assert_eq!(status["payload"]["project"]["root"], worktree_path);
    assert_eq!(status["payload"]["project"]["branch"], "feature");
    assert_eq!(status["payload"]["project"]["commit"], linked_commit);
    let found = envelope(&warm, 3);
    assert_eq!(found["status"], "ok", "{found}");
    assert!(
        found["payload"]["results"][0]["qn"]
            .as_str()
            .unwrap()
            .ends_with("worktree_only")
    );
    let absent = envelope(&warm, 4);
    assert_eq!(absent["status"], "not_found", "{absent}");
    assert_eq!(absent["payload"]["results"], serde_json::json!([]));
    let registry: Value =
        serde_json::from_slice(&fs::read(machine.home().join("sangkar.json")).unwrap()).unwrap();
    assert_eq!(registry["repos"], serde_json::json!([main_root]));
}

// -------------------------------------------------------------------------------------------
// Explicit routing on a real linked worktree: a cold read leaves no graph, an external publish is
// the barrier that makes the same pair answer, and a graph recorded elsewhere is refused.
// -------------------------------------------------------------------------------------------

/// The one file both checkouts carry, one only the primary carries, and one only the worktree
/// carries. Each symbol is a single token for the reason `binary_smoke.rs` states: the index
/// echoes the caller's phrase, so a name that tokenises onto another row could answer a question
/// about a row it does not describe.
const SHARED_FILE: &str = "src/shared.py";
const SHARED_SOURCE: &str = "def sharedanchor():\n    return 1\n";
const PRIMARY_FILE: &str = "src/primary_side.py";
const PRIMARY_SOURCE: &str = "def primaryanchor():\n    return 2\n";
const WORKTREE_FILE: &str = "src/worktree_side.py";
const WORKTREE_SOURCE: &str = "def worktreeanchor():\n    return 3\n";
const FOREIGN_FILE: &str = "src/foreign_side.py";
const FOREIGN_SOURCE: &str = "def foreignanchor():\n    return 4\n";

/// Whether this host has the `git` these fixtures drive, stating the skip when it does not. A
/// linked worktree is not a directory a test can fake: the identity these cases exercise is the
/// one Git recorded, so a host with no Git has nothing for them to say.
fn git_ready(case: &str) -> bool {
    let name = if cfg!(windows) { "git.exe" } else { "git" };
    let found = std::env::var_os("PATH")
        .is_some_and(|path| std::env::split_paths(&path).any(|dir| dir.join(name).is_file()));
    if !found {
        println!(
            "mcp_surface: SKIP {case}: no {name} on this host's PATH; the linked-worktree fixtures \
             need one"
        );
    }
    found
}

/// Runs `git` in `cwd` with a fixed identity, so no developer configuration is read, and with the
/// three variables that would otherwise point a `git -C` at some other repository removed.
fn git(cwd: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .arg("-C")
        .arg(cwd)
        .args([
            "-c",
            "user.name=sangkar",
            "-c",
            "user.email=sangkar@example.invalid",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .env_remove("GIT_DIR")
        .env_remove("GIT_COMMON_DIR")
        .env_remove("GIT_WORK_TREE")
        .output()
        .expect("run git");
    assert!(
        output.status.success(),
        "git {args:?} failed in {}: {}",
        cwd.display(),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout)
        .expect("git stdout is UTF-8")
        .trim()
        .to_owned()
}

/// Writes one source per `(relative path, content)` pair under `tree`.
fn write_sources(tree: &Path, files: &[(&str, &str)]) {
    for (relative, body) in files {
        let path = tree.join(relative);
        fs::create_dir_all(path.parent().expect("a source file has a directory"))
            .expect("create the source's directory");
        fs::write(&path, body).expect("write the source");
    }
}

/// A primary checkout and a detached linked worktree of it, both inside the machine's home so the
/// temp dir that owns them removes itself. The primary's own file is never committed, so the
/// linked worktree cannot carry it; the worktree's file is committed there alone.
fn checkout_pair(machine: &Machine) -> (PathBuf, PathBuf) {
    let primary = machine.home().join("primary");
    fs::create_dir_all(&primary).expect("create the primary checkout");
    git(&primary, &["init", "-q"]);
    git(&primary, &["commit", "-q", "--allow-empty", "-m", "init"]);
    write_sources(
        &primary,
        &[(SHARED_FILE, SHARED_SOURCE), (PRIMARY_FILE, PRIMARY_SOURCE)],
    );
    let worktree = machine.home().join("worktree");
    let spelled = worktree.to_str().expect("a UTF-8 temp path").to_owned();
    git(
        &primary,
        &["worktree", "add", "-q", "--detach", spelled.as_str()],
    );
    write_sources(
        &worktree,
        &[
            (SHARED_FILE, SHARED_SOURCE),
            (WORKTREE_FILE, WORKTREE_SOURCE),
        ],
    );
    git(&worktree, &["add", "-A"]);
    git(&worktree, &["commit", "-q", "-m", "worktree sources"]);
    (primary, worktree)
}

/// One `sangkar index --repo-root <tree> --no-register` run: the external worker these cases
/// publish with, as a child that shares the machine's home. `SANGKAR_WORKER_CMD` is removed from
/// the child's environment so it runs its own worker however the developer's shell is set.
fn publish_externally(machine: &Machine, tree: &Path) {
    let output = Command::new(SANGGAR)
        .arg("index")
        .arg("--repo-root")
        .arg(tree)
        .arg("--no-register")
        .env("SANGKAR_HOME", machine.home())
        .env("HOME", machine.home())
        .env("SANGKAR_TELEMETRY", "off")
        .env_remove("SANGKAR_WORKER_CMD")
        .stdin(Stdio::null())
        .output()
        .expect("run sangkar index");
    assert!(
        output.status.success(),
        "sangkar index on {} failed: {}",
        tree.display(),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        output.stdout.is_empty(),
        "the worker reports on stderr, not stdout: {:?}",
        String::from_utf8_lossy(&output.stdout)
    );
    assert!(
        tree.join(".sangkar").join("graph.db").is_file(),
        "the publish wrote no graph under {}",
        tree.display()
    );
}

/// The CLI's own JSON envelope for one explicit pair: a second reader that proves the MCP session
/// and the CLI answer from the same published graph.
fn cli_status(machine: &Machine, tree: &Path) -> Value {
    let output = Command::new(SANGGAR)
        .arg("status")
        .arg("--repo-root")
        .arg(tree)
        .arg("--data-dir")
        .arg(tree.join(".sangkar"))
        .arg("--json")
        .env("SANGKAR_HOME", machine.home())
        .env("HOME", machine.home())
        .env("SANGKAR_TELEMETRY", "off")
        .output()
        .expect("run sangkar status");
    assert!(
        output.status.success(),
        "sangkar status on {} failed: {}",
        tree.display(),
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).expect("one JSON envelope line")
}

/// A graph's bytes and each SQLite sidecar's, `None` where the file is absent.
fn snapshot(graph: &Path) -> Vec<Option<Vec<u8>>> {
    ["", "-wal", "-shm", "-journal"]
        .iter()
        .map(|suffix| {
            let mut name = graph.as_os_str().to_owned();
            name.push(suffix);
            fs::read(PathBuf::from(name)).ok()
        })
        .collect()
}

/// The machine-level registry at `<SANGKAR_HOME>/sangkar.json`, `None` while no run has written one.
fn registry_snapshot(machine: &Machine) -> Option<Vec<u8>> {
    fs::read(machine.home().join("sangkar.json")).ok()
}

/// Every name a data dir holds, sorted; empty when the dir was never created. The files a reading
/// session must not leave are all in here: a graph, the data dir's `.gitignore`, `write.lock`, a
/// stage or a sidecar.
fn data_dir_entries(data_dir: &Path) -> Vec<String> {
    let Ok(entries) = fs::read_dir(data_dir) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .map(|entry| {
            entry
                .expect("read a directory entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    names.sort();
    names
}

/// The stage files and the write lock a publish would leave behind; a read leaves neither.
fn stage_or_lock(data_dir: &Path) -> Vec<String> {
    data_dir_entries(data_dir)
        .into_iter()
        .filter(|name| name.contains(".stage.") || name == "write.lock")
        .collect()
}

/// The path a publish records as a checkout's root: canonical, with no verbatim prefix.
fn canonical(root: &Path) -> String {
    fs::canonicalize(root)
        .unwrap_or_else(|error| panic!("cannot canonicalize {}: {error}", root.display()))
        .display()
        .to_string()
}

/// The JSON envelope inside one `tools/call` answer of a session.
fn json_envelope(session: &Session, id: u64) -> Value {
    serde_json::from_str(&text_of(&session.answer(id))).expect("a JSON envelope")
}

#[test]
fn a_cold_linked_worktree_answers_bootstrapping_without_creating_a_graph() {
    if !git_ready("the cold linked-target case") {
        return;
    }
    let machine = Machine::new("cold-linked");
    let (primary, worktree) = checkout_pair(&machine);

    // The primary's own graph, published: a read that fell back to the family would answer from it
    // instead of bootstrapping, so its silence is part of what the cold answers prove.
    publish_externally(&machine, &primary);
    let primary_graph = primary.join(".sangkar").join("graph.db");
    let primary_before = snapshot(&primary_graph);
    assert!(
        registry_snapshot(&machine).is_none(),
        "--no-register wrote the machine registry"
    );

    // The linked target, named by its own pair. The worker command is a name no host carries: a
    // read that spawned one would answer the spawn's failure, not `bootstrapping`, and the name
    // has no path separator so a temp directory with a space cannot split it in two.
    let data_dir = worktree.join(".sangkar");
    let absent_worker = format!("sangkar-absent-worker-{}", std::process::id());
    let search = serde_json::json!({ "query": "worktreeanchor" }).to_string();
    let frames = session_frames(&[
        tool_call(2, "status", "{}"),
        tool_call(3, "search", &search),
        tool_call(4, "status", "{}"),
        tool_call(5, "search", &search),
    ]);
    let cold = machine.session_on(
        &worktree,
        &data_dir,
        &["--json"],
        &[
            ("SANGKAR_TELEMETRY", OsStr::new("off")),
            ("SANGKAR_WORKER_CMD", OsStr::new(&absent_worker)),
        ],
        &frames,
    );
    assert_eq!(
        cold.code,
        Some(0),
        "a cold session ends cleanly; stderr was: {}",
        cold.stderr
    );

    for id in [2u64, 3, 4, 5] {
        let answer = cold.answer(id);
        assert!(
            answer.get("error").is_none(),
            "a cold read is a JSON-RPC result, not a protocol error: {answer}"
        );
        assert_eq!(
            answer["result"]["isError"],
            Value::Bool(true),
            "answer {id}"
        );
        let envelope = json_envelope(&cold, id);
        assert_eq!(
            envelope["status"], "bootstrapping",
            "answer {id}: {envelope}"
        );
        assert_eq!(envelope["error"]["code"], "bootstrapping", "answer {id}");
        assert_eq!(
            envelope["read_status"]["stale_reason"], "nothing has been indexed yet",
            "a cold answer names the missing index, not a generation that went stale: {envelope}"
        );
        assert_eq!(
            envelope["read_status"]["generation"], "",
            "a cold answer claims no generation: {envelope}"
        );
        assert_eq!(
            envelope["payload"],
            Value::Null,
            "a cold answer carries no rows: {envelope}"
        );
        assert_eq!(envelope["coverage"]["complete"], Value::Bool(false));
        // The tripwire again, in the answer itself: a read that tried to start the absent worker
        // would answer an `internal` naming it (`could not start the index worker <name> ...`),
        // which no cold envelope does.
        assert!(
            !text_of(&cold.answer(id)).contains("index worker"),
            "a cold read tried to start a worker: {envelope}"
        );
    }
    // The second ask in the same session is the same cold answer: nothing was published between
    // them, and nothing was cached from an earlier generation.
    assert_eq!(text_of(&cold.answer(2)), text_of(&cold.answer(4)));
    assert_eq!(text_of(&cold.answer(3)), text_of(&cold.answer(5)));

    // No worker was called. A spawn would have failed against the absent command and said so on
    // stderr, and the answers above would have been `internal`.
    for line in ["cannot spawn the worker", "index worker failed"] {
        assert!(
            !cold.stderr.contains(line),
            "the cold session tried to run a worker ({line}): {}",
            cold.stderr
        );
    }

    // What the two reads left behind: nothing. No graph, no data dir's `.gitignore`, no lock, no
    // stage — the data dir does not exist at all.
    for name in ["graph.db", ".gitignore", "write.lock"] {
        assert!(
            !data_dir.join(name).exists(),
            "a cold read created {name} in {}",
            data_dir.display()
        );
    }
    assert_eq!(
        data_dir_entries(&data_dir),
        Vec::<String>::new(),
        "a cold read left files in {}",
        data_dir.display()
    );
    assert!(
        registry_snapshot(&machine).is_none(),
        "a cold read wrote the machine registry"
    );
    assert_eq!(
        snapshot(&primary_graph),
        primary_before,
        "a cold read on the linked target wrote the primary's graph"
    );
}

#[test]
fn an_external_publish_makes_the_linked_target_ready_and_isolated() {
    if !git_ready("the publication-barrier case") {
        return;
    }
    let machine = Machine::new("linked-ready");
    let (primary, worktree) = checkout_pair(&machine);
    publish_externally(&machine, &primary);
    let primary_graph = primary.join(".sangkar").join("graph.db");
    let primary_before = snapshot(&primary_graph);
    let registry_before = registry_snapshot(&machine);

    // The barrier: the linked target has no graph, so a read of it can only be cold.
    let worktree_data = worktree.join(".sangkar");
    assert!(
        !worktree_data.join("graph.db").exists(),
        "the fixture published the linked target before the barrier"
    );

    // The external worker publishes — the real CLI, as a child with the same home — and nothing
    // else does.
    publish_externally(&machine, &worktree);
    assert_eq!(
        stage_or_lock(&worktree_data),
        Vec::<String>::new(),
        "the publish left a stage or the write lock behind"
    );
    let published = cli_status(&machine, &worktree);
    assert_eq!(
        published["status"], "ok",
        "the CLI's own read of the new graph: {published}"
    );
    let generation = published["read_status"]["generation"]
        .as_str()
        .expect("a published generation")
        .to_owned();

    // A fresh session on the same explicit pair reads the published graph and only it.
    let worktree_symbol = serde_json::json!({ "query": "worktreeanchor" }).to_string();
    let primary_symbol = serde_json::json!({ "query": "primaryanchor" }).to_string();
    let frames = session_frames(&[
        tool_call(2, "status", "{}"),
        tool_call(3, "search", &worktree_symbol),
        tool_call(4, "search", &primary_symbol),
    ]);
    let ready = machine.session_on(
        &worktree,
        &worktree_data,
        &["--json"],
        &[("SANGKAR_TELEMETRY", OsStr::new("off"))],
        &frames,
    );
    assert_eq!(
        ready.code,
        Some(0),
        "a ready session ends cleanly; stderr was: {}",
        ready.stderr
    );

    let status = json_envelope(&ready, 2);
    assert_eq!(status["status"], "ok", "{status}");
    assert_eq!(status["read_status"]["generation"], generation.as_str());
    assert_eq!(status["read_status"]["stale"], Value::Bool(false));
    assert!(
        status["read_status"]
            .get("stale_reason")
            .is_none_or(Value::is_null),
        "a fresh answer carries no stale_reason: {status}"
    );
    assert_eq!(
        status["payload"]["project"]["root"],
        canonical(&worktree),
        "the answer serves another checkout's graph: {status}"
    );

    let found = json_envelope(&ready, 3);
    assert_eq!(found["status"], "ok", "{found}");
    assert_eq!(found["read_status"]["stale"], Value::Bool(false));
    let rows = found["payload"]["results"]
        .as_array()
        .unwrap_or_else(|| panic!("search answered no results list: {found}"));
    assert!(
        rows.iter().any(|row| row["file"] == WORKTREE_FILE),
        "the worktree's own file is not in its graph: {found}"
    );
    assert!(
        rows.iter().all(|row| row["file"] != PRIMARY_FILE),
        "the linked target answered the primary's file: {found}"
    );

    let absent = json_envelope(&ready, 4);
    assert_eq!(
        absent["status"], "not_found",
        "the primary's file answered from the linked target: {absent}"
    );
    assert_eq!(absent["payload"]["results"], serde_json::json!([]));

    // The other direction: the primary's own session answers its own symbol and not the worktree's.
    let own_frames = session_frames(&[
        tool_call(2, "search", &primary_symbol),
        tool_call(3, "search", &worktree_symbol),
    ]);
    let own = machine.session_on(
        &primary,
        &primary.join(".sangkar"),
        &["--json"],
        &[("SANGKAR_TELEMETRY", OsStr::new("off"))],
        &own_frames,
    );
    assert_eq!(own.code, Some(0), "stderr was: {}", own.stderr);
    let own_found = json_envelope(&own, 2);
    assert_eq!(own_found["status"], "ok", "{own_found}");
    assert!(
        own_found["payload"]["results"]
            .as_array()
            .is_some_and(|rows| rows.iter().any(|row| row["file"] == PRIMARY_FILE)),
        "the primary's own graph does not answer its own file: {own_found}"
    );
    let own_absent = json_envelope(&own, 3);
    assert_eq!(
        own_absent["status"], "not_found",
        "the primary answered the worktree's file: {own_absent}"
    );

    // The publication wrote neither the primary's graph nor the registry.
    assert_eq!(
        snapshot(&primary_graph),
        primary_before,
        "the linked publish wrote the primary's graph"
    );
    assert_eq!(
        registry_snapshot(&machine),
        registry_before,
        "an index run with --no-register wrote the registry"
    );
}

#[test]
fn a_graph_recorded_for_another_checkout_is_refused_through_mcp() {
    if !git_ready("the foreign-graph case") {
        return;
    }
    let machine = Machine::new("foreign-graph");
    let (primary, worktree) = checkout_pair(&machine);
    publish_externally(&machine, &primary);
    let primary_graph = primary.join(".sangkar").join("graph.db");
    let primary_before = snapshot(&primary_graph);
    let primary_generation = cli_status(&machine, &primary)["read_status"]["generation"]
        .as_str()
        .expect("the primary's generation")
        .to_owned();

    // A real checkout outside the family, published by the same binary: the graph's recorded root
    // still exists, so the identity guard refuses rather than serving it with a `root_mismatch`.
    let foreign = machine.home().join("foreign");
    fs::create_dir_all(&foreign).expect("create the foreign checkout");
    git(&foreign, &["init", "-q"]);
    git(&foreign, &["commit", "-q", "--allow-empty", "-m", "init"]);
    write_sources(&foreign, &[(FOREIGN_FILE, FOREIGN_SOURCE)]);
    publish_externally(&machine, &foreign);
    let foreign_status = cli_status(&machine, &foreign);
    assert_eq!(
        foreign_status["payload"]["project"]["root"],
        canonical(&foreign).as_str(),
        "the foreign graph records the wrong checkout: {foreign_status}"
    );

    // The copy arrives in the linked target's data dir, the way a copied-in graph arrives.
    let worktree_data = worktree.join(".sangkar");
    fs::create_dir_all(&worktree_data).expect("create the target's data directory");
    let copied = worktree_data.join("graph.db");
    fs::copy(foreign.join(".sangkar").join("graph.db"), &copied).expect("copy the foreign graph");
    let copied_before = snapshot(&copied);

    let foreign_symbol = serde_json::json!({ "query": "foreignanchor" }).to_string();
    let frames = session_frames(&[
        tool_call(2, "status", "{}"),
        tool_call(3, "search", &foreign_symbol),
        tool_call(4, "status", "{}"),
    ]);
    let refused = machine.session_on(
        &worktree,
        &worktree_data,
        &["--json"],
        &[("SANGKAR_TELEMETRY", OsStr::new("off"))],
        &frames,
    );
    assert_eq!(
        refused.code,
        Some(0),
        "a refused graph is an in-band answer, not a dead session; stderr was: {}",
        refused.stderr
    );

    for id in [2u64, 3, 4] {
        let answer = refused.answer(id);
        assert!(
            answer.get("error").is_none(),
            "the refusal is a JSON-RPC result, not a protocol error: {answer}"
        );
        assert_eq!(
            answer["result"]["isError"],
            Value::Bool(true),
            "answer {id}"
        );
        let envelope = json_envelope(&refused, id);
        assert_eq!(envelope["status"], "error", "answer {id}: {envelope}");
        assert_eq!(envelope["error"]["code"], "wrong_project_db", "answer {id}");
        let message = envelope["error"]["message"]
            .as_str()
            .expect("the refusal's message");
        assert!(
            message.contains("belongs to") && message.contains(canonical(&foreign).as_str()),
            "the refusal names the checkout the graph records: {message}"
        );
        assert!(
            message.contains(copied.to_str().expect("a UTF-8 data dir")),
            "the refusal names the file it refused: {message}"
        );
        assert_eq!(envelope["read_status"]["stale"], Value::Bool(true));
        assert_eq!(
            envelope["read_status"]["stale_reason"], "the graph was refused at startup",
            "answer {id}"
        );
        assert_eq!(
            envelope["payload"],
            Value::Null,
            "a refusal serves no rows of any graph: {envelope}"
        );
        assert_eq!(envelope["coverage"]["complete"], Value::Bool(false));
        assert_eq!(envelope["totals"]["total_relation"], "gte");
        // No session-level fallback. The refusal's `read_status` names the file it refused — its
        // generation, with `stale: true` and the startup refusal, which is `route::boundary_spec`'s
        // honest fact rather than a served answer. What must never happen is a *read* of another
        // graph: no rows, no payload, and never the primary's generation.
        assert_ne!(
            envelope["read_status"]["generation"].as_str(),
            Some(primary_generation.as_str()),
            "answer {id} was answered from the primary's graph"
        );
    }
    // The second ask is the same refusal: no fallback happens after the first one.
    assert_eq!(text_of(&refused.answer(2)), text_of(&refused.answer(4)));

    // The copy is bytes the session must not have written, and the dir holds nothing but it.
    assert_eq!(
        snapshot(&copied),
        copied_before,
        "the refused read wrote the graph it refused"
    );
    assert_eq!(
        data_dir_entries(&worktree_data),
        vec!["graph.db".to_owned()],
        "the refused read left a file beside the copy"
    );
    assert_eq!(
        snapshot(&primary_graph),
        primary_before,
        "the refused session wrote the primary's graph"
    );
}

/// One graph answered on both surfaces: every envelope decodes to the same shape, key sets, key order,
/// array lengths and values, numbers compared by *value* because TOON writes a whole-valued `f64` as an
/// integer (`1.0` → `1`), which is what `search --detail ranking`'s `instability: 1.0` decodes back as.
#[test]
fn toon_and_json_decode_to_one_envelope_on_one_graph_with_no_aliases() {
    let machine = Machine::new("toon-json");
    index_tree(&machine);
    let calls = [
        tool_call(2, "status", "{}"),
        tool_call(3, "status", r#"{"detail":"diagnostics"}"#),
        tool_call(4, "search", r#"{"query":"alpha"}"#),
        tool_call(5, "search", r#"{"query":"alpha","detail":"ranking"}"#),
    ];
    let stdin = session_frames(&calls);
    let toon = machine.session(&[], &stdin);
    let json = machine.session(&["--json"], &stdin);

    for id in [2, 3, 4, 5] {
        let parsed = without_clock(serde_json::from_str(&text_of(&json.answer(id))).expect("JSON"));
        let decoded =
            without_clock(serde_toon::decode_to_value(&text_of(&toon.answer(id))).expect("TOON"));
        if let Some(difference) = first_difference(&decoded, &parsed) {
            panic!("answer {id}: TOON and JSON decode differently at {difference}");
        }
        assert!(
            parsed["read_status"].get("decisive").is_none(),
            "answer {id}"
        );
        assert!(parsed.get("next_tools").is_none(), "answer {id}");
    }

    // Diagnostics: the extra blocks appear only under `detail: diagnostics`, on both surfaces.
    let compact: Value = serde_json::from_str(&text_of(&json.answer(2))).expect("JSON");
    assert!(compact["payload"]["graph"].get("size_bytes").is_none());
    assert!(compact["payload"].get("languages").is_none());
    let diagnostics = serde_toon::decode_to_value(&text_of(&toon.answer(3))).expect("TOON");
    assert!(diagnostics["payload"]["graph"]["size_bytes"].is_number());
    assert!(diagnostics["payload"]["languages"].is_array());

    // Ranking: `score` and `degree` appear only under `detail: ranking`, and the hits are real.
    let plain: Value = serde_json::from_str(&text_of(&json.answer(4))).expect("JSON");
    let ranked: Value = serde_json::from_str(&text_of(&json.answer(5))).expect("JSON");
    let ranked_toon = serde_toon::decode_to_value(&text_of(&toon.answer(5))).expect("TOON");
    let first = &plain["payload"]["results"][0];
    assert!(first.is_object(), "the search found the alpha fixture");
    assert!(first.get("score").is_none() && first.get("degree").is_none());
    assert!(ranked["payload"]["results"][0]["score"].is_number());
    assert!(ranked["payload"]["results"][0]["degree"].is_object());
    if let Some(difference) = first_difference(&ranked_toon, &ranked) {
        panic!("answer 5: the ranking answer decodes differently at {difference}");
    }
}

/// The first place two decoded answers disagree, named by its JSON pointer, or `None` when they are
/// the same envelope.
///
/// Shapes, key sets, key insertion order, array lengths and every non-number compare exactly. Numbers
/// compare by value, because TOON keeps only one spelling of a whole-valued `f64`: it writes `1.0` as
/// `1`, and a decoder reads that back as an integer, so only the value survives the round trip. An
/// integer too large for an `f64` to carry (beyond 2^53) falls back to the exact comparison rather
/// than rounding onto its neighbour.
fn first_difference(toon: &Value, json: &Value) -> Option<String> {
    /// One child step of a JSON pointer (RFC 6901 §3): `~` then `/`, in that order.
    fn at(path: &str, token: &str) -> String {
        format!("{path}/{}", token.replace('~', "~0").replace('/', "~1"))
    }

    /// The value's JSON type, so `1` and `"1"` cannot look alike in a report.
    fn kind(value: &Value) -> &'static str {
        match value {
            Value::Null => "null",
            Value::Bool(_) => "bool",
            Value::Number(_) => "number",
            Value::String(_) => "string",
            Value::Array(_) => "array",
            Value::Object(_) => "object",
        }
    }

    /// A number as the `f64` it carries, or `None` for an integer no `f64` holds exactly (beyond
    /// 2^53), where the two numbers stay exact instead of comparing onto one rounded value.
    fn value_of(number: &serde_json::Number) -> Option<f64> {
        const EXACT_INT: i128 = 1 << 53;
        if let Some(integer) = number.as_i64() {
            return (i128::from(integer).abs() <= EXACT_INT).then_some(integer as f64);
        }
        if let Some(integer) = number.as_u64() {
            return (i128::from(integer) <= EXACT_INT).then_some(integer as f64);
        }
        number.as_f64()
    }

    /// Walks both values in parallel, returning the first difference at its JSON pointer.
    fn walk(toon: &Value, json: &Value, path: &str) -> Option<String> {
        let shown = if path.is_empty() { "/" } else { path };
        match (toon, json) {
            (Value::Number(toon_number), Value::Number(json_number)) => {
                let same = match (value_of(toon_number), value_of(json_number)) {
                    (Some(toon_value), Some(json_value)) => toon_value == json_value,
                    _ => toon_number == json_number,
                };
                if same {
                    None
                } else {
                    Some(format!(
                        "{shown}: number {toon_number} (TOON) vs number {json_number} (JSON)"
                    ))
                }
            }
            (Value::Object(toon_fields), Value::Object(json_fields)) => {
                for key in toon_fields.keys() {
                    if !json_fields.contains_key(key) {
                        return Some(format!("{shown}: the key {key:?} is missing from JSON"));
                    }
                }
                for key in json_fields.keys() {
                    if !toon_fields.contains_key(key) {
                        return Some(format!("{shown}: the key {key:?} is not in TOON"));
                    }
                }
                // Key order is the envelope's own declaration order, which both surfaces share.
                for (toon_key, json_key) in toon_fields.keys().zip(json_fields.keys()) {
                    if toon_key != json_key {
                        return Some(format!(
                            "{shown}: the key {json_key:?} sits where TOON has {toon_key:?}"
                        ));
                    }
                }
                for (key, toon_value) in toon_fields {
                    if let Some(json_value) = json_fields.get(key)
                        && let Some(found) = walk(toon_value, json_value, &at(path, key))
                    {
                        return Some(found);
                    }
                }
                None
            }
            (Value::Array(toon_items), Value::Array(json_items)) => {
                if toon_items.len() != json_items.len() {
                    return Some(format!(
                        "{shown}: {} items (TOON) vs {} items (JSON)",
                        toon_items.len(),
                        json_items.len()
                    ));
                }
                for (index, (toon_item, json_item)) in toon_items.iter().zip(json_items).enumerate()
                {
                    if let Some(found) = walk(toon_item, json_item, &at(path, &index.to_string())) {
                        return Some(found);
                    }
                }
                None
            }
            _ if toon == json => None,
            (toon_other, json_other) => Some(format!(
                "{shown}: {} {toon_other} (TOON) vs {} {json_other} (JSON)",
                kind(toon_other),
                kind(json_other)
            )),
        }
    }

    walk(toon, json, "")
}

#[test]
fn an_empty_graph_answers_bootstrapping_with_no_aliases_on_both_surfaces() {
    let machine = Machine::new("empty-both");
    let stdin = session_frames(&[tool_call(2, "status", "{}")]);
    let toon = machine.session(&[], &stdin);
    let json = machine.session(&["--json"], &stdin);
    let parsed: Value = serde_json::from_str(&text_of(&json.answer(2))).expect("JSON");
    let decoded = serde_toon::decode_to_value(&text_of(&toon.answer(2))).expect("TOON");
    assert_eq!(decoded, parsed);
    assert_eq!(parsed["status"], "bootstrapping");
    assert_eq!(parsed["read_status"]["stale"], Value::Bool(true));
    assert_eq!(parsed["coverage"]["complete"], Value::Bool(false));
    assert!(parsed["read_status"].get("decisive").is_none());
    assert!(parsed.get("next_tools").is_none());
}

// -------------------------------------------------------------------------------------------
// The panic boundary: a handler that panics is one more in-band `internal`, not a dead session.
// -------------------------------------------------------------------------------------------

/// A tool whose handler panics, published under the real `status` name.
///
/// The name matters: a call is parsed against the parser table the registry derives from
/// [`TOOLS`], so a tool this build does not publish has no declared arguments to parse. Publishing
/// a panicking handler under a registered name keeps the whole call path real — the argument parse,
/// the repository selection, the store, the context — and varies only the one thing under test.
static PANICS: [RegisteredTool; 1] = [RegisteredTool {
    name: "status",
    description: "Panics, so the boundary can be tested.",
    describe: panics_descriptor,
    handle: panics_handler,
}];

fn panics_descriptor() -> Descriptor {
    Descriptor {
        params: Vec::new(),
        example: None,
    }
}

fn panics_handler(_context: &ToolContext, _args: &Args) -> Envelope<Value> {
    panic!("the handler panicked on purpose")
}

/// The surface a test drives by hand: the same construction the `mcp` verb performs, with the tool
/// table replaced by the caller's.
fn surface_of(machine: &Machine, tools: &'static [RegisteredTool]) -> Surface {
    let mut argv = vec!["mcp".to_owned()];
    argv.extend(machine.globals());
    let env = |name: &str| machine.env(name);
    let startup = config::load_config(&argv, &env, machine.home()).expect("a resolvable machine");
    let registry = sangkar_core::registry::read_registry(&startup.registry_path);
    // The same derivation the `mcp` verb performs: `--repo-root` is the process's pin, and without
    // it a call from a working directory that names no repository would be a `not_found` refusal
    // rather than the handler under test.
    let pinned_root = config::flag_value(&argv, "repo-root").map(PathBuf::from);
    Surface::new(
        startup,
        registry,
        machine.home().to_path_buf(),
        pinned_root,
        true,
    )
    .with_tools(tools)
}

/// The envelope inside one `CallToolResult`'s text block.
fn envelope_of(result: &rmcp::model::CallToolResult) -> Value {
    assert_eq!(result.content.len(), 1, "exactly one content block");
    let text = result.content[0]
        .as_text()
        .expect("a text block")
        .text
        .clone();
    serde_json::from_str(&text).expect("a JSON envelope")
}

#[test]
fn mcp_telemetry_uses_the_selected_projects_consent_and_records_only_argument_names() {
    let machine = Machine::new("mcp-telemetry");
    let selected = machine.home().join("selected");
    let data = selected.join(".sangkar");
    fs::create_dir_all(&data).expect("create selected project's data dir");
    fs::write(
        machine.data_dir.join("config.json"),
        r#"{"watch":true,"watch_interval":2000,"telemetry":false}"#,
    )
    .expect("disable telemetry in the pinned project");
    fs::write(
        machine.home().join("sangkar.json"),
        serde_json::to_vec(&serde_json::json!({"version": 1, "repos": [selected]}))
            .expect("serialize registry"),
    )
    .expect("register the selected project");
    let surface = surface_of(&machine, &TOOLS);
    let mut args = Map::from_iter([
        ("repo".to_owned(), Value::from("selected")),
        ("query".to_owned(), Value::from("private-mcp-symbol")),
        ("undeclared".to_owned(), Value::from("private-extra-value")),
    ]);
    let answer = surface.call("search", Some(&args));
    assert_eq!(envelope_of(&answer)["status"], "bootstrapping");

    args.remove("repo");
    let answer = surface.call("search", Some(&args));
    assert_eq!(envelope_of(&answer)["status"], "bootstrapping");
    assert!(!machine.data_dir.join("telemetry").exists());

    let mut files = fs::read_dir(data.join("telemetry"))
        .expect("the selected project inherits global on")
        .filter_map(Result::ok)
        .filter(|file| file.path().extension().is_some_and(|ext| ext == "jsonl"));
    let raw = fs::read_to_string(files.next().expect("one daily log").path()).expect("read log");
    assert!(files.next().is_none());
    let entry: Value = serde_json::from_str(&raw).expect("one execution record");
    assert_eq!(entry["function"], "mcp.search");
    // Manifest order, without the undeclared field or the parser's defaulted budget.
    assert_eq!(entry["args"], serde_json::json!(["query", "repo"]));
    assert_eq!(entry["status"], "bootstrapping");
    assert_eq!(entry["exit_code"], 1);
    assert_eq!(entry["error_code"], "bootstrapping");
    assert_eq!(entry["exit_message"], "Index not ready");
    assert!(!raw.contains("private-mcp-symbol"));
    assert!(!raw.contains("selected"));
    assert!(!raw.contains("private-extra-value"));
}

#[test]
fn a_panicking_handler_answers_internal_and_the_surface_keeps_answering() {
    let machine = Machine::new("panic");
    publish(
        &machine.data_dir.join("graph.db"),
        "g-panic001",
        &machine.tree,
    );
    let surface = surface_of(&machine, &PANICS);

    let answer = surface.call("status", None);
    assert_eq!(answer.is_error, Some(true), "a panic is an in-band error");
    let envelope = envelope_of(&answer);
    assert_eq!(envelope["status"], "error");
    assert_eq!(envelope["error"]["code"], "internal");
    assert_eq!(
        envelope["error"]["message"], "the handler panicked on purpose",
        "the panic payload is the message the client reads"
    );
    assert_eq!(
        envelope["summary"], "status could not answer",
        "the boundary's own headline, not the handler's"
    );
    assert_eq!(envelope["read_status"]["stale"], Value::Bool(true));
    assert_eq!(
        envelope["read_status"]["stale_reason"],
        "the call failed before the graph answered"
    );
    assert!(envelope["read_status"].get("decisive").is_none());
    assert_eq!(envelope["coverage"]["complete"], Value::Bool(false));
    assert_eq!(envelope["read_status"]["generation"], "g-panic001");
    assert!(envelope.get("next_tools").is_none());

    // The session is not poisoned by the panic: a second panicking call is caught the same way,
    // which also proves the hook the catcher installed was put back (the second call would
    // otherwise run with a hook it never restored).
    let again = surface.call("status", None);
    assert_eq!(again.is_error, Some(true));
    assert_eq!(envelope_of(&again)["error"]["code"], "internal");

    // And an ordinary call still answers through the same surface.
    let ordinary = surface_of(&machine, &TOOLS);
    let status = ordinary.call("status", None);
    assert_eq!(status.is_error, Some(false), "status answers: {status:?}");
    assert_eq!(envelope_of(&status)["status"], "ok");

    let mut entries = Vec::new();
    for file in fs::read_dir(machine.data_dir.join("telemetry")).expect("telemetry directory") {
        let raw = fs::read_to_string(file.expect("daily file").path()).expect("read log");
        assert!(!raw.contains("the handler panicked on purpose"));
        entries.extend(
            raw.lines()
                .map(|line| serde_json::from_str::<Value>(line).expect("an execution record")),
        );
    }
    assert_eq!(entries.len(), 3);
    let successes: Vec<_> = entries
        .iter()
        .filter(|entry| entry["status"] == "ok")
        .collect();
    assert_eq!(successes.len(), 1);
    assert_eq!(successes[0]["exit_code"], 0);
    assert_eq!(successes[0]["error_code"], Value::Null);
    assert_eq!(successes[0]["exit_message"], "Completed successfully");
    for entry in entries.iter().filter(|entry| entry["status"] == "error") {
        assert_eq!(entry["exit_code"], 1);
        assert_eq!(entry["error_code"], "internal");
        assert_eq!(entry["exit_message"], "Internal error");
    }
}

// -------------------------------------------------------------------------------------------
// Freshness: the graph is opened per call, so a publish mid-session is answered by the new one.
// -------------------------------------------------------------------------------------------

#[test]
fn a_publish_between_two_calls_is_answered_by_the_new_generation() {
    let machine = Machine::new("freshness");
    let mut argv = vec!["mcp".to_owned()];
    argv.extend(machine.globals());
    let mut child = Command::new(SANGGAR)
        .args(&argv)
        .env("SANGKAR_HOME", machine.home())
        .env("HOME", machine.home())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn the server");
    let mut stdin = child.stdin.take().expect("stdin is piped");
    let stdout = child.stdout.take().expect("stdout is piped");
    let mut lines = BufReader::new(stdout).lines();

    write_frame(
        &mut stdin,
        &serde_json::json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": "2025-11-25",
                "capabilities": {},
                "clientInfo": {"name": "mcp-surface-test", "version": "1.0.0"},
            },
        }),
    );
    assert_eq!(read_frame(&mut lines)["id"], 1);

    // Nothing published yet: the call answers `bootstrapping`.
    write_frame(
        &mut stdin,
        &serde_json::json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {"name": "status", "arguments": {}},
        }),
    );
    let before = read_frame(&mut lines);
    assert_eq!(before["id"], 2);
    assert_eq!(before["result"]["isError"], Value::Bool(true));
    let text = before["result"]["content"][0]["text"]
        .as_str()
        .expect("the text block");
    assert!(
        text.starts_with("status: bootstrapping"),
        "the first call sees no graph: {text}"
    );

    // A worker publishes the way it really does, while the session is running. The next call opens
    // the file again, so it reads the new generation — that is the per-call open this surface chose
    // over a pooled handle, and this is the assertion that keeps the choice honest.
    publish(
        &machine.data_dir.join("graph.db"),
        "g-fresh001",
        &machine.tree,
    );

    write_frame(
        &mut stdin,
        &serde_json::json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": {"name": "status", "arguments": {}},
        }),
    );
    let after = read_frame(&mut lines);
    assert_eq!(after["id"], 3);
    assert_eq!(after["result"]["isError"], Value::Bool(false));
    let text = after["result"]["content"][0]["text"]
        .as_str()
        .expect("the text block");
    assert!(
        text.starts_with("status: ok"),
        "the second call reads the published generation: {text}"
    );
    assert!(
        text.contains("g-fresh001"),
        "the answer names the generation: {text}"
    );

    drop(stdin);
    let status = child.wait().expect("wait for the server");
    assert_eq!(status.code(), Some(0));
}

/// One session's whole stdout, line by line.
type Frames = std::io::Lines<BufReader<std::process::ChildStdout>>;

/// Writes one JSON-RPC frame to a live session, terminated by the newline the transport frames on.
fn write_frame(stdin: &mut std::process::ChildStdin, frame: &Value) {
    stdin
        .write_all(format!("{}\n", serde_json::to_string(frame).expect("a frame")).as_bytes())
        .expect("write a frame");
    stdin.flush().expect("flush a frame");
}

/// The next response frame, read off a live session.
fn read_frame(lines: &mut Frames) -> Value {
    let line = lines
        .next()
        .expect("an answer per request")
        .expect("a readable line");
    serde_json::from_str(&line).expect("a JSON frame")
}

// -------------------------------------------------------------------------------------------
// Shutdown: SIGTERM drains the calls in flight and exits 0.
// -------------------------------------------------------------------------------------------
/// POSIX-only: `kill -TERM` is a unix utility and the drain asserts the unix `signal=SIGTERM` line.
#[cfg(unix)]
#[test]
fn a_signal_drains_the_session_and_exits_zero() {
    let machine = Machine::new("signal");
    let mut argv = vec!["mcp".to_owned()];
    argv.extend(machine.globals());
    let mut child = Command::new(SANGGAR)
        .args(&argv)
        .env("SANGKAR_HOME", machine.home())
        .env("HOME", machine.home())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn the server");
    let mut stdin = child.stdin.take().expect("stdin is piped");
    let stdout = child.stdout.take().expect("stdout is piped");
    let mut lines = BufReader::new(stdout).lines();

    // The handshake has to be answered before the signal, so the process is provably inside the
    // session loop when it arrives.
    stdin
        .write_all(
            format!(
                "{}\n",
                r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"mcp-surface-test","version":"1.0.0"}}}"#
            )
            .as_bytes(),
        )
        .expect("write the handshake");
    stdin.flush().expect("flush the handshake");
    let handshake = lines
        .next()
        .expect("a handshake answer")
        .expect("a readable handshake answer");
    let handshake: Value = serde_json::from_str(&handshake).expect("a JSON frame");
    assert_eq!(handshake["id"], 1);

    // `kill` rather than libc: the test needs one signal, and a shell utility cannot be got wrong
    // the way an unsafe `libc::kill` call can.
    let signalled = Command::new("kill")
        .arg("-TERM")
        .arg(child.id().to_string())
        .status()
        .expect("run kill");
    assert!(signalled.success(), "kill -TERM reached pid {}", child.id());

    // Nothing else may be written, and stdin stays open: the signal, not EOF, ends this session.
    let rest: Vec<String> = lines.map(|line| line.expect("a readable line")).collect();
    let status = child.wait().expect("wait for the server");
    let mut stderr = String::new();
    child
        .stderr
        .take()
        .expect("stderr is piped")
        .read_to_string(&mut stderr)
        .expect("read stderr");
    assert!(
        rest.is_empty(),
        "the session wrote more than it was asked: {rest:?}"
    );
    assert_eq!(
        status.code(),
        Some(0),
        "a signal is a clean exit, not a kill; stderr was: {stderr}"
    );
    assert!(
        stderr.contains("mcp.signal: signal=SIGTERM"),
        "the signal was observed through the session loop: {stderr}"
    );
    assert!(
        stderr.contains("mcp.shutdown: reason=signal"),
        "the drain path ran: {stderr}"
    );
}

/// The registry's order is asserted by `tests/dispatch.rs`; this is the one assertion this file
/// needs of it, because the hint an unknown tool returns lists the names in that order.
#[test]
fn the_hint_lists_the_registry_in_published_order() {
    let machine = Machine::new("hint");
    let surface = surface_of(&machine, &TOOLS);
    let envelope = envelope_of(&surface.call("nosuchtool", None));
    let hint = envelope["error"]["hint"].as_str().expect("the hint");
    let listed: Vec<&str> = hint
        .trim_start_matches("this server registers: ")
        .split(", ")
        .collect();
    let names: Vec<&str> = TOOLS.iter().map(|tool| tool.name).collect();
    assert_eq!(listed, names);
}

/// The identity guard on the protocol surface, one recorded root per case: a tree that moved away,
/// a different tree that still exists, and this tree spelled a second way. The same guard runs on
/// the CLI's tool path; `tests/binary_smoke.rs` pins that half with the same three cases.
#[test]
fn a_moved_recorded_root_is_served_with_root_mismatch_and_a_gte_total() {
    let machine = Machine::new("moved-root");
    let gone = machine.home().join("moved-away");
    publish(&machine.data_dir.join("graph.db"), "g-moved001", &gone);
    let surface = surface_of(&machine, &TOOLS);
    let search = envelope_of(&surface.call("search", Some(&query("request"))));
    assert_ne!(
        search["status"], "error",
        "a moved graph still answers: {search}"
    );
    assert_eq!(search["read_status"]["stale"], Value::Bool(true));
    assert_eq!(search["read_status"]["stale_reason"], "root_mismatch");
    assert!(search["read_status"].get("decisive").is_none());
    assert_eq!(search["totals"]["total_relation"], "gte");
    let status = envelope_of(&surface.call("status", None));
    assert_eq!(status["read_status"]["stale_reason"], "root_mismatch");
    assert!(status["read_status"].get("decisive").is_none());
}

#[test]
fn a_recorded_root_that_still_exists_and_is_not_this_one_is_refused() {
    let machine = Machine::new("wrong-root");
    let other = machine.home().join("other-tree");
    fs::create_dir_all(&other).expect("create the other tree");
    publish(&machine.data_dir.join("graph.db"), "g-wrong001", &other);
    let surface = surface_of(&machine, &TOOLS);
    let answer = envelope_of(&surface.call("search", Some(&query("request"))));
    assert_eq!(answer["status"], "error");
    assert_eq!(answer["error"]["code"], "wrong_project_db");
    assert!(
        answer["error"]["message"]
            .as_str()
            .expect("the message")
            .contains("belongs to"),
        "the refusal names the owner: {answer}"
    );
}

#[test]
fn a_canonically_equal_recorded_root_is_fresh_and_keeps_an_exact_total() {
    let machine = Machine::new("equal-root");
    fs::create_dir_all(machine.tree.join("src")).expect("create the source dir");
    fs::write(
        machine.tree.join("src").join("lib.rs"),
        "pub fn alpha(x: u32) -> u32 {\n    beta(x)\n}\n\npub fn beta(x: u32) -> u32 {\n    x + 1\n}\n",
    )
    .expect("write the source");
    let indexed = Command::new(SANGGAR)
        .args(["index", "--yes"])
        .args(machine.globals())
        .env_clear()
        .env("SANGKAR_HOME", machine.home())
        .env("HOME", machine.home())
        .output()
        .expect("run index");
    assert!(indexed.status.success(), "index failed");
    let surface = surface_of(&machine, &TOOLS);
    let mut args = query("alpha");
    args.insert("direction".to_owned(), Value::from("out"));
    args.insert("depth".to_owned(), Value::from(1));
    let trace = envelope_of(&surface.call("trace", Some(&args)));
    assert_eq!(trace["read_status"]["stale"], Value::Bool(false));
    assert!(
        trace["read_status"]
            .get("stale_reason")
            .is_none_or(Value::is_null)
    );
    assert!(trace["read_status"].get("decisive").is_none());
    assert_eq!(trace["coverage"]["complete"], Value::Bool(true));
    assert_eq!(trace["totals"]["total_relation"], "eq");
}

/// A published graph with no hit answers an exact zero (`eq`) on a complete scope.
#[test]
fn a_complete_scope_with_no_hit_is_an_exact_zero() {
    let machine = Machine::new("exact-zero");
    index_tree(&machine);
    let surface = surface_of(&machine, &TOOLS);
    let mut scoped = query("nosuchsymbol");
    scoped.insert("path".to_owned(), Value::from("src"));
    let empty = envelope_of(&surface.call("search", Some(&scoped)));
    assert_eq!(
        empty["status"], "not_found",
        "a published graph with no hit: {empty}"
    );
    assert_eq!(empty["payload"]["results"], Value::Array(Vec::new()));
    assert_eq!(empty["coverage"]["complete"], Value::Bool(true));
    assert_eq!(empty["read_status"]["stale"], Value::Bool(false));
    assert_eq!(
        empty["totals"]["total_relation"], "eq",
        "an exact zero: {empty}"
    );
}

/// An unsupported file the repo-wide scope skipped makes a fresh answer incomplete, so its total is
/// a lower bound (`gte`), not an exact zero. The scope that never reaches the file stays `eq`.
#[test]
fn an_unsupported_file_makes_the_whole_graph_a_lower_bound_and_leaves_a_clean_scope_exact() {
    let machine = Machine::new("partial-zero");
    // `notes.txt` has no grammar, so the indexer records it as skipped.
    fs::write(machine.tree.join("notes.txt"), "not source\n").expect("write the note");
    index_tree(&machine);
    let surface = surface_of(&machine, &TOOLS);

    let mut scoped = query("nosuchsymbol");
    scoped.insert("path".to_owned(), Value::from("src"));
    let scoped = envelope_of(&surface.call("search", Some(&scoped)));
    assert_eq!(scoped["coverage"]["complete"], Value::Bool(true));
    assert_eq!(scoped["totals"]["total_relation"], "eq", "{scoped}");

    // `status` with no path is the whole graph, so the skipped file is in its scope and named.
    let whole = envelope_of(&surface.call("status", None));
    assert_eq!(whole["read_status"]["stale"], Value::Bool(false));
    assert_eq!(whole["coverage"]["complete"], Value::Bool(false));
    assert!(
        whole["coverage"]["not_indexed"]
            .as_array()
            .is_some_and(|rows| rows.iter().any(|row| row["path"] == "notes.txt")),
        "the skipped file is named: {whole}"
    );
    assert_eq!(whole["totals"]["total_relation"], "gte", "{whole}");
}

/// A `tools/call` argument object carrying one `query`.
fn query(text: &str) -> Map<String, Value> {
    let mut object = Map::new();
    object.insert("query".to_owned(), Value::from(text));
    object
}

/// A worker wrapper: a shell script that runs this build's `sangkar` with the machine's home and
/// telemetry off, so a spawned `worker` never touches the developer's home or telemetry.
///
/// POSIX-only: the wrapper is a `#!/bin/sh` script, so there is nothing to spawn on Windows.
#[cfg(unix)]
fn worker_wrapper(machine: &Machine) -> PathBuf {
    let path = machine.home().join("worker-wrapper.sh");
    let body = format!(
        "#!/bin/sh\nexport SANGKAR_HOME='{}' HOME='{}' SANGKAR_TELEMETRY=off\nexec '{SANGGAR}' \"$@\"\n",
        machine.home().display(),
        machine.home().display(),
    );
    write_executable(&path, &body);
    path
}

/// A worker stand-in that drops a marker file when spawned, so a test can prove it never ran.
///
/// POSIX-only: the stand-in is a `#!/bin/sh` script, so there is nothing to spawn on Windows.
#[cfg(unix)]
fn marker_worker(machine: &Machine, marker: &Path) -> PathBuf {
    let path = machine.home().join("marker-worker.sh");
    write_executable(
        &path,
        &format!("#!/bin/sh\n: > '{}'\nexit 0\n", marker.display()),
    );
    path
}

/// POSIX-only: executability is `PermissionsExt::from_mode(0o755)`, which unix alone has.
#[cfg(unix)]
fn write_executable(path: &Path, body: &str) {
    use std::os::unix::fs::PermissionsExt;
    fs::write(path, body).expect("write the script");
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod the script");
}

/// The in-process surface with `worker` as the worker command and telemetry off.
///
/// POSIX-only: every `worker` it is handed is a script only `write_executable` can make runnable.
#[cfg(unix)]
fn worker_surface(machine: &Machine, worker: &Path) -> Surface {
    let mut argv = vec!["mcp".to_owned()];
    argv.extend(machine.globals());
    let worker = worker.display().to_string();
    let env = |name: &str| match name {
        "SANGKAR_WORKER_CMD" => Some(worker.clone()),
        "SANGKAR_TELEMETRY" => Some("off".to_owned()),
        _ => machine.env(name),
    };
    let startup = config::load_config(&argv, &env, machine.home()).expect("a resolvable machine");
    let registry = sangkar_core::registry::read_registry(&startup.registry_path);
    let pinned_root = config::flag_value(&argv, "repo-root").map(PathBuf::from);
    Surface::new(
        startup,
        registry,
        machine.home().to_path_buf(),
        pinned_root,
        true,
    )
}

/// The first `CallToolResult` shape for a tool call with no arguments.
///
/// POSIX-only: its callers are the index cases, which all spawn a shell script.
#[cfg(unix)]
fn call(surface: &Surface, name: &str) -> rmcp::model::CallToolResult {
    surface.call(name, None)
}

/// POSIX-only: it indexes through `worker_wrapper`, a `#!/bin/sh` script.
#[cfg(unix)]
#[test]
fn index_bootstraps_a_selected_repo_then_status_succeeds() {
    let machine = Machine::new("bootstrap");
    fs::create_dir_all(machine.tree.join("src")).expect("create the source dir");
    fs::write(
        machine.tree.join("src").join("lib.rs"),
        "pub fn alpha(x: u32) -> u32 {\n    x + 1\n}\n",
    )
    .expect("write the source");
    let surface = worker_surface(&machine, &worker_wrapper(&machine));

    let before = call(&surface, "status");
    assert_eq!(before.is_error, Some(true), "no graph yet is bootstrapping");
    assert_eq!(envelope_of(&before)["error"]["code"], "bootstrapping");
    let search = surface.call("search", Some(&query("alpha")));
    assert_eq!(search.is_error, Some(true), "other tools still bootstrap");
    assert_eq!(envelope_of(&search)["error"]["code"], "bootstrapping");

    let indexed = call(&surface, "index");
    let indexed_envelope = envelope_of(&indexed);
    assert_eq!(
        indexed.is_error,
        Some(false),
        "index published: {indexed_envelope}"
    );
    assert_eq!(indexed_envelope["status"], "ok");
    assert!(
        machine.data_dir.join("graph.db").exists(),
        "the first publish landed"
    );

    let after = call(&surface, "status");
    assert_eq!(
        after.is_error,
        Some(false),
        "status after publish: {after:?}"
    );
    assert_ne!(envelope_of(&after)["status"], "bootstrapping");
}

/// POSIX-only: it holds the lock through `worker_wrapper`, a `#!/bin/sh` script.
#[cfg(unix)]
#[test]
fn index_reports_a_held_lock_as_structured_index_locked() {
    let machine = Machine::new("busy");
    let marker = machine.home().join("ran");
    let lock = sangkar_store::lock::acquire_lock(&machine.data_dir).expect("hold the lock");
    let surface = worker_surface(&machine, &worker_wrapper(&machine));

    let busy = call(&surface, "index");
    let envelope = envelope_of(&busy);
    assert_eq!(busy.is_error, Some(true));
    assert_eq!(envelope["status"], "error");
    assert_eq!(envelope["error"]["code"], "index_locked");
    assert!(!marker.exists());
    sangkar_store::lock::release(&lock).expect("release the lock");
}

/// POSIX-only: the worker it fails with is `/bin/false`, which no Windows host has.
#[cfg(unix)]
#[test]
fn index_failure_is_a_structured_in_band_error() {
    let machine = Machine::new("failing");
    let surface = worker_surface(&machine, Path::new("/bin/false"));

    let failed = call(&surface, "index");
    let envelope = envelope_of(&failed);
    assert_eq!(failed.is_error, Some(true), "a failed worker is isError");
    assert_eq!(envelope["status"], "error");
    assert!(
        !machine.data_dir.join("graph.db").exists(),
        "nothing published"
    );
}

/// POSIX-only: the never-spawned worker it hands over is a `#!/bin/sh` marker script.
#[cfg(unix)]
#[test]
fn a_refused_or_corrupt_database_never_spawns_the_worker() {
    let wrong = Machine::new("refused-wrong");
    let other = wrong.home().join("other-tree");
    fs::create_dir_all(&other).expect("create the other tree");
    publish(&wrong.data_dir.join("graph.db"), "g-wrong002", &other);
    let marker = wrong.home().join("spawned-wrong");
    let refused = call(
        &worker_surface(&wrong, &marker_worker(&wrong, &marker)),
        "index",
    );
    assert_eq!(refused.is_error, Some(true));
    assert_eq!(envelope_of(&refused)["error"]["code"], "wrong_project_db");
    assert!(
        !marker.exists(),
        "a wrong-root graph must not spawn a worker"
    );

    let corrupt = Machine::new("refused-corrupt");
    fs::write(corrupt.data_dir.join("graph.db"), b"not a sqlite database").expect("corrupt");
    let marker = corrupt.home().join("spawned-corrupt");
    let answer = call(
        &worker_surface(&corrupt, &marker_worker(&corrupt, &marker)),
        "index",
    );
    assert_eq!(answer.is_error, Some(true));
    assert_eq!(envelope_of(&answer)["status"], "error");
    assert!(!marker.exists(), "a corrupt graph must not spawn a worker");
}
