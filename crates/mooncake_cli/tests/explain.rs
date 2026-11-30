use std::process::Command;

fn mooncake(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_mooncake"))
        .args(args)
        .output()
        .expect("the mooncake binary runs")
}

#[test]
fn explain_prints_the_explanation() {
    let out = mooncake(&["explain", "e0006"]);
    assert!(out.status.success(), "{out:?}");
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert!(stdout.starts_with("# Invalid number literal\n"), "{stdout}");
}

#[test]
fn explain_rejects_unknown_codes() {
    let out = mooncake(&["explain", "E9999"]);
    assert!(!out.status.success());
    let stderr = String::from_utf8(out.stderr).unwrap();
    assert_eq!(stderr, "error: `E9999` is not a mooncake diagnostic code\n");
}
