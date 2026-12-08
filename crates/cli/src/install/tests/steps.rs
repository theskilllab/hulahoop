use super::{layout, temp_dir, wanted};
use crate::install::steps::{clean_path, steps, Flags, Layout, ServiceState, Step, Wanted, Who};
use crate::install::unit::{render, Recorded};
use std::ffi::OsStr;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

const STOPPED: ServiceState = ServiceState {
    enabled: false,
    active: false,
};
const RUNNING: ServiceState = ServiceState {
    enabled: true,
    active: true,
};

/// An unpacked release: `hulahoop`, `tools/jj` and `tools/jj.LICENSE`.
fn release(root: &Path) -> PathBuf {
    let pack = root.join("pack");
    fs::create_dir_all(pack.join("tools")).unwrap();
    let exe = pack.join("hulahoop");
    fs::write(&exe, "the binary").unwrap();
    fs::set_permissions(&exe, fs::Permissions::from_mode(0o755)).unwrap();
    fs::write(pack.join("tools/jj"), "jj").unwrap();
    fs::set_permissions(pack.join("tools/jj"), fs::Permissions::from_mode(0o755)).unwrap();
    fs::write(pack.join("tools/jj.LICENSE"), "license").unwrap();
    exe
}

/// Runs each step that only places files, as the user, in the test's layout.
fn run_file_steps(planned: &[Step]) {
    for step in planned {
        if matches!(step, Step::Copy { .. } | Step::Link { .. }) {
            let argv = step.argv();
            let status = Command::new(&argv[0]).args(&argv[1..]).status().unwrap();
            assert!(status.success(), "{argv:?}");
        }
    }
}

fn staged(wanted: &Wanted, root: &Path) {
    let path = wanted.staged_unit();
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, render(wanted, &layout(root))).unwrap();
}

#[test]
fn an_empty_machine_gets_every_step_in_order() {
    let root = temp_dir("empty");
    let exe = release(&root);
    let layout = layout(&root);
    let wanted = wanted(&root.join("data"));

    let planned = steps(&wanted, &layout, &exe, STOPPED).unwrap();
    let copy = |from: PathBuf, to: PathBuf, mode| Step::Copy { from, to, mode };
    assert_eq!(
        planned,
        vec![
            copy(exe.clone(), layout.binary(), 0o755),
            copy(root.join("pack/tools/jj"), layout.tools().join("jj"), 0o755),
            copy(
                root.join("pack/tools/jj.LICENSE"),
                layout.tools().join("jj.LICENSE"),
                0o644
            ),
            Step::Link {
                target: layout.binary(),
                link: layout.link()
            },
            copy(wanted.staged_unit(), layout.unit(), 0o644),
            Step::DaemonReload,
            Step::Enable,
            Step::Start,
        ]
    );
    let _ = fs::remove_dir_all(root);
}

#[test]
#[cfg_attr(
    not(target_os = "linux"),
    ignore = "the steps run GNU install, as on Linux"
)]
fn once_installed_and_running_nothing_is_left_to_do() {
    let root = temp_dir("again");
    let exe = release(&root);
    let layout = layout(&root);
    let wanted = wanted(&root.join("data"));
    staged(&wanted, &root);

    run_file_steps(&steps(&wanted, &layout, &exe, STOPPED).unwrap());
    assert_eq!(steps(&wanted, &layout, &exe, RUNNING).unwrap(), vec![]);
    let _ = fs::remove_dir_all(root);
}

#[test]
#[cfg_attr(
    not(target_os = "linux"),
    ignore = "the steps run GNU install, as on Linux"
)]
fn a_new_binary_is_copied_and_the_running_service_restarted() {
    let root = temp_dir("newer");
    let exe = release(&root);
    let layout = layout(&root);
    let wanted = wanted(&root.join("data"));
    staged(&wanted, &root);
    run_file_steps(&steps(&wanted, &layout, &exe, STOPPED).unwrap());

    fs::write(&exe, "a newer binary").unwrap();
    assert_eq!(
        steps(&wanted, &layout, &exe, RUNNING).unwrap(),
        vec![
            Step::Copy {
                from: exe.clone(),
                to: layout.binary(),
                mode: 0o755
            },
            Step::Restart,
        ]
    );
    let _ = fs::remove_dir_all(root);
}

#[test]
fn the_step_commands_are_the_planned_ones() {
    let layout = Layout::system();
    let link = Step::Link {
        target: layout.binary(),
        link: layout.link(),
    };
    assert_eq!(
        link.argv().join(" "),
        "ln -sfn /usr/local/lib/hulahoop/hulahoop /usr/local/bin/hulahoop"
    );
    assert_eq!(
        Step::Restart.argv().join(" "),
        "systemctl restart hulahoop.service"
    );
    assert_eq!(
        Step::DaemonReload.argv().join(" "),
        "systemctl daemon-reload"
    );
}

fn who() -> Who {
    Who {
        user: "ada".into(),
        home: "/home/ada".into(),
        data_dir: "/home/ada/.local/share/hulahoop".into(),
    }
}

fn installed() -> Option<Recorded> {
    Some(Recorded {
        path: Some("/recorded/bin".into()),
        listen: Some("0.0.0.0".into()),
        port: Some(9100),
    })
}

#[test]
fn a_second_install_keeps_what_the_unit_records() {
    let wanted = Wanted::resolve(who(), &Flags::default(), installed(), "/shell/bin".into());
    assert_eq!(
        (wanted.path.as_str(), wanted.listen.as_str(), wanted.port),
        ("/recorded/bin", "0.0.0.0", 9100)
    );
}

#[test]
fn flags_replace_what_the_unit_records() {
    let flags = Flags {
        listen: None,
        port: Some(9200),
        refresh_path: true,
        ..Flags::default()
    };
    let wanted = Wanted::resolve(who(), &flags, installed(), "/shell/bin".into());
    assert_eq!(
        (wanted.path.as_str(), wanted.listen.as_str(), wanted.port),
        ("/shell/bin", "0.0.0.0", 9200)
    );
}

#[test]
fn a_first_install_takes_the_shell_path_and_the_defaults() {
    let wanted = Wanted::resolve(who(), &Flags::default(), None, "/shell/bin".into());
    assert_eq!(
        (wanted.path.as_str(), wanted.listen.as_str(), wanted.port),
        ("/shell/bin", "127.0.0.1", 9000)
    );
}

#[test]
fn the_recorded_path_keeps_absolute_entries_once_without_the_release_tools() {
    let path = clean_path(
        OsStr::new("/tmp/x/tools:/usr/bin:bin:/usr/bin::/home/ada/.local/bin"),
        Path::new("/tmp/x/tools"),
    );
    assert_eq!(path, "/usr/bin:/home/ada/.local/bin");
}
