use std::process::{Command, Output};

fn run(arg: &str) -> Output {
    Command::new(env!("CARGO_BIN_EXE_llama-swap-top"))
        .arg(arg)
        .output()
        .unwrap()
}

#[test]
fn help_and_version_print_and_exit() {
    let help = run("--help");
    assert!(help.status.success());
    assert!(String::from_utf8_lossy(&help.stdout).contains("LLAMA_SWAP_TOP_SERVERS"));
    let version = run("-V");
    assert!(version.status.success());
    assert!(String::from_utf8_lossy(&version.stdout).contains(env!("CARGO_PKG_VERSION")));
}

#[test]
fn unknown_option_is_rejected() {
    let out = run("--nope");
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("--nope"));
}
