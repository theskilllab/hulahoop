//! Which sandbox a command runs in, and the dev shell it enters.

use super::*;
use std::fs;
use std::process::Command;

/// The sandbox of one turn, or `None` when the server turned it off, which is
/// said in the log on every run. A missing or unusable tool is an error, so a
/// run never quietly goes without the sandbox it was promised. The checkout's
/// `.envrc` is allowed from outside, and the dev shell is asked from inside.
pub(super) fn confinement(
    spec: &Value,
    paths: &TurnPaths,
    data_dir: &Path,
) -> Result<Option<Confinement>> {
    let Some(mut confine) = confinement_without_dev_shell(spec, paths, data_dir)? else {
        return Ok(None);
    };
    allow_envrc(paths.workdir, Some(&confine));
    if let Some(dev_shell) = dev_shell_path(paths.workdir, Some(&confine)) {
        confine.use_dev_shell_path(&dev_shell);
    }
    Ok(Some(confine))
}

pub(super) fn confinement_without_dev_shell(
    spec: &Value,
    paths: &TurnPaths,
    data_dir: &Path,
) -> Result<Option<Confinement>> {
    if Mode::from_spec(spec) == Mode::Off {
        tracing::warn!(
            run_id = spec["run_id"].as_str().unwrap_or_default(),
            "the agent sandbox is off for this run"
        );
        return Ok(None);
    }
    sandbox::check_available()?;
    let mut profile = sandbox::Profile::for_paths(paths, data_dir)?;
    let handed: Vec<PathBuf> = spec["reference_files"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|path| path.as_str().map(PathBuf::from))
        .collect();
    profile.with_reference_files(&handed);
    let references: Vec<PathBuf> = spec["project_repos"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|entry| entry["repo_id"].as_str())
        .filter_map(|raw| uuid::Uuid::parse_str(raw).ok())
        .map(|id| contract::reference_dir(data_dir, &id))
        .collect();
    profile.with_reference_repos(&references);
    Ok(Some(Confinement::new(profile, paths.home, paths.cache)))
}

/// The sandbox of a job that is not a turn: it writes `workdir` and `home`, and
/// asks nothing of a repository. `raw_path` is the PATH the dev shell gave.
pub(super) fn job_confinement(
    spec: &Value,
    data_dir: &Path,
    workdir: &Path,
    home: &Path,
    raw_path: &str,
) -> Result<Option<Confinement>> {
    let paths = TurnPaths {
        workdir,
        home,
        artifact_dir: workdir,
        mirror: None,
        cache: None,
    };
    let Some(mut confine) = confinement_without_dev_shell(spec, &paths, data_dir)? else {
        return Ok(None);
    };
    confine.use_dev_shell_path(raw_path);
    Ok(Some(confine))
}

/// The harness resolved to the file the sandbox will run, which the sandbox is
/// then told to show.
pub(super) fn confine_invocation(
    mut invocation: adapter::Invocation,
    confine: Option<Confinement>,
) -> Result<(adapter::Invocation, Option<Confinement>)> {
    let Some(mut confine) = confine else {
        return Ok((invocation, None));
    };
    invocation.program = confine.with_program(&invocation.program)?;
    Ok((invocation, Some(confine)))
}

/// What a completion says the run ran under: the sandbox's fingerprint, or
/// `off`.
pub(super) fn sandbox_report(confine: Option<&Confinement>) -> String {
    confine.map_or_else(|| "off".to_string(), Confinement::fingerprint)
}

/// A repository's build cache, `cache/<repo id>`, shared by that repository's
/// runs and by nothing else. Without one a sandboxed `just setup` would fetch
/// every dependency again on every turn.
pub(super) fn repo_cache(data_dir: &Path, spec: &Value) -> Option<PathBuf> {
    let id = uuid::Uuid::parse_str(spec["repo_id"].as_str()?).ok()?;
    Some(data_dir.join("cache").join(id.to_string()))
}

pub(super) fn ensure_envrc(checkout: &Path) -> Result<()> {
    let envrc = checkout.join(".envrc");
    if !envrc.exists() {
        fs::write(&envrc, "use flake\n")?;
    }
    Ok(())
}

/// An unallowed `.envrc` makes `direnv exec` refuse to run, and the checkout is
/// fresh for every run, so the allow has to happen before the first command.
/// It only hashes the file, so the runner does it itself, into the allow-list a
/// sandboxed run can see (its own home) or the shared one when there is none.
pub(super) fn allow_envrc(checkout: &Path, confine: Option<&Confinement>) {
    let mut command = Command::new("direnv");
    command.arg("allow").arg(checkout);
    if let Some(confine) = confine {
        let data_home = confine.direnv_data_home();
        let _ = fs::create_dir_all(&data_home);
        command.env("XDG_DATA_HOME", data_home);
    }
    let _ = command.output();
}

/// The dev shell decides what `just`, the compiler, and the test runner are; the
/// agent must see the same ones the suite will.
pub(super) fn dev_shell_path(checkout: &Path, confine: Option<&Confinement>) -> Option<String> {
    let args = ["exec", ".", "sh", "-c", "printf %s \"$PATH\""];
    let mut command = match confine {
        // The checkout's `.envrc` is code the agent can have written.
        Some(confine) => confine.command(checkout, "direnv", &args).ok()?,
        None => {
            let mut command = Command::new("direnv");
            command.args(args).current_dir(checkout);
            command
        }
    };
    let output = command.output().ok()?;
    if !output.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&output.stdout).to_string())
}
