//! What a run may touch. One profile per run, built from the paths its turn
//! needs, and one wrapper that puts any command line inside it: bubblewrap on
//! Linux, Seatbelt (`sandbox-exec`) on macOS. `docs/SANDBOX.md` lists the sets.
//!
//! Everything that runs code from the task goes through [`wrap`]; nothing else
//! decides what the sandbox is. It fails closed: a missing or unusable tool is
//! an error the run reports, never a run without the sandbox.

mod cache;

use crate::environment;
use anyhow::{bail, Context, Result};
use nix::unistd;
use serde_json::Value;
use std::io::Error;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::{env, fs};

/// The environment variable that names the bubblewrap binary.
pub const BWRAP_VAR: &str = "HULAHOOP_BWRAP";
/// Extra read-only paths, colon separated. There is no write counterpart.
const READ_VAR: &str = "HULAHOOP_SANDBOX_READ";

/// Whether a spec asks for the sandbox.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    On,
    Off,
}

impl Mode {
    /// `"sandbox": "off"` turns it off; a missing field or anything else is on.
    pub fn from_spec(spec: &Value) -> Mode {
        if spec["sandbox"] == "off" {
            Mode::Off
        } else {
            Mode::On
        }
    }
}

/// The paths one turn is given.
pub struct TurnPaths<'a> {
    pub workdir: &'a Path,
    pub home: &'a Path,
    pub artifact_dir: &'a Path,
    pub mirror: Option<&'a Path>,
    pub cache: Option<&'a Path>,
}

/// What a run may touch. Every path is canonical and existed when it was built.
#[derive(Debug, Clone)]
pub struct Profile {
    /// Writable trees.
    pub write: Vec<PathBuf>,
    /// Read-only trees beyond the system set.
    pub read: Vec<PathBuf>,
    /// Files inside a writable tree that stay read-only: the repository's
    /// config and hooks, which the runner's own git and jj read.
    pub read_only_over: Vec<PathBuf>,
    /// The run's temporary directory (`TMPDIR`).
    pub tmp: PathBuf,
    /// What the harness program needs to be read.
    pub program_roots: Vec<PathBuf>,
    data_dir: PathBuf,
    /// Where the macOS profile is written.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    artifact_dir: PathBuf,
}

/// Where the data directory keeps what no agent may reach, besides what each
/// environment keeps there (its footprint's `data_dirs`).
const DENIED_IN_DATA: [&str; 3] = ["secrets", "signin", "backups"];

/// Whether `name`, a directory under the data directory, is kept from agents.
fn denied_in_data(name: &str) -> bool {
    DENIED_IN_DATA.contains(&name)
        || environment::footprints().any(|footprint| footprint.data_dirs.contains(&name))
}

impl Profile {
    /// The profile of a turn. Fails when a writable path would reach into what
    /// the data directory keeps from agents, which is a bug in the caller.
    pub fn for_paths(paths: &TurnPaths, data_dir: &Path) -> Result<Profile> {
        let data_dir = canonical(data_dir)?;
        let tmp =
            canonical(&paths.home.join("tmp")).or_else(|_| make_dir(&paths.home.join("tmp")))?;
        let mut write = vec![
            canonical(paths.workdir)?,
            canonical(paths.home)?,
            canonical(paths.artifact_dir)?,
        ];
        let mut read_only_over = Vec::new();
        if let Some(mirror) = paths.mirror {
            let mirror = canonical(mirror)?;
            write.push(make_dir(&mirror.join(".jj"))?);
            write.push(make_dir(&mirror.join(".git"))?);
            // The runner's own jj and git read these; an agent that could write
            // them would run code as the runner (`core.fsmonitor`, `pre-push`).
            read_only_over.push(make_dir(&mirror.join(".git/hooks"))?);
            read_only_over.push(make_file(&mirror.join(".git/config"))?);
            read_only_over.push(make_dir(&mirror.join(".jj/repo"))?.join("config.toml"));
            make_file(&mirror.join(".jj/repo/config.toml"))?;
        }
        if let Some(cache) = paths.cache {
            write.push(make_dir(cache)?);
        }
        for path in &write {
            let inside = path
                .strip_prefix(&data_dir)
                .ok()
                .and_then(|rest| rest.components().next())
                .is_some_and(|first| denied_in_data(&first.as_os_str().to_string_lossy()));
            if data_dir.starts_with(path) || inside {
                bail!("{} is not a path a run may write", path.display());
            }
        }
        let mut read = Vec::new();
        for extra in env::var(READ_VAR).unwrap_or_default().split(':') {
            if let Ok(path) = canonical(Path::new(extra)) {
                if !extra.is_empty() {
                    read.push(path);
                }
            }
        }
        if let Ok(script) = env::var("HULAHOOP_FAKE_SCRIPT") {
            if let Ok(path) = canonical(Path::new(&script)) {
                read.push(path);
            }
        }
        Ok(Profile {
            write,
            read,
            read_only_over,
            tmp,
            program_roots: Vec::new(),
            artifact_dir: canonical(paths.artifact_dir)?,
            data_dir,
        })
    }

    /// Shows the run the files it was handed by name: a task's attachments and
    /// its project's artifacts. Only files inside the data directory's artifact
    /// store are taken, one by one, so the rest of the store stays hidden; a
    /// path that is missing or lies elsewhere is left out.
    pub fn with_reference_files(&mut self, files: &[PathBuf]) {
        let store = self.data_dir.join("artifacts");
        for file in files {
            let Ok(path) = canonical(file) else {
                continue;
            };
            if path.is_file() && path.starts_with(&store) && !self.read.contains(&path) {
                self.read.push(path);
            }
        }
    }

    /// Shows the run its project's reference copies, read-only. Only a
    /// directory that is exactly `reference/<uuid>` under the data directory is
    /// taken; anything else is left out.
    pub fn with_reference_repos(&mut self, dirs: &[PathBuf]) {
        let store = self.data_dir.join("reference");
        for dir in dirs {
            let Ok(path) = canonical(dir) else {
                continue;
            };
            let named_by_id = path
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| uuid::Uuid::parse_str(name).is_ok());
            if path.is_dir()
                && path.parent() == Some(store.as_path())
                && named_by_id
                && !self.read.contains(&path)
            {
                self.read.push(path);
            }
        }
    }

    /// Resolves `program` against `path_env`, makes it absolute and canonical,
    /// and adds what it needs to be readable: its `node_modules` root, or its
    /// directory. Returns the program to run.
    pub fn with_program(&mut self, program: &str, path_env: &str) -> Result<String> {
        let found = if program.contains('/') {
            PathBuf::from(program)
        } else {
            env::split_paths(path_env)
                .map(|dir| dir.join(program))
                .find(|candidate| candidate.is_file())
                .with_context(|| format!("{program} is not on the sandbox's PATH"))?
        };
        let found = canonical(&found).with_context(|| format!("resolving {program}"))?;
        let root = found
            .ancestors()
            .filter(|dir| dir.file_name().is_some_and(|name| name == "node_modules"))
            .last()
            .map(Path::to_path_buf)
            .or_else(|| found.parent().map(Path::to_path_buf))
            .unwrap_or_else(|| found.clone());
        if !self.readable(&root) {
            self.program_roots.push(root);
        }
        Ok(found.to_string_lossy().to_string())
    }

    /// Whether the sandbox already shows `path`.
    fn readable(&self, path: &Path) -> bool {
        system_set()
            .iter()
            .chain(&self.write)
            .chain(&self.read)
            .chain(&self.program_roots)
            .any(|root| path.starts_with(root))
    }

    /// A stable name for what this profile allows: the tool, and an FNV-1a hash
    /// of the paths. Stored on the run, so a run says what it ran under.
    pub fn fingerprint(&self) -> String {
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        let lists = [
            &self.write,
            &self.read,
            &self.read_only_over,
            &self.program_roots,
        ];
        for list in lists {
            for path in list {
                for byte in path.as_os_str().as_encoded_bytes().iter().chain(b"\0") {
                    hash = (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3);
                }
            }
            hash = (hash ^ 0xff).wrapping_mul(0x0100_0000_01b3);
        }
        format!("{TOOL}:{hash:016x}")
    }
}

#[cfg(target_os = "macos")]
const TOOL: &str = "seatbelt";
#[cfg(not(target_os = "macos"))]
const TOOL: &str = "bwrap";

fn canonical(path: &Path) -> Result<PathBuf> {
    fs::canonicalize(path).with_context(|| format!("resolving {}", path.display()))
}

fn make_dir(path: &Path) -> Result<PathBuf> {
    fs::create_dir_all(path).with_context(|| format!("creating {}", path.display()))?;
    canonical(path)
}

/// An empty file when there is none; whatever is there is left alone.
fn make_file(path: &Path) -> Result<PathBuf> {
    if !path.exists() {
        fs::write(path, "").with_context(|| format!("creating {}", path.display()))?;
    }
    canonical(path)
}

/// What every sandbox shows read-only, whatever the run: the toolchain and the
/// system's own files. Only what exists on this host.
fn system_set() -> Vec<PathBuf> {
    let roots: &[&str] = if cfg!(target_os = "macos") {
        &[
            "/System",
            "/usr",
            "/bin",
            "/sbin",
            "/Library",
            "/private/etc",
            "/private/var/db/timezone",
            "/dev",
            "/nix",
            "/opt/homebrew",
            "/Applications/Xcode.app",
            "/Library/Developer",
        ]
    } else {
        &[
            "/nix",
            "/usr",
            "/bin",
            "/sbin",
            "/lib",
            "/lib64",
            "/etc",
            "/sys",
            "/run/current-system",
            "/run/wrappers",
            "/run/opengl-driver",
            "/run/nscd",
            "/run/systemd/resolve",
        ]
    };
    roots
        .iter()
        .map(PathBuf::from)
        .filter(|path| path.symlink_metadata().is_ok())
        .collect()
}

/// `path_env` with every entry canonical, and only the ones the sandbox shows.
pub fn sandbox_path(path_env: &str, profile: &Profile) -> String {
    let mut kept: Vec<PathBuf> = Vec::new();
    for entry in env::split_paths(path_env) {
        let Ok(entry) = fs::canonicalize(&entry) else {
            continue;
        };
        if profile.readable(&entry) && !kept.contains(&entry) {
            kept.push(entry);
        }
    }
    env::join_paths(kept)
        .map(|joined| joined.to_string_lossy().to_string())
        .unwrap_or_default()
}

/// The argv of the platform tool around `argv`. On macOS it also writes the
/// profile to `<artifact_dir>/sandbox.sb`.
pub fn wrap(profile: &Profile, cwd: &Path, argv: &[String]) -> Result<Vec<String>> {
    #[cfg(target_os = "macos")]
    {
        let file = profile.artifact_dir.join("sandbox.sb");
        fs::write(&file, seatbelt_profile(profile))
            .with_context(|| format!("writing {}", file.display()))?;
        let mut out = vec![
            "sandbox-exec".to_string(),
            "-f".into(),
            file.to_string_lossy().to_string(),
        ];
        out.extend(argv.iter().cloned());
        let _ = cwd;
        Ok(out)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let mut out = vec![bwrap_program()];
        out.extend(bwrap_args(profile, cwd));
        out.push("--".into());
        out.extend(argv.iter().cloned());
        Ok(out)
    }
}

/// The bubblewrap binary: `HULAHOOP_BWRAP`, else `bwrap` on the runner's PATH,
/// made absolute because the child's own PATH is not the runner's.
fn bwrap_program() -> String {
    let named = env::var(BWRAP_VAR).unwrap_or_else(|_| "bwrap".to_string());
    if named.contains('/') {
        return named;
    }
    let path = env::var_os("PATH").unwrap_or_default();
    env::split_paths(&path)
        .map(|dir| dir.join(&named))
        .find(|candidate| candidate.is_file())
        .map(|found| found.to_string_lossy().to_string())
        .unwrap_or(named)
}

/// Bubblewrap's flags: a new root that holds only what is bound into it. The
/// order matters: a bind over a bind wins, so the read-only files come after the
/// trees they sit in, and the root is made read-only last.
#[cfg_attr(target_os = "macos", allow(dead_code))]
fn bwrap_args(profile: &Profile, cwd: &Path) -> Vec<String> {
    fn bind(args: &mut Vec<String>, flag: &str, path: &Path) {
        args.extend([flag.to_string(), text(path), text(path)]);
    }
    let mut args: Vec<String> = ["--die-with-parent", "--unshare-pid"]
        .map(String::from)
        .to_vec();
    for root in system_set() {
        match fs::read_link(&root) {
            Ok(target) => args.extend(["--symlink".into(), text(&target), text(&root)]),
            Err(_) => bind(&mut args, "--ro-bind", &root),
        }
    }
    // The run's temporary directory is also `/tmp`, bound first so what is bound
    // below it sits on top. Not when the run's own paths live under `/tmp`:
    // anything written there would then be writable.
    let under_tmp = profile
        .write
        .iter()
        .chain(&profile.read)
        .chain(&profile.program_roots)
        .any(|path| path.starts_with("/tmp"));
    if !under_tmp {
        args.extend(["--bind".into(), text(&profile.tmp), "/tmp".into()]);
    }
    for path in profile.read.iter().chain(&profile.program_roots) {
        bind(&mut args, "--ro-bind", path);
    }
    for path in &profile.write {
        bind(&mut args, "--bind", path);
    }
    for path in &profile.read_only_over {
        bind(&mut args, "--ro-bind", path);
    }
    args.extend(["--proc", "/proc", "--dev", "/dev", "--tmpfs", "/dev/shm"].map(String::from));
    args.extend(["--chdir".into(), text(cwd)]);
    args.extend(["--remount-ro".into(), "/".into()]);
    args
}

fn text(path: &Path) -> String {
    path.to_string_lossy().to_string()
}

/// Seatbelt's profile: everything is allowed except file writes, which are
/// re-allowed for the write set, and reads of the places a person's files live,
/// which are re-allowed for the read set. A later rule beats an earlier one.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn seatbelt_profile(profile: &Profile) -> String {
    let quote = |path: &Path| {
        format!(
            "\"{}\"",
            text(path).replace('\\', "\\\\").replace('"', "\\\"")
        )
    };
    let subpaths = |paths: &[&PathBuf]| {
        paths
            .iter()
            .map(|path| format!("(subpath {})", quote(path)))
            .collect::<Vec<_>>()
            .join(" ")
    };
    let hidden = [
        "/Users",
        "/Volumes",
        "/private/tmp",
        "/private/var/folders",
        &text(&profile.data_dir),
    ];
    let hidden = hidden
        .iter()
        .map(|path| format!("(subpath {})", quote(Path::new(path))))
        .collect::<Vec<_>>()
        .join(" ");
    let writable: Vec<&PathBuf> = profile.write.iter().chain([&profile.tmp]).collect();
    let system = system_set();
    let shown: Vec<&PathBuf> = system
        .iter()
        .chain(writable.iter().copied())
        .chain(&profile.read)
        .chain(&profile.program_roots)
        .collect();
    let locked: Vec<&PathBuf> = profile.read_only_over.iter().collect();
    // Resolving a path (`realpath`, `getcwd`, what jj and git do) looks at every
    // directory above it. Their metadata is shown, never their contents.
    let mut parents: Vec<&Path> = shown
        .iter()
        .flat_map(|path| path.ancestors().skip(1))
        .filter(|dir| *dir != Path::new("/"))
        .collect();
    parents.sort();
    parents.dedup();
    let parents = parents
        .iter()
        .map(|dir| format!("(literal {})", quote(dir)))
        .collect::<Vec<_>>()
        .join(" ");
    format!(
        "(version 1)\n(allow default)\n\
         (deny file-write*)\n\
         (allow file-write* {writes} (literal \"/dev/null\") (regex #\"^/dev/(tty|fd/)\"))\n\
         (deny file-read* {hidden})\n\
         (deny network-outbound (remote unix-socket (subpath \"/private/tmp\") (subpath \"/Users\")))\n\
         (allow file-read* {reads})\n\
         (allow file-read-metadata {parents})\n\
         (deny file-write* {locks})\n",
        writes = subpaths(&writable),
        reads = subpaths(&shown),
        locks = subpaths(&locked),
    )
}

/// Whether the sandbox can run here. The error is a sentence a person can act on.
pub fn check_available() -> Result<()> {
    check_tool(&bwrap_program())
}

/// [`check_available`] for a named bubblewrap, so a test need not touch the
/// environment.
pub fn check_tool(program: &str) -> Result<()> {
    #[cfg(target_os = "macos")]
    {
        let _ = program;
        let probe = Command::new("sandbox-exec")
            .args(["-p", "(version 1)(allow default)", "true"])
            .output()
            .context(
                "the agent sandbox needs sandbox-exec, which was not found. Set HULAHOOP_AGENT_SANDBOX=off to run without it",
            )?;
        if !probe.status.success() {
            bail!(
                "sandbox-exec refused to run: {}. Set HULAHOOP_AGENT_SANDBOX=off to run without the sandbox",
                String::from_utf8_lossy(&probe.stderr).trim()
            );
        }
        Ok(())
    }
    #[cfg(not(target_os = "macos"))]
    {
        let probe = Command::new(program)
            .args(["--ro-bind", "/", "/", "--unshare-pid", "true"])
            .output()
            .with_context(|| {
                format!(
                    "the agent sandbox needs bubblewrap, and `{program}` could not be run. Install bwrap, put it on PATH, or name it in {BWRAP_VAR}; or set HULAHOOP_AGENT_SANDBOX=off to run without the sandbox"
                )
            })?;
        if !probe.status.success() {
            bail!(
                "bubblewrap could not start a sandbox: {}. If this is Ubuntu 24.04 or later, user namespaces are restricted: run `sysctl kernel.apparmor_restrict_unprivileged_userns=0`. Or set HULAHOOP_AGENT_SANDBOX=off to run without the sandbox",
                String::from_utf8_lossy(&probe.stderr).trim()
            );
        }
        Ok(())
    }
}

/// Variables passed through from the runner when it has them: where nix lives
/// (the host's own tools can live in its store too), the certificates and
/// proxies the network needs, the locale. Each environment adds its own.
const PASS_THROUGH: [&str; 11] = [
    "NIX_REMOTE",
    "NIX_SSL_CERT_FILE",
    "SSL_CERT_FILE",
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "NO_PROXY",
    "http_proxy",
    "https_proxy",
    "no_proxy",
    "LANG",
    "TERM",
];

/// A run's profile and the environment its commands share: what the setup, the
/// formatter, the dev-shell evaluation and the runner's own jj and git run in.
#[derive(Debug, Clone)]
pub struct Confinement {
    profile: Profile,
    raw_path: String,
    home: PathBuf,
    cache: Option<PathBuf>,
    /// The repository's recorded cache variables and their folders.
    recorded_caches: Vec<(String, PathBuf)>,
}

impl Confinement {
    /// Confines to `profile`. The tools the runner runs inside it (`jj`,
    /// `git`, `sh` and every environment's own programs) are found on the
    /// runner's PATH and made readable.
    pub fn new(mut profile: Profile, home: &Path, cache: Option<&Path>) -> Self {
        let raw_path = env::var("PATH").unwrap_or_default();
        let programs = environment::footprints().flat_map(|footprint| footprint.programs.iter());
        for tool in ["jj", "git", "sh"].iter().chain(programs) {
            let _ = profile.with_program(tool, &raw_path);
        }
        Confinement {
            profile,
            raw_path,
            home: home.to_path_buf(),
            cache: cache.map(Path::to_path_buf),
            recorded_caches: Vec::new(),
        }
    }

    /// The PATH the dev shell gave, ahead of the runner's own.
    pub fn use_dev_shell_path(&mut self, dev_shell: &str) {
        self.raw_path = format!("{dev_shell}:{}", self.raw_path);
    }

    /// Resolves the harness against the PATH, makes what it needs readable, and
    /// returns the absolute program.
    pub fn with_program(&mut self, program: &str) -> Result<String> {
        self.profile.with_program(program, &self.raw_path)
    }

    /// Shows the sandbox `path`, read-only.
    pub fn read_also(&mut self, path: &Path) {
        if let Ok(path) = fs::canonicalize(path) {
            self.profile.read.push(path);
        }
    }

    pub fn fingerprint(&self) -> String {
        self.profile.fingerprint()
    }

    /// The environment of a command that is not the agent: no credentials, no
    /// task variables.
    pub fn env(&self) -> Vec<(String, String)> {
        let mut env = vec![("NO_COLOR".to_string(), "1".to_string())];
        self.apply(&mut env);
        env
    }

    /// Sets the variables that keep a run inside what it may write, over
    /// whatever `env` already holds.
    pub fn apply(&self, env: &mut Vec<(String, String)>) {
        self.apply_recorded_caches(env);
        let mut set = |key: &str, value: String| {
            env.retain(|(k, _)| k != key);
            env.push((key.to_string(), value));
        };
        set("PATH", sandbox_path(&self.raw_path, &self.profile));
        set("HOME", text(&self.home));
        set("TMPDIR", text(&self.profile.tmp));
        // What an environment keeps for a tree (such as the trees it trusts)
        // lives in the run's home: the shared one is not visible, and the
        // runner trusts the checkout there before it starts.
        set("XDG_DATA_HOME", text(&self.data_home()));
        if let Some(cache) = &self.cache {
            set("CARGO_HOME", text(&cache.join("cargo")));
            set("XDG_CACHE_HOME", text(&cache.join("xdg")));
            set("npm_config_cache", text(&cache.join("npm")));
            // pnpm reads its own prefix and ignores npm's. Without a store it
            // can write, it makes one in the checkout (`.pnpm-store`), where a
            // turn's commit picks it up: thousands of files in a pull request.
            set("npm_config_store_dir", text(&cache.join("pnpm-store")));
            set("pnpm_config_store_dir", text(&cache.join("pnpm-store")));
        }
        let own = environment::footprints().flat_map(|footprint| footprint.pass_through.iter());
        for key in PASS_THROUGH.iter().chain(own) {
            if let Ok(value) = env::var(key) {
                set(key, value);
            }
        }
    }

    /// The run's own XDG data home, inside its home.
    pub fn data_home(&self) -> PathBuf {
        self.home.join(".local/share")
    }

    /// `argv` inside the sandbox.
    pub fn wrap(&self, cwd: &Path, argv: &[String]) -> Result<Vec<String>> {
        wrap(&self.profile, cwd, argv)
    }

    /// A command for `program` inside the sandbox, in `cwd`, with the shared
    /// environment and nothing of the runner's, in a session of its own.
    pub fn command(&self, cwd: &Path, program: &str, args: &[&str]) -> Result<Command> {
        let mut argv = vec![program.to_string()];
        argv.extend(args.iter().map(|arg| arg.to_string()));
        let wrapped = self.wrap(cwd, &argv)?;
        let mut command = Command::new(&wrapped[0]);
        command
            .args(&wrapped[1..])
            .current_dir(cwd)
            .env_clear()
            .envs(self.env());
        #[cfg(unix)]
        own_session(&mut command);
        Ok(command)
    }
}

/// Starts `command` in a session of its own, so the process group id is its pid
/// (what cancel and timeout kill) and the runner's terminal is out of reach.
#[cfg(unix)]
pub fn own_session(command: &mut Command) {
    use std::os::unix::process::CommandExt;
    // SAFETY: setsid is async-signal-safe, which is all `pre_exec` allows.
    unsafe {
        command.pre_exec(|| unistd::setsid().map(|_| ()).map_err(Error::from));
    }
}

#[cfg(test)]
mod seatbelt_tests {
    use super::*;
    use std::{env, fs, process};

    #[test]
    fn the_profile_shows_the_directories_above_a_shown_path_by_metadata_only() {
        let root = env::temp_dir().join(format!("hh-seatbelt-{}", process::id()));
        let (work, home, art) = (root.join("w"), root.join("h"), root.join("a"));
        for dir in [&work, &home, &art] {
            fs::create_dir_all(dir).unwrap();
        }
        let paths = TurnPaths {
            workdir: &work,
            home: &home,
            artifact_dir: &art,
            mirror: None,
            cache: None,
        };
        let profile = Profile::for_paths(&paths, &root).unwrap();
        let text = seatbelt_profile(&profile);
        let parent = canonical(&root).unwrap();
        let rule = format!(
            "(allow file-read-metadata (literal \"{}\"",
            parent.display()
        );
        assert!(
            text.contains(&rule) || text.contains(&format!("(literal \"{}\")", parent.display())),
            "{text}"
        );
        assert!(!text.contains("(literal \"/\")"), "{text}");
        let _ = fs::remove_dir_all(root);
    }
}
