//! `hulahoop update` on an unpacked binary, end to end: the unpacked
//! case is every Mac host, and a copy of the built binary in a directory of
//! its own is the same kind here. The binary is always a copy, never
//! `CARGO_BIN_EXE_hulahoop` itself, because a whole release would replace it.
//!
//! The release is a `file://` directory made here and signed with a key made
//! here. Its `hulahoop` is either a `sh` wrapper that sets
//! `HULAHOOP_DEV_VERSION` to the new release and `exec`s a second copy kept
//! outside the install directory (the update works), or a plain copy of the
//! binary (the restarted server still answers the old version, so the update
//! is put back).

#[path = "support/signing.rs"]
mod signing;
#[path = "support/up.rs"]
mod up;

use hulahoop_core::contract;
use signing::Signer;
use sqlx::sqlite::{SqliteConnectOptions, SqliteConnection};
use sqlx::types::chrono::Utc;
use sqlx::Connection;
use std::env::consts;
use std::fs::{File, Permissions};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};
use std::{env, fs, process, thread};
use up::Started;
use uuid::Uuid;

const OLD: &str = "0.4.0";
const NEW: &str = "0.5.0";
const KEY: &str = "UPU-1";
const TITLE: &str = "Keep the binary";
const NOT_UP: &str =
    "a server is running that hulahoop up did not start; stop it, then run hulahoop update again";

fn temp_dir(tag: &str) -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let dir = env::temp_dir().join(format!(
        "hulahoop-update-unpacked-{tag}-{}-{}",
        process::id(),
        NEXT.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// This machine's release triple, as `install.sh` names it: the suite runs on
/// a Mac in CI as well as on Linux.
fn triple() -> String {
    if cfg!(target_os = "macos") {
        return format!("{}-apple-darwin", consts::ARCH);
    }
    format!("{}-unknown-linux-gnu", consts::ARCH)
}

fn asset() -> String {
    format!("hulahoop-{}.tar.gz", triple())
}

/// What the release's `hulahoop` is.
enum Shipped {
    /// A wrapper that runs as the new release.
    NewVersion,
    /// The same binary, which still answers as the old one.
    SameVersion,
    /// No asset at all: a command that fetched would fail to download one.
    Nothing,
}

/// One test's world: an install directory with a copy of the binary in it,
/// a second copy outside it, a data directory, a release and a private
/// `TMPDIR`. Removed when dropped.
struct World {
    root: PathBuf,
    install: PathBuf,
    outside: PathBuf,
    data: PathBuf,
    dist: PathBuf,
    tmp: PathBuf,
    signer: Signer,
}

impl World {
    fn new(tag: &str) -> World {
        let root = temp_dir(tag);
        let world = World {
            install: root.join("install"),
            outside: root.join("outside"),
            data: root.join("data"),
            dist: root.join("dist"),
            tmp: root.join("tmp"),
            root,
            signer: Signer::new(),
        };
        for dir in [
            &world.install,
            &world.outside,
            &world.data,
            &world.dist,
            &world.tmp,
        ] {
            fs::create_dir_all(dir).unwrap();
        }
        for dir in [&world.install, &world.outside] {
            fs::copy(env!("CARGO_BIN_EXE_hulahoop"), dir.join("hulahoop")).unwrap();
        }
        world
    }

    /// The binary the person runs.
    fn binary(&self) -> PathBuf {
        self.install.join("hulahoop")
    }

    /// A release of `NEW` shipping `shipped`, its `SHA256SUMS` signed.
    fn release(&self, shipped: Shipped) {
        fs::write(self.dist.join("VERSION"), format!("{NEW}\n")).unwrap();
        let mut listed = vec!["VERSION".to_string()];
        if let Some(hulahoop) = self.shipped_binary(shipped) {
            let pack = self.root.join("pack");
            fs::create_dir_all(&pack).unwrap();
            fs::write(pack.join("hulahoop"), hulahoop).unwrap();
            fs::set_permissions(pack.join("hulahoop"), Permissions::from_mode(0o755)).unwrap();
            let status = Command::new("tar")
                .arg("-czf")
                .arg(self.dist.join(asset()))
                .arg("-C")
                .arg(&pack)
                .arg("hulahoop")
                .status()
                .expect("run tar");
            assert!(status.success(), "tar");
            listed.push(asset());
        }
        let sums = Command::new("sha256sum")
            .args(&listed)
            .current_dir(&self.dist)
            .output()
            .expect("run sha256sum");
        assert!(sums.status.success(), "sha256sum");
        fs::write(self.dist.join("SHA256SUMS"), sums.stdout).unwrap();
        self.signer.sign_file(&self.dist.join("SHA256SUMS"));
    }

    fn shipped_binary(&self, shipped: Shipped) -> Option<Vec<u8>> {
        match shipped {
            Shipped::NewVersion => Some(
                format!(
                    "#!/bin/sh\nHULAHOOP_DEV_VERSION={NEW}\nexport HULAHOOP_DEV_VERSION\nexec '{}' \"$@\"\n",
                    self.outside.join("hulahoop").display()
                )
                .into_bytes(),
            ),
            Shipped::SameVersion => Some(fs::read(env!("CARGO_BIN_EXE_hulahoop")).unwrap()),
            Shipped::Nothing => None,
        }
    }

    /// The copied binary with `args`, as release `OLD` with this world's key.
    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(self.binary());
        command
            .args(args)
            .env("TMPDIR", &self.tmp)
            .env("HOME", self.root.join("home"))
            .env("HULAHOOP_DATA", &self.data)
            .env(
                "HULAHOOP_RELEASE_URL",
                format!("file://{}", self.dist.display()),
            )
            .env("HULAHOOP_DEV_VERSION", OLD)
            .env("HULAHOOP_DEV_UPDATE_KEY", self.signer.public_key())
            .env_remove("HULAHOOP_VERSION")
            .env_remove("HULAHOOP_EXIT_WITH_PARENT");
        command
    }

    /// `hulahoop update` with `args`, run to its end.
    fn update(&self, args: &[&str]) -> Output {
        let mut all = vec!["update"];
        all.extend_from_slice(args);
        self.command(&all)
            .stdin(Stdio::null())
            .output()
            .expect("run hulahoop update")
    }

    /// A real `hulahoop up` of the copied binary, once its server answers `OLD`.
    async fn up(&self) -> Started {
        let data = self.data.display().to_string();
        let port = up::free_port().to_string();
        let command = self.command(&["up", "--data-dir", &data, "--port", &port]);
        let started = Started::spawn(command, &self.root.join("up.log"));
        assert!(
            up::answers_with(&self.data, OLD).await,
            "up's server answers {OLD}:\n{}",
            started.output()
        );
        // `up` writes `up.pid` only after it sees the server's connection
        // file, so the server can answer before an update could find `up`.
        assert!(
            up::up_pid_becomes(&self.data, started.pid()),
            "up.pid names up:\n{}",
            started.output()
        );
        started
    }

    /// A `hulahoop serve` of the copied binary, not started by `up`.
    async fn serve(&self) -> Started {
        let data = self.data.display().to_string();
        let port = up::free_port().to_string();
        let command = self.command(&["serve", "--data-dir", &data, "--port", &port]);
        let started = Started::spawn(command, &self.root.join("serve.log"));
        assert!(
            up::answers(&self.data).await,
            "the server answers:\n{}",
            started.output()
        );
        started
    }

    fn inode(&self) -> u64 {
        fs::metadata(self.binary()).unwrap().ino()
    }

    fn beside(&self, name: &str) -> bool {
        self.install.join(name).exists()
    }

    /// No name an update leaves beside the binary exists.
    fn assert_untouched(&self, inode: u64, out: &str) {
        assert_eq!(self.inode(), inode, "the binary is the same file:\n{out}");
        for name in [
            "hulahoop.new",
            "hulahoop.previous",
            "tools.new",
            "tools.previous",
        ] {
            assert!(!self.beside(name), "{name} does not exist:\n{out}");
        }
    }

    /// Nothing was downloaded: no work directory is left in `TMPDIR`.
    fn assert_nothing_downloaded(&self, out: &str) {
        let left: Vec<_> = fs::read_dir(&self.tmp)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert!(left.is_empty(), "TMPDIR is left empty: {left:?}\n{out}");
        assert!(
            !out.contains("could not download"),
            "refused before the fetch:\n{out}"
        );
    }
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = fs::set_permissions(&self.install, Permissions::from_mode(0o755));
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn text(output: &Output) -> String {
    format!(
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

/// An agent, a task and a running run of it, written after the server is up
/// (a server ends every run it finds running when it starts), foreign keys
/// off so nothing else has to exist. Returns the run's id.
async fn running_run(data: &Path) -> Uuid {
    let mut db = database(data).await;
    let workspace: Uuid = sqlx::query_scalar("select id from workspaces limit 1")
        .fetch_optional(&mut db)
        .await
        .unwrap()
        .unwrap_or_else(Uuid::now_v7);
    let (agent, issue, run) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
    let now = Utc::now();
    sqlx::query("insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) values (?,?, 'Developer','pi','opencode-go/model-x',?,?)")
        .bind(agent).bind(workspace).bind(now).bind(now)
        .execute(&mut db).await.expect("insert the agent");
    sqlx::query("insert into issues (id, workspace_id, project_id, repo_id, issue_key, number, title, status, created_at, updated_at) values (?,?,null,null,?,1,?,'in_progress',?,?)")
        .bind(issue).bind(workspace).bind(KEY).bind(TITLE).bind(now).bind(now)
        .execute(&mut db).await.expect("insert the task");
    let artifacts = data.join("artifacts").join(run.to_string());
    fs::create_dir_all(&artifacts).unwrap();
    sqlx::query("insert into runs (id, issue_id, repo_id, agent_id, attempt, base_bookmark, prompt_revision, artifact_dir, status, model, created_at, started_at, claimed_at, last_heartbeat_at) values (?,?,null,?,1,'','prompt',?,'running','opencode-go/model-x',?,?,?,?)")
        .bind(run).bind(issue).bind(agent)
        .bind(artifacts.to_string_lossy().to_string())
        .bind(now).bind(now).bind(now).bind(now)
        .execute(&mut db).await.expect("insert the running run");
    run
}

/// Ends the run `running_run` wrote.
async fn end_run(data: &Path, run: Uuid) {
    let mut db = database(data).await;
    sqlx::query("update runs set status = 'succeeded', finished_at = ? where id = ?")
        .bind(Utc::now())
        .bind(run)
        .execute(&mut db)
        .await
        .expect("end the run");
}

async fn database(data: &Path) -> SqliteConnection {
    let options = SqliteConnectOptions::new()
        .filename(contract::database_file(data))
        .foreign_keys(false)
        .busy_timeout(Duration::from_secs(10));
    SqliteConnection::connect_with(&options)
        .await
        .expect("open the server's database")
}

/// The update replaces the binary beside itself, the running `up` restarts
/// as the new release under the same process id, and the old binary is kept
/// as `hulahoop.previous`.
#[tokio::test(flavor = "multi_thread")]
async fn update_restarts_up_as_the_new_release_and_keeps_the_previous_binary() {
    let world = World::new("success");
    world.release(Shipped::NewVersion);
    let mut started = world.up().await;
    let pid = started.pid();

    let output = world.update(&[]);
    let out = text(&output);

    assert_eq!(
        output.status.code(),
        Some(0),
        "{out}\nup:\n{}",
        started.output()
    );
    assert!(
        out.contains(&format!("Hulahoop {NEW} is running.")),
        "{out}"
    );
    assert_eq!(
        up::version(&world.data).await.as_deref(),
        Some(NEW),
        "the server answers the new release:\n{out}"
    );
    assert!(started.running(), "up did not exit:\n{}", started.output());
    assert_eq!(started.pid(), pid, "up keeps its process id");
    assert_eq!(
        up::up_pid(&world.data),
        Some(pid),
        "up.pid names the same up"
    );
    assert!(
        world.beside("hulahoop.previous"),
        "the old binary is kept:\n{out}"
    );
    assert!(
        !world.beside("hulahoop.new"),
        "no temporary name is left:\n{out}"
    );
    assert_eq!(
        fs::read(world.install.join("hulahoop.previous")).unwrap(),
        fs::read(env!("CARGO_BIN_EXE_hulahoop")).unwrap(),
        "hulahoop.previous is the old binary"
    );
}

/// With nothing running the binary is replaced, nothing is started, and the
/// command says how to start it.
#[test]
fn with_nothing_running_the_binary_is_replaced_and_nothing_is_started() {
    let world = World::new("in-place");
    world.release(Shipped::NewVersion);

    let output = world.update(&[]);
    let out = text(&output);

    assert_eq!(output.status.code(), Some(0), "{out}");
    assert!(
        out.contains(&format!(
            "Hulahoop {NEW} is in place. Start it with hulahoop up."
        )),
        "{out}"
    );
    assert!(world.beside("hulahoop.previous"), "{out}");
    assert!(!world.beside("hulahoop.new"), "{out}");
    let now = fs::read_to_string(world.binary()).unwrap_or_default();
    assert!(
        now.contains(&format!("HULAHOOP_DEV_VERSION={NEW}")),
        "the release's hulahoop is in place:\n{out}"
    );
    assert!(
        !contract::connection_file(&world.data).exists(),
        "no server was started:\n{out}"
    );
}

/// A running run keeps the update out: nothing is replaced. With `--wait`
/// nothing is replaced while the run runs, and once it has ended the update
/// goes through and the server answers the new release.
#[tokio::test(flavor = "multi_thread")]
async fn a_running_run_keeps_the_binary_and_wait_replaces_it_once_the_run_ends() {
    let world = World::new("active");
    world.release(Shipped::NewVersion);
    let started = world.up().await;
    let run = running_run(&world.data).await;
    let inode = world.inode();

    let output = world.update(&[]);
    let out = text(&output);
    assert_eq!(output.status.code(), Some(1), "{out}");
    assert!(
        out.contains(KEY) && out.contains(TITLE),
        "names the task:\n{out}"
    );
    world.assert_untouched(inode, &out);

    let log = world.root.join("wait.log");
    let file = File::create(&log).unwrap();
    let mut waiting = world
        .command(&["update", "--wait"])
        .stdin(Stdio::null())
        .stdout(file.try_clone().unwrap())
        .stderr(file)
        .spawn()
        .expect("start hulahoop update --wait");
    thread::sleep(Duration::from_secs(8));
    let so_far = fs::read_to_string(&log).unwrap_or_default();
    assert!(
        waiting.try_wait().unwrap().is_none(),
        "--wait waits for the run:\n{so_far}"
    );
    world.assert_untouched(inode, &so_far);

    end_run(&world.data, run).await;
    let deadline = Instant::now() + Duration::from_secs(120);
    let status = loop {
        if let Some(status) = waiting.try_wait().unwrap() {
            break status;
        }
        if Instant::now() > deadline {
            let _ = waiting.kill();
            panic!(
                "--wait did not finish within 120 s:\n{}",
                fs::read_to_string(&log).unwrap_or_default()
            );
        }
        thread::sleep(Duration::from_millis(500));
    };
    let out = fs::read_to_string(&log).unwrap_or_default();
    assert!(status.success(), "{out}\nup:\n{}", started.output());
    assert_eq!(
        up::version(&world.data).await.as_deref(),
        Some(NEW),
        "{out}"
    );
    assert!(world.beside("hulahoop.previous"), "{out}");
    drop(started);
}

/// The restarted server still answers the old release: the old binary is put
/// back under its name, `up` is restarted onto it, and the command fails.
#[tokio::test(flavor = "multi_thread")]
async fn a_release_that_does_not_answer_is_put_back_and_the_command_fails() {
    let world = World::new("put-back");
    world.release(Shipped::SameVersion);
    let mut started = world.up().await;
    let pid = started.pid();
    let inode = world.inode();

    let output = world.update(&[]);
    let out = text(&output);

    assert_eq!(
        output.status.code(),
        Some(1),
        "{out}\nup:\n{}",
        started.output()
    );
    assert!(
        out.contains(&format!(
            "Hulahoop {NEW} did not answer within 60s. {OLD} is back in place and running."
        )),
        "{out}"
    );
    assert_eq!(
        world.inode(),
        inode,
        "the old binary is back under its name"
    );
    assert!(started.running(), "up did not exit:\n{}", started.output());
    assert_eq!(started.pid(), pid, "up keeps its process id");
    assert!(
        up::answers_with(&world.data, OLD).await,
        "up's server answers {OLD}:\n{}",
        started.output()
    );
}

/// A directory the binary cannot be replaced in is refused before anything
/// is downloaded.
#[test]
fn a_directory_that_cannot_be_written_is_refused_before_the_fetch() {
    let world = World::new("read-only");
    world.release(Shipped::Nothing);
    fs::set_permissions(&world.install, Permissions::from_mode(0o555)).unwrap();
    if File::create(world.install.join("probe")).is_ok() {
        // Root writes anyway, so the refusal cannot be seen here.
        let _ = fs::remove_file(world.install.join("probe"));
        return;
    }
    let inode = world.inode();

    let output = world.update(&[]);
    let out = text(&output);

    assert_eq!(output.status.code(), Some(1), "{out}");
    let dir = world.install.canonicalize().unwrap();
    assert!(
        out.contains(&format!(
            "{} cannot be written, so the hulahoop in it cannot be replaced. Nothing was installed.",
            dir.display()
        )),
        "{out}"
    );
    world.assert_nothing_downloaded(&out);
    world.assert_untouched(inode, &out);
}

/// A live server that `hulahoop up` did not start (no `up.pid`) is refused
/// before anything is downloaded.
#[tokio::test(flavor = "multi_thread")]
async fn a_server_not_started_by_up_is_refused_before_the_fetch() {
    let world = World::new("not-up");
    world.release(Shipped::Nothing);
    let served = world.serve().await;
    let inode = world.inode();

    let output = world.update(&[]);
    let out = text(&output);
    drop(served);

    assert_eq!(output.status.code(), Some(1), "{out}");
    assert!(out.contains(NOT_UP), "{out}");
    world.assert_nothing_downloaded(&out);
    world.assert_untouched(inode, &out);
}

/// A stale `up.pid` naming a live process that is not the server's parent
/// is not taken for `up`: it is refused the same way, and that process is
/// not signalled.
#[tokio::test(flavor = "multi_thread")]
async fn a_stale_up_pid_naming_another_process_is_refused_and_not_signalled() {
    let world = World::new("stale-pid");
    world.release(Shipped::Nothing);
    let served = world.serve().await;
    let mut bystander = Command::new("sleep")
        .arg("120")
        .spawn()
        .expect("start sleep");
    fs::write(world.data.join("up.pid"), bystander.id().to_string()).unwrap();

    let output = world.update(&[]);
    let out = text(&output);
    drop(served);
    let alive = bystander.try_wait().unwrap().is_none();
    let _ = bystander.kill();
    let _ = bystander.wait();

    assert_eq!(output.status.code(), Some(1), "{out}");
    assert!(out.contains(NOT_UP), "{out}");
    assert!(alive, "the process in the stale up.pid was not signalled");
    world.assert_nothing_downloaded(&out);
}

/// `docs/INSTALL.md` describes updating an unpacked release asset with
/// `hulahoop update`, where it describes the asset.
#[test]
fn install_doc_names_hulahoop_update_for_a_release_asset() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let doc = fs::read_to_string(root.join("docs/INSTALL.md")).expect("read docs/INSTALL.md");
    let start = doc
        .find("- **A release asset.**")
        .expect("INSTALL.md describes the release asset");
    let rest = &doc[start..];
    let end = rest.find("\n- **Nix.**").unwrap_or(rest.len());
    let section = &rest[..end];
    for needle in [
        "hulahoop update",
        "hulahoop.previous",
        "HULAHOOP_DATA",
        "--wait",
    ] {
        assert!(
            section.contains(needle),
            "the release asset's text names {needle}:\n{section}"
        );
    }
}
