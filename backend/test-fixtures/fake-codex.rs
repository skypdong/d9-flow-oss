//! Guarded std-only Codex double; compiled by integration tests, never installed or selected by HTTP.

use std::{
    env, fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};
const MARKER: &str = ".d9-test-fake-codex";
const LIMIT: usize = 2 * 1024 * 1024;

/**
 * Quotes captured arguments without introducing a JSON dependency into the standalone fixture.
 */
fn quoted(value: &str) -> String {
    let mut result = String::from("\"");
    for character in value.chars() {
        match character {
            '"' => result.push_str("\\\""),
            '\\' => result.push_str("\\\\"),
            '\n' => result.push_str("\\n"),
            '\r' => result.push_str("\\r"),
            '\t' => result.push_str("\\t"),
            character if character.is_control() => {
                result.push_str(&format!("\\u{:04x}", character as u32))
            }
            character => result.push(character),
        }
    }
    result.push('"');
    result
}

/**
 * Resolves a required literal CLI option using the same split arguments received by a native program.
 */
fn option(arguments: &[String], name: &str) -> PathBuf {
    let offset = arguments
        .iter()
        .position(|value| value == name)
        .expect("required fixture option missing");
    PathBuf::from(
        arguments
            .get(offset + 1)
            .expect("required option value missing"),
    )
}

/**
 * Bounds every read/write to the generated data root named beside this specific copied executable.
 */
fn guarded_root(home: &Path) -> PathBuf {
    assert!(
        home.join(MARKER).is_file(),
        "test-only executable marker required"
    );
    let root = fs::canonicalize(fs::read_to_string(home.join("root.txt")).unwrap().trim()).unwrap();
    let temporary = fs::canonicalize(env::temp_dir()).unwrap();
    assert!(
        root.starts_with(temporary),
        "fixture root must be disposable temporary data"
    );
    assert!(
        fs::canonicalize(env::current_dir().unwrap())
            .unwrap()
            .starts_with(&root)
    );
    root
}

/**
 * Emits a bounded heartbeat for a real descendant which the supervisor must contain.
 */
fn descendant(home: &Path) {
    let _ = guarded_root(home);
    let deadline = Instant::now() + Duration::from_secs(45);
    let mut count = 0;
    while Instant::now() < deadline {
        fs::write(home.join("descendant-heartbeat"), count.to_string()).unwrap();
        count += 1;
        thread::sleep(Duration::from_millis(25));
    }
}

/**
 * Models help/auth locally, otherwise records a real production argv/stdin and writes a staged response.
 */
fn main() {
    let home = env::current_exe().unwrap().parent().unwrap().to_owned();
    assert!(
        home.join(MARKER).is_file(),
        "test-only executable marker required"
    );
    let arguments: Vec<String> = env::args().skip(1).collect();
    if arguments == ["--fixture-descendant"] {
        descendant(&home);
        return;
    }
    if arguments
        .iter()
        .any(|value| value == "--version" || value == "-V")
    {
        println!("codex-cli 0.162.1");
        return;
    }
    if arguments
        .iter()
        .any(|value| value == "--help" || value == "-h")
    {
        println!(
            "--no-daemon --ask-for-approval never exec --ignore-user-config --sandbox read-only --ephemeral --json --output-schema --output-last-message --skip-git-repo-check"
        );
        return;
    }
    if arguments
        .windows(2)
        .any(|values| values == ["login", "status"])
    {
        println!("Configured fixture authentication");
        return;
    }
    let root = guarded_root(&home);
    assert!(
        arguments.iter().any(|value| value == "exec"),
        "only guarded fake exec is supported"
    );
    let workspace = fs::canonicalize(option(&arguments, "-C")).unwrap();
    assert!(workspace.starts_with(&root));
    let output = option(&arguments, "--output-last-message");
    assert!(
        fs::canonicalize(output.parent().unwrap())
            .unwrap()
            .starts_with(&workspace)
    );
    let schema = fs::canonicalize(option(&arguments, "--output-schema")).unwrap();
    assert!(schema.starts_with(&root));
    let stage = output.file_name().unwrap().to_string_lossy().into_owned();
    let attempt = workspace.ancestors().nth(3).unwrap().file_name().unwrap();
    let captures = home.join("captures").join(attempt);
    fs::create_dir_all(&captures).unwrap();
    let mut calls = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(captures.join("invocations.log"))
        .unwrap();
    writeln!(calls, "{stage}").unwrap();
    let call = captures.join(&stage);
    fs::create_dir(&call).expect("a stage must never be retried automatically");
    fs::write(
        call.join("argv.json"),
        format!(
            "[{}]",
            arguments
                .iter()
                .map(|value| quoted(value))
                .collect::<Vec<_>>()
                .join(",")
        ),
    )
    .unwrap();
    fs::write(
        call.join("cwd.txt"),
        env::current_dir().unwrap().to_string_lossy().as_bytes(),
    )
    .unwrap();
    let mut prompt = Vec::new();
    io::stdin()
        .take((LIMIT + 1) as u64)
        .read_to_end(&mut prompt)
        .unwrap();
    assert!(prompt.len() <= LIMIT, "unbounded stdin");
    fs::write(call.join("stdin.txt"), &prompt).unwrap();
    let mode = fs::read_to_string(home.join("mode.txt")).unwrap();
    let mode = mode.trim();
    println!(
        "{{\"type\":\"fixture.started\",\"stage\":{}}}",
        quoted(&stage)
    );
    eprintln!("guarded fake Codex stderr");
    io::stdout().flush().unwrap();
    io::stderr().flush().unwrap();
    if mode == "verbose" {
        let bytes = vec![b'x'; LIMIT];
        io::stdout().write_all(&bytes).unwrap();
        io::stderr().write_all(&bytes).unwrap();
    }
    if mode == "hang-first" || (mode == "hang-assignment" && stage == "orchestrator-decision.json")
    {
        let child = Command::new(env::current_exe().unwrap())
            .arg("--fixture-descendant")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        fs::write(home.join("descendant.pid"), child.id().to_string()).unwrap();
        let deadline = Instant::now() + Duration::from_secs(45);
        while Instant::now() < deadline {
            fs::write(home.join("cli-heartbeat"), format!("{:?}", Instant::now())).unwrap();
            thread::sleep(Duration::from_millis(25));
        }
        std::process::exit(8);
    }
    if mode == "missing" {
        return;
    }
    if mode == "malformed" {
        fs::write(output, "{malformed").unwrap();
        return;
    }
    if mode == "oversized" {
        fs::write(output, vec![b'x'; LIMIT * 5]).unwrap();
        return;
    }
    let template = fs::read_to_string(home.join("responses").join(&stage)).unwrap();
    let ticket = workspace.file_name().unwrap().to_string_lossy();
    let content = template
        .replace("\"__TICKET_KEY__\"", &quoted(&ticket))
        .replace("\"__RUN_FOLDER__\"", &quoted(&workspace.to_string_lossy()));
    fs::write(output, content).unwrap();
    if mode == "nonzero" {
        std::process::exit(7);
    }
    println!(
        "{{\"type\":\"fixture.completed\",\"stage\":{}}}",
        quoted(&stage)
    );
}
