//! Which sandbox a command runs in, and the environment's tools it sees.

use super::commands::Recorded;
use super::*;
use crate::environment::Environment;

/// The sandbox of one turn, or `None` when the server turned it off, which is
/// said in the log on every run. A missing or unusable tool is an error, so a
/// run never quietly goes without the sandbox it was promised. The
/// environment trusts the tree from outside, into the run's own data home or,
/// with no sandbox, the shared one, shows the folders its tools are in,
/// points its cache variables into the repository's cache, and gives its
/// tools' PATH from inside.
/// The program each of the repository's commands starts with is shown
/// wherever it lives.
pub(super) fn confinement(
    spec: &Value,
    paths: &TurnPaths,
    data_dir: &Path,
    env: &dyn Environment,
    recorded: &Recorded,
) -> Result<Option<Confinement>> {
    let Some(mut confine) = confinement_without_dev_shell(spec, paths, data_dir)? else {
        env.trust(paths.workdir, None);
        return Ok(None);
    };
    env.trust(paths.workdir, Some(&confine));
    let footprint = env.footprint();
    for dir in &footprint.read_dirs {
        confine.read_also(dir);
    }
    confine.cache_also(&footprint.cache_variables);
    if let Some(tools) = env.tool_path(paths.workdir, Some(&confine)) {
        confine.use_dev_shell_path(&tools);
    }
    for program in recorded.programs() {
        let _ = confine.with_program(&program);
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
/// runs and by nothing else. Without one a sandboxed setup command would fetch
/// every dependency again on every turn.
pub(super) fn repo_cache(data_dir: &Path, spec: &Value) -> Option<PathBuf> {
    let id = uuid::Uuid::parse_str(spec["repo_id"].as_str()?).ok()?;
    Some(data_dir.join("cache").join(id.to_string()))
}
