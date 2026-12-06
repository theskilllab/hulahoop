use super::path_with;
use std::ffi::OsStr;
use std::path::Path;

#[test]
fn tools_go_first_on_a_path_without_them() {
    let changed = path_with(Path::new("/opt/h/tools"), OsStr::new("/usr/bin:/bin"));
    assert_eq!(
        changed.as_deref(),
        Some(OsStr::new("/opt/h/tools:/usr/bin:/bin"))
    );
}

#[test]
fn a_path_that_already_starts_with_the_tools_is_left_alone() {
    let changed = path_with(
        Path::new("/opt/h/tools"),
        OsStr::new("/opt/h/tools:/usr/bin"),
    );
    assert_eq!(changed, None);
}

/// Further down the PATH is not first: a `jj` before it would still win.
#[test]
fn tools_later_on_the_path_are_moved_in_front() {
    let changed = path_with(
        Path::new("/opt/h/tools"),
        OsStr::new("/home/a/bin:/opt/h/tools"),
    );
    assert_eq!(
        changed.as_deref(),
        Some(OsStr::new("/opt/h/tools:/home/a/bin:/opt/h/tools"))
    );
}

#[test]
fn an_empty_path_becomes_just_the_tools() {
    let changed = path_with(Path::new("/opt/h/tools"), OsStr::new(""));
    assert_eq!(changed.as_deref(), Some(OsStr::new("/opt/h/tools")));
}
