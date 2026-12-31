use std::process::{Command, Output};

fn swaptop(arg: &str) -> Output {
    Command::new(env!("CARGO_BIN_EXE_swaptop"))
        .arg(arg)
        .output()
        .unwrap()
}

#[test]
fn help_and_version_print_and_exit() {
    let help = swaptop("--help");
    assert!(help.status.success());
    assert!(String::from_utf8_lossy(&help.stdout).contains("SWAPTOP_SERVERS"));
    let version = swaptop("-V");
    assert!(version.status.success());
    assert!(String::from_utf8_lossy(&version.stdout).contains(env!("CARGO_PKG_VERSION")));
}

#[test]
fn unknown_option_is_rejected() {
    let out = swaptop("--nope");
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("--nope"));
}
