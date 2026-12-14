//! The service's files as `hulahoop update` keeps them: the backup it puts
//! back from, and who may run the update.

use crate::install::Layout;
use crate::update::service::{refusal, Service};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use tempfile::TempDir;

fn write(path: &Path, text: &str, mode: u32) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
}

fn mode(path: &Path) -> u32 {
    fs::metadata(path)
        .unwrap_or_else(|e| panic!("{}: {e}", path.display()))
        .permissions()
        .mode()
        & 0o7777
}

#[test]
fn back_up_copies_the_binary_and_the_tools_with_their_modes() {
    let root = TempDir::new().unwrap();
    let layout = Layout {
        prefix: root.path().join("usr/local"),
        unit_dir: root.path().join("etc/systemd/system"),
    };
    write(&layout.binary(), "the old hulahoop", 0o755);
    write(&layout.tools().join("jj"), "the old jj", 0o755);
    write(&layout.tools().join("jj.LICENSE"), "the licence", 0o644);
    let data = root.path().join("data");
    let previous = data.join("install/previous");
    write(&previous.join("hulahoop"), "an older backup", 0o755);
    write(
        &previous.join("tools/gone"),
        "a tool no longer shipped",
        0o755,
    );

    let service = Service::new(layout, &data);
    service.back_up().expect("the backup is made");

    let binary = previous.join("hulahoop");
    assert_eq!(fs::read_to_string(&binary).unwrap(), "the old hulahoop");
    assert_eq!(mode(&binary), 0o755);
    let jj = previous.join("tools/jj");
    assert_eq!(fs::read_to_string(&jj).unwrap(), "the old jj");
    assert_eq!(mode(&jj), 0o755);
    let licence = previous.join("tools/jj.LICENSE");
    assert_eq!(fs::read_to_string(&licence).unwrap(), "the licence");
    assert_eq!(mode(&licence), 0o644);
    assert!(
        !previous.join("tools/gone").exists(),
        "the older backup is replaced, not merged"
    );
}

#[test]
fn root_is_refused_and_a_person_is_not() {
    let reason = refusal(true).expect("root is refused");
    assert_eq!(
        reason,
        "run hulahoop update as the person the service runs as, not as root; it asks for sudo itself"
    );
    assert_eq!(refusal(false), None);
}
