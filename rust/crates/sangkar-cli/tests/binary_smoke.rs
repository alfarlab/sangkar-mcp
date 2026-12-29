//! The artifact this migration exists for: one native binary that answers, indexes and serves a
//! protocol on a machine that has no interpreter on it.
//!
//! Every case runs the binary cargo built for the package that declares it
//! (`CARGO_BIN_EXE_sangkar` — the bytes an installed `sangkar` would run) as a real child process on
//! a machine carrying exactly two variables: `PATH` pointing at an empty directory, and `HOME` at a
//! temporary one. Nothing else is inherited, and the strip is the test — a binary that reached for
//! `bun`, `node`, `npx` or a `python` would find nothing there and fail here, while `HOME` keeps the
//! config, the registry and the telemetry a run writes out of the developer's account.
//!
//! Five claims, one per test:
//!
//! - `status` answers before anything is indexed, with no interpreter reachable;
//! - `index` publishes the `polyglot` fixture into a temporary data dir and leaves
//!   `<data dir>/graph.db` behind;
//! - the seven published tools answer that graph — six write an envelope on stdout, and the seventh
//!   (`index`) is answered by the publish in the case above, because its CLI spelling is the
//!   bootstrap verb whose whole answer is its exit code (`rust/tests/golden/polyglot/index.json`);
//! - the recorded session (`rust/tests/vectors/mcp_session.ndjson`) replays as one JSON object per
//!   line, with no `Content-Length` framing and no notification answered;
//! - the binary's own directory carries no `.wasm`, `.node` or `node_modules` beside it.
//!
//! Two later cases state the same binary's repair path on a linked worktree: a graph copied from
//! the primary checkout of the same Git family is rebuilt for the worktree by one plain `index` run
//! — no `--force` — and the primary and the registry stay byte-identical, while a graph published by
//! an unrelated repository is refused on that same path even when forced. A child that must resolve
//! a checkout's Git identity cannot do it from an empty `PATH`: the product asks `git`. Those cases
//! therefore run the child with the host's `git` directory as its whole `PATH`; every case above
//! keeps the empty one, because for them the empty path is the claim.
//!
//! Nothing is written where the repository lives: every run passes `--data-dir` under a temporary
//! directory that removes itself, and the `mcp` case ends the session the way the recording's client
//! did — by closing stdin — rather than by killing a process. The publish, the slowest thing here,
//! takes tens of milliseconds, so the file stays far inside the 60 s budget.
//!
//! The claim is about the artifact CI ships, a Linux x86_64 binary. A host that is not one cannot
//! state it — an interpreter could be reachable by a route this suite does not strip — so the
//! subprocess cases skip out loud there instead of passing on a machine where they prove nothing.

use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::Value;

/// The binary on trial: the one cargo built for the package that declares it, so the bytes under
/// test are the bytes an installed `sangkar` would run.
const SANGGAR: &str = env!("CARGO_BIN_EXE_sangkar");

/// The fixture these cases index: the polyglot tree every parity golden was captured on.
const FIXTURE: &str = "polyglot";

/// The six tools whose CLI spelling answers an envelope, with the arguments the recorded goldens
/// used (`rust/tests/golden/polyglot/*.json`), so the smoke case asks the questions the parity
/// replay asks instead of inventing cheaper ones. The seventh tool, `index`, is on the list above
/// and is answered by the publish itself.
const ENVELOPE_TOOLS: [(&str, &[&str]); 6] = [
    ("status", &[]),
    ("summary", &["--scope", "repo"]),
    ("trace", &["--query", "alpha", "--depth", "2"]),
    ("search", &["--query", "request"]),
    ("impact", &["--paths", "src/chain.ts", "--depth", "2"]),
    (
        "expand",
        &["--target", "src/Account.cs", "--what", "members"],
    ),
];

/// A temporary directory that removes itself, so no home, working directory or database outlives
/// the suite.
struct TempDir(PathBuf);

impl TempDir {
    fn new(label: &str) -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos())
            .unwrap_or(0);
        let unique = format!(
            "sangkar-smoke-{label}-{}-{nanos}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        );
        let path = std::env::temp_dir().join(unique);
        fs::create_dir_all(&path).expect("create the temp directory");
        Self(path)
    }

    fn join(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// The repository's `rust/tests/` directory: the fixture and the recorded session this suite reads.
/// `CARGO_MANIFEST_DIR` is `rust/crates/sangkar-cli`, so two levels up is `rust`.
fn rust_tests() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("tests")
}

/// The tree every case indexes.
fn fixture() -> PathBuf {
    rust_tests().join("parity").join("fixtures").join(FIXTURE)
}

/// Whether this host is the one the claim is made about, stating the skip when it is not. A host
/// where the empty `PATH` proves nothing is not a host where the cases may pass.
fn on_the_release_target(case: &str) -> bool {
    let (os, arch) = (std::env::consts::OS, std::env::consts::ARCH);
    if os == "linux" && arch == "x86_64" {
        return true;
    }
    println!(
        "binary_smoke: SKIP {case}: this suite states the Linux x86_64 artifact; this host is \
         {os}/{arch}"
    );
    false
}

/// The host's own `git`, named by the one directory a child's `PATH` must carry to reach it. A
/// checkout's identity is read by running `git` (`sangkar_core::registry`), so the linked-worktree
/// cases cannot run on the empty `PATH` the interpreter cases use: with no `git` the child sees no
/// Git family at all and would refuse the copy instead of repairing it.
fn git_directory() -> PathBuf {
    let name = if cfg!(windows) { "git.exe" } else { "git" };
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path)
        .map(|directory| directory.join(name))
        .find(|candidate| candidate.is_file())
        .and_then(|candidate| candidate.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| {
            panic!("no {name} on this host's PATH; the linked-worktree fixtures need one")
        })
}

/// One machine: the home a run may write, the working directory it starts in, one directory that is
/// its whole `PATH`, and the data dir its graph goes in.
struct Machine {
    root: TempDir,
    /// The child's whole `PATH`: empty for the interpreter cases, and the host's `git` directory for
    /// the checkout-identity cases, whose fixtures cannot be told apart without it.
    path: PathBuf,
}

impl Machine {
    fn new(label: &str) -> Self {
        let root = TempDir::new(label);
        for name in ["home", "work", "empty-path", "data"] {
            fs::create_dir_all(root.join(name)).expect("create a machine directory");
        }
        let path = root.join("empty-path");
        Self { root, path }
    }

    /// The same machine with `git` reachable, and nothing else about it changed: the home, the
    /// working directory and the two variables are what every case gets.
    fn with_git(label: &str) -> Self {
        let mut machine = Self::new(label);
        machine.path = git_directory();
        machine
    }

    fn home(&self) -> PathBuf {
        self.root.join("home")
    }

    /// The directory a run starts in: not the checkout, so autodetection and a relative argument
    /// cannot reach a tree this test did not choose.
    fn work(&self) -> PathBuf {
        self.root.join("work")
    }

    fn data_dir(&self) -> PathBuf {
        self.root.join("data")
    }

    /// The two globals every case passes: the tree under test, and a data dir this machine owns.
    /// Never the fixture's own `.sangkar` — a checked-in tree is not a place to write a database.
    fn globals(&self) -> Vec<String> {
        vec![
            "--repo-root".to_owned(),
            fixture().display().to_string(),
            "--data-dir".to_owned(),
            self.data_dir().display().to_string(),
        ]
    }

    /// One child on this machine's environment: `PATH` and `HOME` and nothing else.
    fn command(&self, argv: &[String]) -> Command {
        let mut command = Command::new(SANGGAR);
        command
            .args(argv)
            .current_dir(self.work())
            .env_clear()
            .env("PATH", &self.path)
            .env("HOME", self.home())
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        command
    }

    /// One tool invocation: the name, the two globals, `--json`, then the tool's own arguments.
    fn run_tool(&self, tool: &str, args: &[&str]) -> Run {
        let mut argv = vec![tool.to_owned()];
        argv.extend(self.globals());
        argv.push("--json".to_owned());
        argv.extend(args.iter().map(|arg| (*arg).to_owned()));
        self.run(&argv)
    }

    /// One verb invocation — the commands that own their answer instead of writing an envelope —
    /// with the same two globals.
    fn run_verb(&self, verb: &str, args: &[&str]) -> Run {
        let mut argv = vec![verb.to_owned()];
        argv.extend(self.globals());
        argv.extend(args.iter().map(|arg| (*arg).to_owned()));
        self.run(&argv)
    }

    fn run(&self, argv: &[String]) -> Run {
        let output = self
            .command(argv)
            .output()
            .unwrap_or_else(|error| panic!("cannot start {SANGGAR}: {error}"));
        Run {
            code: output.status.code().unwrap_or(-1),
            stdout: String::from_utf8(output.stdout).expect("stdout is UTF-8"),
            stderr: String::from_utf8(output.stderr).expect("stderr is UTF-8"),
        }
    }

    /// One MCP session: `frames` written to a pipe, the pipe closed, the process waited for. EOF on
    /// stdin is the shutdown signal this server documents, and it is how the recording's client
    /// ended its session — a kill would leave the exit code out of the answer.
    fn session(&self, frames: &str) -> Run {
        let mut argv = vec!["mcp".to_owned()];
        argv.extend(self.globals());
        let mut child = self
            .command(&argv)
            .stdin(Stdio::piped())
            .spawn()
            .unwrap_or_else(|error| panic!("cannot start {SANGGAR} mcp: {error}"));
        {
            let mut pipe = child.stdin.take().expect("stdin is piped");
            pipe.write_all(frames.as_bytes())
                .expect("write the session");
            // Dropped, not flushed: EOF is the client-gone signal this server shuts down on.
        }
        let output = child
            .wait_with_output()
            .unwrap_or_else(|error| panic!("cannot wait for {SANGGAR} mcp: {error}"));
        Run {
            code: output.status.code().unwrap_or(-1),
            stdout: String::from_utf8(output.stdout).expect("stdout is UTF-8"),
            stderr: String::from_utf8(output.stderr).expect("stderr is UTF-8"),
        }
    }
}

/// What one invocation answered.
struct Run {
    code: i32,
    stdout: String,
    stderr: String,
}

impl Run {
    /// The run exited 0. The failure carries the child's stderr, because a stripped environment
    /// fails as a missing file rather than as a sentence.
    fn exited_zero(&self, what: &str) {
        assert_eq!(
            self.code,
            0,
            "{what} exited {} (0 expected); stderr was:\n{}",
            self.code,
            self.stderr.trim_end()
        );
    }

    /// The one JSON envelope a tool writes on stdout.
    fn envelope(&self, what: &str) -> Value {
        serde_json::from_str(&self.stdout).unwrap_or_else(|error| {
            panic!("{what} wrote no JSON envelope ({error}): {:?}", self.stdout)
        })
    }
}

/// The recorded session's client frames, and the bytes a client writes for them.
///
/// `mcp_session.ndjson` records both directions as `{"dir", "raw", …}`, so the replay is its `c2s`
/// half, one frame per line — the same extraction `tests/mcp_surface.rs` makes, so both suites
/// replay one oracle instead of two derivations of it.
fn recorded_session() -> (Vec<Value>, String) {
    let path = rust_tests().join("vectors").join("mcp_session.ndjson");
    let recording = fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("cannot read {}: {error}", path.display()));
    let mut sent = Vec::new();
    let mut stdin = String::new();
    for line in recording.lines().filter(|line| !line.trim().is_empty()) {
        let record: Value = serde_json::from_str(line).expect("a recorded line");
        if record["dir"] != "c2s" {
            continue;
        }
        let raw = record["raw"].as_str().expect("a recorded frame");
        let frame: Value = serde_json::from_str(raw).expect("a client frame");
        stdin.push_str(&serde_json::to_string(&frame).expect("a client frame serialises"));
        stdin.push('\n');
        sent.push(frame);
    }
    assert!(
        !sent.is_empty(),
        "the recording at {} carries no client frames",
        path.display()
    );
    (sent, stdin)
}

#[test]
fn the_status_answer_survives_a_path_with_no_interpreter_on_it() {
    if !on_the_release_target("the empty-PATH cases") {
        return;
    }
    // The record this suite exists to produce: how large the artifact is that answers, indexes and
    // serves with no interpreter beside it.
    let size = fs::metadata(SANGGAR)
        .unwrap_or_else(|error| panic!("cannot stat {SANGGAR}: {error}"))
        .len();
    println!("binary_smoke: {SANGGAR} is {size} bytes");

    let machine = Machine::new("status");
    let ran = machine.run_verb("status", &[]);
    ran.exited_zero("sangkar status on a data dir with no graph");
    // Before the first publish `status` answers the bare line an operator reads rather than an
    // envelope, and the line naming the file it looked for is what makes exit 0 mean "answered"
    // instead of "did nothing" — it also proves `--data-dir` reached the store.
    let graph = machine.data_dir().join("graph.db");
    assert!(
        ran.stdout.contains(&graph.display().to_string()),
        "sangkar status did not name the graph it looked for at {}; stdout was {:?}",
        graph.display(),
        ran.stdout
    );

    // `status --json` on the same empty data dir is an envelope: `bootstrapping`, exit 1.
    let json = machine.run_tool("status", &[]);
    assert_eq!(
        json.code, 1,
        "cold status --json must exit 1: {:?}",
        json.stdout
    );
    let envelope: serde_json::Value =
        serde_json::from_str(json.stdout.trim_end()).expect("one JSON line on stdout");
    assert_eq!(envelope["status"], "bootstrapping");
}

#[test]
fn the_index_verb_publishes_a_graph_with_nothing_on_the_path_but_an_empty_directory() {
    if !on_the_release_target("the empty-PATH cases") {
        return;
    }
    let machine = Machine::new("index");
    let ran = machine.run_verb("index", &[]);
    ran.exited_zero("sangkar index on the polyglot fixture");
    // The bootstrap verb's contract is its exit code: the recorded golden
    // (`rust/tests/golden/polyglot/index.json`) carries no stdout, and a worker that printed there
    // would corrupt the session that spawned it.
    assert!(
        ran.stdout.is_empty(),
        "sangkar index wrote {:?} on stdout",
        ran.stdout
    );
    let graph = machine.data_dir().join("graph.db");
    let published = fs::metadata(&graph)
        .unwrap_or_else(|error| panic!("the publish left no {}: {error}", graph.display()));
    assert!(
        published.is_file() && published.len() > 0,
        "{} is not a database with bytes in it",
        graph.display()
    );
}

#[test]
fn every_tool_answers_the_published_graph_with_no_interpreter_on_the_path() {
    if !on_the_release_target("the empty-PATH cases") {
        return;
    }
    let machine = Machine::new("tools");
    machine
        .run_verb("index", &[])
        .exited_zero("the publish that makes the graph the tools read");

    for (tool, args) in ENVELOPE_TOOLS {
        let ran = machine.run_tool(tool, args);
        ran.exited_zero(&format!("sangkar {tool} {}", args.join(" ")));
        let envelope = ran.envelope(tool);
        let status = envelope["status"].as_str().unwrap_or_else(|| {
            panic!("sangkar {tool} answered no string status: {:?}", ran.stdout)
        });
        // A miss is a legitimate answer (`not_found`); a failure is not, because these arguments are
        // the goldens' own and the graph they read is the one this machine just published.
        assert_ne!(
            status,
            "error",
            "sangkar {tool} answered an error envelope: {}",
            ran.stdout.trim_end()
        );
        // `impact` folds freshness into its wire `meta` object; every other tool keeps `read_status`.
        let generation = if tool == "impact" {
            envelope["meta"]["generation"].as_str().unwrap_or_default()
        } else {
            envelope["read_status"]["generation"]
                .as_str()
                .unwrap_or_default()
        };
        assert!(
            !generation.is_empty(),
            "sangkar {tool} answered without a generation, so it read no published graph: {}",
            ran.stdout.trim_end()
        );
    }
}

#[test]
fn the_recorded_session_replays_as_newline_delimited_json_with_nothing_else_on_stdout() {
    if !on_the_release_target("the empty-PATH cases") {
        return;
    }
    let machine = Machine::new("mcp");
    let (sent, stdin) = recorded_session();
    let ran = machine.session(&stdin);
    ran.exited_zero("a recorded MCP session that ends on stdin EOF");

    assert!(
        !ran.stdout.contains('\r'),
        "stdout carried a carriage return, which no MCP frame may"
    );
    assert!(
        !ran.stdout.contains("Content-Length"),
        "the transport framed with a Content-Length header instead of a newline"
    );
    assert!(
        ran.stdout.ends_with('\n'),
        "stdout did not end on a frame terminator: {:?}",
        &ran.stdout[ran.stdout.len().saturating_sub(80)..]
    );
    let body = &ran.stdout[..ran.stdout.len() - 1];
    assert!(
        !body.contains("\n\n"),
        "stdout carried a blank line between frames"
    );

    let mut answered = Vec::new();
    for line in body.lines() {
        let frame: Value = serde_json::from_str(line)
            .unwrap_or_else(|error| panic!("a stdout line is not JSON ({error}): {line}"));
        assert!(
            frame.is_object(),
            "every response is one JSON object, not {frame}"
        );
        assert_eq!(
            frame["jsonrpc"], "2.0",
            "every frame is a JSON-RPC 2.0 message"
        );
        answered.push(
            frame["id"]
                .as_u64()
                .unwrap_or_else(|| panic!("a response carries no numeric id: {line}")),
        );
    }

    // Keyed by id, never by arrival order: the transport dispatches concurrently, which the
    // protocol allows and the recording measured. Equality of the two sets states both halves —
    // every request with an id answered once, and the notification answered not at all.
    let mut requested: Vec<u64> = sent
        .iter()
        .filter_map(|frame| frame["id"].as_u64())
        .collect();
    assert_eq!(
        answered.len(),
        requested.len(),
        "the session answered {} frames for {} id-bearing requests; stdout was:\n{}",
        answered.len(),
        requested.len(),
        ran.stdout
    );
    answered.sort_unstable();
    requested.sort_unstable();
    assert_eq!(
        answered, requested,
        "the session answered a different set of ids than the recording asked"
    );
    println!(
        "binary_smoke: replayed {} client frames, answered {}",
        sent.len(),
        answered.len()
    );
}

#[test]
fn the_binary_ships_with_no_wasm_node_or_node_modules_beside_it() {
    let binary = fs::canonicalize(SANGGAR)
        .unwrap_or_else(|error| panic!("cannot resolve {SANGGAR}: {error}"));
    let metadata = fs::metadata(&binary)
        .unwrap_or_else(|error| panic!("cannot stat {}: {error}", binary.display()));
    assert!(
        metadata.is_file() && metadata.len() > 0,
        "{} is not a file with bytes in it",
        binary.display()
    );

    // The directory an install would ship: anything the binary had to load from beside itself would
    // have to sit here, and none of these three is something a native-only artifact needs.
    let directory = binary
        .parent()
        .unwrap_or_else(|| panic!("{} has no parent directory", binary.display()));
    let mut assets = Vec::new();
    for entry in fs::read_dir(directory)
        .unwrap_or_else(|error| panic!("cannot read {}: {error}", directory.display()))
    {
        let entry = entry.expect("a readable directory entry");
        let name = entry.file_name().to_string_lossy().into_owned();
        if name == "node_modules" || name.ends_with(".wasm") || name.ends_with(".node") {
            assets.push(name);
        }
    }
    assets.sort();
    assert!(
        assets.is_empty(),
        "{} carries assets a native-only binary would not need: {}",
        directory.display(),
        assets.join(", ")
    );

    // The file itself is a native executable, not a script with an interpreter line: on the release
    // target that is the ELF magic, and a shebang would fail it.
    if std::env::consts::OS == "linux" {
        let mut magic = [0u8; 4];
        fs::File::open(&binary)
            .and_then(|mut file| file.read_exact(&mut magic))
            .unwrap_or_else(|error| {
                panic!("cannot read the head of {}: {error}", binary.display())
            });
        assert_eq!(
            &magic,
            b"\x7fELF",
            "{} does not start with the ELF magic a Linux executable carries",
            binary.display()
        );
    }
}

/// A one-file Rust tree whose `alpha` calls `beta`: small enough that a fresh, complete graph answers
/// `trace` with an exact total, which is the control the identity cases compare against.
const TINY_SOURCE: &str =
    "pub fn alpha(x: u32) -> u32 {\n    beta(x)\n}\n\npub fn beta(x: u32) -> u32 {\n    x + 1\n}\n";

/// Writes the tiny tree at `tree`, the one tree every identity case indexes.
fn write_tree(tree: &Path) {
    fs::create_dir_all(tree.join("src")).expect("create the tree");
    fs::write(tree.join("src").join("lib.rs"), TINY_SOURCE).expect("write the source");
}

/// One tool invocation against an explicit tree and data dir, with `--json`, on the empty-`PATH`
/// machine: the same argv shape the CLI's identity guard sees.
fn run_at(machine: &Machine, tool: &str, tree: &Path, data: &Path, args: &[&str]) -> Run {
    let mut argv = vec![tool.to_owned()];
    argv.extend([
        "--repo-root".to_owned(),
        tree.display().to_string(),
        "--data-dir".to_owned(),
        data.display().to_string(),
        "--json".to_owned(),
    ]);
    argv.extend(args.iter().map(|arg| (*arg).to_owned()));
    machine.run(&argv)
}

/// Indexes the tiny tree at `tree` into `data`, the publish every identity case starts from.
fn index_tiny(machine: &Machine, tree: &Path, data: &Path) {
    write_tree(tree);
    let mut argv = vec!["index".to_owned()];
    argv.extend([
        "--repo-root".to_owned(),
        tree.display().to_string(),
        "--data-dir".to_owned(),
        data.display().to_string(),
        "--yes".to_owned(),
    ]);
    machine
        .run(&argv)
        .exited_zero("the publish the identity case reads");
}

#[test]
fn a_moved_recorded_root_is_served_with_root_mismatch_and_gte_on_trace_and_status() {
    if !on_the_release_target("the identity cases") {
        return;
    }
    let machine = Machine::new("moved-root");
    let old_tree = machine.root.join("tree-old");
    let old_data = machine.root.join("data-old");
    index_tiny(&machine, &old_tree, &old_data);

    // The tree moved: the recorded root no longer exists. The graph is carried to a new tree and
    // data dir, so the only difference the guard can see is the recorded path.
    let new_tree = machine.root.join("tree-new");
    let new_data = machine.root.join("data-new");
    write_tree(&new_tree);
    fs::create_dir_all(&new_data).expect("create the moved data dir");
    fs::copy(old_data.join("graph.db"), new_data.join("graph.db")).expect("carry the graph");
    fs::remove_dir_all(&old_tree).expect("move the old tree away");

    let trace = run_at(
        &machine,
        "trace",
        &new_tree,
        &new_data,
        &["--query", "alpha", "--depth", "1"],
    );
    trace.exited_zero("sangkar trace on a moved tree");
    let envelope = trace.envelope("trace");
    assert_eq!(envelope["read_status"]["stale"], Value::Bool(true));
    assert_eq!(envelope["read_status"]["stale_reason"], "root_mismatch");
    assert!(envelope["read_status"].get("decisive").is_none());
    assert_eq!(envelope["totals"]["total_relation"], "gte");

    let status = run_at(&machine, "status", &new_tree, &new_data, &[]);
    status.exited_zero("sangkar status on a moved tree");
    let envelope = status.envelope("status");
    assert_eq!(envelope["read_status"]["stale_reason"], "root_mismatch");
    assert!(envelope["read_status"].get("decisive").is_none());
}

#[test]
fn a_recorded_root_that_still_exists_is_refused_with_wrong_project_db() {
    if !on_the_release_target("the identity cases") {
        return;
    }
    let machine = Machine::new("wrong-root");
    let owner = machine.root.join("tree-owner");
    let owner_data = machine.root.join("data-owner");
    index_tiny(&machine, &owner, &owner_data);
    let other = machine.root.join("tree-other");
    write_tree(&other);

    // The owner's graph, read under a tree that still exists and is not the owner.
    let ran = run_at(
        &machine,
        "trace",
        &other,
        &owner_data,
        &["--query", "alpha"],
    );
    assert_eq!(
        ran.code, 1,
        "a refused graph exits 1; stderr: {}",
        ran.stderr
    );
    assert!(
        ran.stdout.is_empty(),
        "a refusal writes no envelope: {}",
        ran.stdout
    );
    assert!(
        ran.stderr.contains("belongs to"),
        "the refusal names the owning tree: {}",
        ran.stderr
    );
}

#[test]
fn a_canonically_equal_recorded_root_is_fresh_and_keeps_an_exact_total() {
    if !on_the_release_target("the identity cases") {
        return;
    }
    let machine = Machine::new("equal-root");
    let tree = machine.root.join("tree");
    let data = machine.root.join("data");
    index_tiny(&machine, &tree, &data);

    // The same tree spelled with a trailing `/.`: canonically equal, so no disclosure.
    let spelled = PathBuf::from(format!("{}/.", tree.display()));
    let ran = run_at(
        &machine,
        "trace",
        &spelled,
        &data,
        &["--query", "alpha", "--depth", "1"],
    );
    ran.exited_zero("sangkar trace on the recorded tree");
    let envelope = ran.envelope("trace");
    assert_eq!(envelope["read_status"]["stale"], Value::Bool(false));
    assert!(envelope["read_status"].get("decisive").is_none());
    assert_eq!(envelope["coverage"]["complete"], Value::Bool(true));
    assert_eq!(envelope["totals"]["total_relation"], "eq");
}

/// The one file both checkouts carry, one only the primary carries, and one only the worktree
/// carries. Each symbol is a single token on purpose: the index answers a search with the caller's
/// own phrase, so a name that split into tokens another row also carries could answer a question
/// about a row it does not describe.
const SHARED_FILE: &str = "src/shared.py";
const SHARED_SOURCE: &str = "def sharedanchor():\n    return 1\n";
const PRIMARY_FILE: &str = "src/primary_side.py";
const PRIMARY_SOURCE: &str = "def primaryanchor():\n    return 2\n";
const WORKTREE_FILE: &str = "src/worktree_side.py";
const WORKTREE_SOURCE: &str = "def worktreeanchor():\n    return 3\n";

/// Runs `git` in `cwd` with a fixed identity, so the fixtures need no developer configuration.
fn git(cwd: &Path, args: &[&str]) {
    let status = Command::new("git")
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
        .status()
        .expect("run git");
    assert!(status.success(), "git {args:?} failed in {}", cwd.display());
}

/// A primary checkout with one empty commit, and one detached linked worktree beside it: two trees
/// of one Git family, which is the family rule the repair is allowed to cross.
fn linked_worktree(machine: &Machine) -> (PathBuf, PathBuf) {
    let primary = machine.root.join("main");
    fs::create_dir_all(&primary).expect("create the primary checkout");
    git(&primary, &["init", "-q"]);
    git(&primary, &["commit", "-q", "--allow-empty", "-m", "init"]);
    let worktree = machine.root.join("wt");
    let spelled = worktree.to_str().expect("a UTF-8 temp path").to_owned();
    git(
        &primary,
        &["worktree", "add", "-q", "--detach", spelled.as_str()],
    );
    (primary, worktree)
}

/// Writes one source per `(relative path, content)` pair under `tree`.
fn write_sources(tree: &Path, files: &[(&str, &str)]) {
    for (relative, content) in files {
        let absolute = tree.join(relative);
        fs::create_dir_all(absolute.parent().expect("a source file has a directory"))
            .expect("create the source's directory");
        fs::write(&absolute, content).expect("write the source file");
    }
}

/// Commits everything in `root`, so the checkout is clean and its graph records the commit it was
/// built at rather than a pending change.
fn commit_all(root: &Path) {
    git(root, &["add", "-A"]);
    git(root, &["commit", "-q", "-m", "sources"]);
}

/// Copies a published graph into `checkout`'s data dir, the way a copied-in graph arrives.
fn copy_graph(from: &Path, checkout: &Path) {
    let data_dir = checkout.join(".sangkar");
    fs::create_dir_all(&data_dir).expect("create the copy's data directory");
    fs::copy(
        from.join(".sangkar").join("graph.db"),
        data_dir.join("graph.db"),
    )
    .expect("copy the graph");
}

/// One `index` run against `tree`, with the data dir the product defaults to for a checkout and the
/// registration these cases must not need.
fn index_at(machine: &Machine, tree: &Path, extra: &[&str]) -> Run {
    let mut argv = vec![
        "index".to_owned(),
        "--repo-root".to_owned(),
        tree.display().to_string(),
        "--no-register".to_owned(),
    ];
    argv.extend(extra.iter().map(|arg| (*arg).to_owned()));
    machine.run(&argv)
}

/// The path a publish records as a checkout's root: canonical, with no verbatim prefix.
fn canonical(root: &Path) -> String {
    fs::canonicalize(root)
        .unwrap_or_else(|error| panic!("cannot canonicalize {}: {error}", root.display()))
        .display()
        .to_string()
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

/// The stage files a publish would leave in a data dir; a refusal leaves none.
fn stage_files(data_dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(data_dir)
        .expect("list the data directory")
        .map(|entry| {
            entry
                .expect("read a directory entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .filter(|name| name.contains(".stage."))
        .collect();
    names.sort();
    names
}

/// The machine-level registry: `${XDG_CONFIG_HOME:-$HOME/.config}/sangkar/sangkar.json`, `None`
/// while no run has written one. The machine carries `HOME` and nothing else, so the registry lands
/// under the temporary home and nowhere else.
fn registry_file(machine: &Machine) -> Option<Vec<u8>> {
    fs::read(
        machine
            .home()
            .join(".config")
            .join("sangkar")
            .join("sangkar.json"),
    )
    .ok()
}

#[test]
fn a_copied_graph_is_repaired_by_the_cli_into_the_worktree_identity() {
    if !on_the_release_target("the repair cases") {
        return;
    }
    let machine = Machine::with_git("repair");
    let (primary, worktree) = linked_worktree(&machine);

    // The primary's own graph, published by the same binary whose repair path this case measures.
    write_sources(
        &primary,
        &[(SHARED_FILE, SHARED_SOURCE), (PRIMARY_FILE, PRIMARY_SOURCE)],
    );
    index_at(&machine, &primary, &[]).exited_zero("the primary checkout's publish");
    let primary_graph = primary.join(".sangkar").join("graph.db");
    let primary_before = snapshot(&primary_graph);
    let registry_before = registry_file(&machine);

    // The worktree's tree: the shared file, its own file, and not the primary's.
    write_sources(
        &worktree,
        &[
            (SHARED_FILE, SHARED_SOURCE),
            (WORKTREE_FILE, WORKTREE_SOURCE),
        ],
    );
    commit_all(&worktree);
    copy_graph(&primary, &worktree);

    // The copy is really there and really the primary's: reading it here is refused by the identity
    // guard, and `index` is the one path allowed to take a same-family copy over.
    let copied = run_at(
        &machine,
        "status",
        &worktree,
        &worktree.join(".sangkar"),
        &[],
    );
    assert_eq!(
        copied.code,
        1,
        "a copied graph read under the worktree is refused; stderr was:\n{}",
        copied.stderr.trim_end()
    );
    assert!(
        copied.stdout.is_empty(),
        "a refusal writes no envelope: {}",
        copied.stdout
    );
    assert!(
        copied.stderr.contains("belongs to")
            && copied.stderr.contains(canonical(&primary).as_str()),
        "the refusal does not name the checkout the copy records; stderr was:\n{}",
        copied.stderr.trim_end()
    );

    // The case under test: a copy from the same Git family, with no `--force` and no registration.
    let repaired = index_at(&machine, &worktree, &[]);
    repaired.exited_zero("sangkar index on a linked worktree carrying a copied graph");
    assert!(
        repaired.stdout.is_empty(),
        "sangkar index wrote {:?} on stdout; the worker's stderr is the report",
        repaired.stdout
    );

    // The store now describes this checkout: fresh, and rooted at the worktree.
    let data = worktree.join(".sangkar");
    let status = run_at(&machine, "status", &worktree, &data, &[]);
    status.exited_zero("sangkar status after the repair");
    let envelope = status.envelope("status");
    assert_eq!(
        envelope["read_status"]["stale"],
        Value::Bool(false),
        "the repaired graph is not fresh: {}",
        status.stdout.trim_end()
    );
    assert!(
        envelope["read_status"].get("stale_reason").is_none(),
        "a fresh answer carries no stale_reason: {}",
        status.stdout.trim_end()
    );
    assert_eq!(
        envelope["payload"]["project"]["root"],
        canonical(&worktree),
        "the graph still records another checkout as its root: {}",
        status.stdout.trim_end()
    );

    // Contents, not identity: a symbol only the worktree's tree carries is found, and one only the
    // primary's tree carried is not — rows served from the copy would answer the second one.
    let found = run_at(
        &machine,
        "search",
        &worktree,
        &data,
        &["--query", "worktreeanchor"],
    );
    found.exited_zero("sangkar search for the worktree's own symbol");
    let envelope = found.envelope("search");
    assert_eq!(
        envelope["status"],
        "ok",
        "the worktree's own symbol is not in the repaired graph: {}",
        found.stdout.trim_end()
    );
    let rows = envelope["payload"]["results"]
        .as_array()
        .unwrap_or_else(|| panic!("search answered no results list: {}", found.stdout));
    assert!(
        !rows.is_empty(),
        "search answered ok with no result: {}",
        found.stdout.trim_end()
    );
    assert!(
        rows.iter().all(|row| row["file"] == WORKTREE_FILE),
        "search answered a row from a file the worktree does not carry: {}",
        found.stdout.trim_end()
    );

    let miss = run_at(
        &machine,
        "search",
        &worktree,
        &data,
        &["--query", "primaryanchor"],
    );
    miss.exited_zero("a search miss is an answer, not a failure");
    let envelope = miss.envelope("search");
    assert_eq!(
        envelope["status"],
        "not_found",
        "the copy's rows answered a file the worktree does not carry: {}",
        miss.stdout.trim_end()
    );
    assert!(
        envelope["payload"]["results"]
            .as_array()
            .is_some_and(Vec::is_empty),
        "a not_found answer carries no results: {}",
        miss.stdout.trim_end()
    );

    // Nothing outside the worktree moved: the graph this repair read from, and the registry.
    assert_eq!(
        snapshot(&primary_graph),
        primary_before,
        "the repair wrote the primary checkout's graph"
    );
    assert_eq!(
        registry_file(&machine),
        registry_before,
        "an index run with --no-register wrote the registry"
    );
    assert!(
        data.join("graph.db").is_file(),
        "the repair published no graph at {}",
        data.join("graph.db").display()
    );

    // The control for the miss above: the primary's own graph answers that symbol, so the worktree's
    // silence is missing rows rather than a query this index cannot express.
    let control = run_at(
        &machine,
        "search",
        &primary,
        &primary.join(".sangkar"),
        &["--query", "primaryanchor"],
    );
    control.exited_zero("sangkar search against the primary checkout's own graph");
    assert_eq!(
        control.envelope("search")["status"],
        "ok",
        "the primary's own graph does not answer its own symbol: {}",
        control.stdout.trim_end()
    );
}

#[test]
fn a_foreign_graph_is_refused_by_the_cli_even_when_forced() {
    if !on_the_release_target("the repair cases") {
        return;
    }
    let machine = Machine::with_git("foreign");

    // A graph published by an unrelated repository: a real checkout with no Git common dir shared
    // with the tree that will carry its copy.
    let foreign = machine.root.join("foreign");
    fs::create_dir_all(&foreign).expect("create the foreign checkout");
    git(&foreign, &["init", "-q"]);
    git(&foreign, &["commit", "-q", "--allow-empty", "-m", "init"]);
    write_sources(&foreign, &[(SHARED_FILE, SHARED_SOURCE)]);
    index_at(&machine, &foreign, &[]).exited_zero("the foreign repository's publish");

    // This checkout's data dir holds nothing but the copy.
    let checkout = machine.root.join("target");
    write_sources(&checkout, &[(SHARED_FILE, SHARED_SOURCE)]);
    let data = checkout.join(".sangkar");
    fs::create_dir_all(&data).expect("create the checkout's data directory");
    let graph = data.join("graph.db");
    fs::copy(foreign.join(".sangkar").join("graph.db"), &graph).expect("copy the foreign graph");
    let before = snapshot(&graph);

    // `--force` asks for a rebuild of this checkout's graph; it does not ask for someone else's.
    let forced = index_at(&machine, &checkout, &["--force"]);
    assert_ne!(
        forced.code, 0,
        "a foreign graph is refused, not repaired; stdout was {:?}",
        forced.stdout
    );
    assert!(
        forced.stdout.is_empty(),
        "a refusal writes no report on stdout: {:?}",
        forced.stdout
    );
    assert!(
        forced.stderr.contains("not in this checkout's Git family"),
        "the refusal names the family the graph is not in; stderr was:\n{}",
        forced.stderr.trim_end()
    );

    assert_eq!(
        snapshot(&graph),
        before,
        "the refused run wrote the graph it refused"
    );
    assert_eq!(
        stage_files(&data),
        Vec::<String>::new(),
        "the refused run left a stage behind in {}",
        data.display()
    );
    assert!(
        !data.join("write.lock").exists(),
        "the refused run left its write lock behind in {}",
        data.display()
    );
}
