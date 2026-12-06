use super::wanted;
use crate::install::steps::Layout;
use crate::install::unit::{quoted, render, Recorded};
use std::path::Path;

#[test]
fn the_unit_is_exactly_the_planned_text() {
    let text = render(
        &wanted(Path::new("/home/ada/.local/share/hulahoop")),
        &Layout::system(),
    );
    let want = "[Unit]
Description=Hulahoop server and runner
After=network.target

[Service]
User=ada
WorkingDirectory=/home/ada/.local/share/hulahoop
Environment=\"PATH=/usr/local/bin:/usr/bin:/bin\"
Environment=\"HULAHOOP_CGROUPS=1\"
EnvironmentFile=-/home/ada/.config/hulahoop/service.env
ExecStart=\"/usr/local/lib/hulahoop/hulahoop\" up --listen \"127.0.0.1\" --port 9000 --data-dir \"/home/ada/.local/share/hulahoop\"
Restart=always
RestartSec=5
Delegate=yes
OOMPolicy=continue

[Install]
WantedBy=multi-user.target
";
    assert_eq!(text, want);
}

#[test]
fn quotes_backslashes_and_percents_are_escaped() {
    assert_eq!(quoted(r#"a"b\c%d"#), r#""a\"b\\c%%d""#);
}

#[test]
fn a_rendered_unit_reads_back_what_it_records() {
    let mut odd = wanted(Path::new("/data/100% \"mine\""));
    odd.path = r#"/opt/a b:/opt/50%:/opt/q"x\y"#.into();
    odd.listen = "0.0.0.0".into();
    odd.port = 9123;
    let recorded = Recorded::read(&render(&odd, &Layout::system()));
    assert_eq!(
        recorded,
        Recorded {
            path: Some(odd.path.clone()),
            listen: Some("0.0.0.0".into()),
            port: Some(9123),
        }
    );
}

#[test]
fn a_unit_this_code_did_not_write_records_nothing() {
    let recorded = Recorded::read("[Service]\nExecStart=/bin/true\n");
    assert_eq!(recorded, Recorded::default());
}
