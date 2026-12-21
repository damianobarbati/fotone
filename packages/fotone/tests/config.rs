use serde_json::json;
use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::TcpStream,
    path::PathBuf,
    process::{Child, Command, Output, Stdio},
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
    thread,
    time::Duration,
};

static NEXT_FIXTURE: AtomicU64 = AtomicU64::new(0);

struct Fixture {
    directory: PathBuf,
    child: Option<Child>,
}

impl Fixture {
    fn new() -> Self {
        let id = NEXT_FIXTURE.fetch_add(1, Ordering::Relaxed);
        let directory =
            std::env::temp_dir().join(format!("fotone-config-{}-{id}", std::process::id()));
        fs::create_dir_all(directory.join("dist")).expect("fixture directory");
        let fixture = Self {
            directory,
            child: None,
        };
        fixture.write("dist/index.html", "config home");
        fixture
    }

    fn write(&self, path: &str, content: &str) {
        fs::write(self.directory.join(path), content).expect("fixture file");
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_fotone"));
        command
            .args(args)
            .current_dir(&self.directory)
            .env_remove("HOST")
            .env_remove("PORT")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        command
    }

    fn output(&self, args: &[&str]) -> Output {
        self.command(args).output().expect("command output")
    }

    fn start(&mut self, args: &[&str]) -> u16 {
        let mut child = self.command(args).spawn().expect("server process");
        let stdout = child.stdout.take().expect("server stdout");
        self.child = Some(child);
        let (sender, receiver) = mpsc::channel();
        thread::spawn(move || {
            let mut line = String::new();
            let mut reader = BufReader::new(stdout);
            reader.read_line(&mut line).expect("startup output");
            let _ = sender.send(line);
            let _ = std::io::copy(&mut reader, &mut std::io::sink());
        });
        let line = receiver
            .recv_timeout(Duration::from_secs(5))
            .expect("server startup");
        line.trim()
            .strip_prefix("Listening on http://127.0.0.1:")
            .expect("listening address")
            .parse()
            .expect("port")
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        if let Some(child) = &mut self.child {
            let _ = child.kill();
            let _ = child.wait();
        }
        let _ = fs::remove_dir_all(&self.directory);
    }
}

fn request(port: u16, path: &str) -> String {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect");
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .expect("read timeout");
    write!(
        stream,
        "GET {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n"
    )
    .expect("request");
    let mut response = String::new();
    stream.read_to_string(&mut response).expect("response");
    response
}

#[test]
fn default_config_serves_dist_and_exports_runtime_environment() {
    let mut fixture = Fixture::new();
    fixture.write(".env", "FOTONE_TEST_API=https://example.test\n");
    fixture.write(
        "fotone.json",
        &json!({
            "dist":"./dist", "host":"127.0.0.1", "port":0, "spa":true,
            "publicEnv":["FOTONE_TEST_API"], "cors":true, "coep":true, "pna":true,
            "maxage":60, "immutable":true, "header":["X-Config: yes"],
            "rewrite":["/rewritten=/index.html"], "redirect":["/old=/new=301"]
        })
        .to_string(),
    );
    let port = fixture.start(&[]);
    let response = request(port, "/missing");
    assert!(response.starts_with("HTTP/1.1 200"));
    assert!(response.ends_with("config home"));
    assert!(response.contains("x-config: yes\r\n"));
    assert!(response.contains("access-control-allow-origin: *\r\n"));
    assert!(response.contains("cross-origin-embedder-policy: require-corp\r\n"));
    assert!(response.contains("cross-origin-opener-policy: same-origin\r\n"));
    assert!(response.contains("access-control-allow-private-network: true\r\n"));
    assert!(response.contains("cache-control: public, max-age=60, immutable\r\n"));
    assert!(request(port, "/env").ends_with("{\"FOTONE_TEST_API\":\"https://example.test\"}"));
    assert!(request(port, "/rewritten").ends_with("config home"));
    assert!(request(port, "/old").starts_with("HTTP/1.1 301"));
}

#[test]
fn empty_public_env_disables_endpoint() {
    let mut fixture = Fixture::new();
    fixture.write(
        "fotone.json",
        r#"{"dist":"./dist","host":"127.0.0.1","port":0,"publicEnv":[]}"#,
    );
    let port = fixture.start(&[]);
    assert!(request(port, "/env").starts_with("HTTP/1.1 404"));
}

#[test]
fn explicit_config_replaces_default_and_uses_working_directory_for_dist() {
    let mut fixture = Fixture::new();
    fixture.write("fotone.json", "invalid default config");
    fs::create_dir(fixture.directory.join("settings")).expect("settings directory");
    fixture.write(
        "settings/custom.json",
        r#"{"dist":"./dist","host":"127.0.0.1"}"#,
    );
    let port = fixture.start(&["--config", "settings/custom.json"]);
    assert!(request(port, "/").ends_with("config home"));
}

#[test]
fn cli_overrides_default_config_and_replaces_repeated_options() {
    let mut fixture = Fixture::new();
    fs::create_dir(fixture.directory.join("cli")).expect("CLI directory");
    fixture.write("cli/index.html", "CLI home");
    fixture.write(
        "fotone.json",
        r#"{
        "dist":"./missing", "host":"invalid.invalid", "port":65535,
        "header":["X-Config: yes"], "spa":"missing.html"
    }"#,
    );
    let port = fixture.start(&[
        "./cli",
        "--host=127.0.0.1",
        "--port=0",
        "--header=X-CLI: yes",
        "--spa",
    ]);
    let response = request(port, "/missing");
    assert!(response.ends_with("CLI home"));
    assert!(response.contains("x-cli: yes\r\n"));
    assert!(!response.contains("x-config:"));
}

#[test]
fn absent_default_config_preserves_cli_startup() {
    let mut fixture = Fixture::new();
    let port = fixture.start(&["./dist", "--host=127.0.0.1"]);
    assert!(request(port, "/").ends_with("config home"));
}

#[test]
fn missing_explicit_config_and_invalid_default_config_fail() {
    let fixture = Fixture::new();
    let output = fixture.output(&["./dist", "--config", "missing.json"]);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("Cannot read configuration"));

    for content in ["{", r#"{"config":"other.json"}"#, r#"{"port":"8080"}"#] {
        fixture.write("fotone.json", content);
        let output = fixture.output(&["./dist"]);
        assert!(!output.status.success());
        assert!(String::from_utf8_lossy(&output.stderr).contains("Invalid JSON configuration"));
    }
}

#[test]
fn config_help_and_version_work_without_dist() {
    let fixture = Fixture::new();
    for (content, expected) in [
        (r#"{"help":true}"#, "Usage:"),
        (r#"{"version":true}"#, env!("CARGO_PKG_VERSION")),
    ] {
        fixture.write("fotone.json", content);
        let output = fixture.output(&[]);
        assert!(output.status.success());
        assert!(String::from_utf8_lossy(&output.stdout).contains(expected));
    }
}

#[test]
fn cli_help_and_version_work_even_with_invalid_config() {
    let fixture = Fixture::new();
    fixture.write("fotone.json", "invalid config");
    for option in ["--help", "--version"] {
        assert!(fixture.output(&[option]).status.success());
    }
}
