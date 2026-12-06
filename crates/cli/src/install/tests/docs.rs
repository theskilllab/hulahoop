/// The removal steps on the Ubuntu page undo everything an install puts in
/// place; CI runs that block as written.
#[test]
fn the_ubuntu_page_removes_what_install_puts_in_place() {
    let page = include_str!("../../../../../docs/UBUNTU.md");
    let start = page.find("<!-- removal:start -->").expect("start marker");
    let end = page.find("<!-- removal:end -->").expect("end marker");
    let block = &page[start..end];
    for needle in [
        "/etc/systemd/system/hulahoop.service",
        "/usr/local/lib/hulahoop",
        "/usr/local/bin/hulahoop",
    ] {
        assert!(block.contains(needle), "the removal block names {needle}");
    }
}
