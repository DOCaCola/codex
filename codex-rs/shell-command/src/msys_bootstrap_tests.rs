use std::path::PathBuf;

use codex_protocol::parse_command::ParsedCommand;
use pretty_assertions::assert_eq;

use super::strip_msys_export;
use super::unwrap_msys_invocation;
use crate::parse_command::parse_command;
use crate::parse_command::parse_shell_script;

const BASH: &str = r"C:\msys64\usr\bin\bash.exe";
const PWSH: &str = r"C:\Program Files\PowerShell\7\pwsh.exe";

fn argv(parts: &[&str]) -> Vec<String> {
    parts.iter().map(|part| (*part).to_owned()).collect()
}

#[test]
fn export_followed_by_semicolon_keeps_friendly_name() {
    assert_eq!(
        parse_command(&argv(&[
            "bash",
            "-lc",
            "export MSYSTEM=UCRT64 CHERE_INVOKING=1; cat README.md",
        ])),
        vec![ParsedCommand::Read {
            cmd: "cat README.md".to_owned(),
            name: "README.md".to_owned(),
            path: PathBuf::from("README.md"),
        }],
    );
}

#[test]
fn export_followed_by_newline_keeps_friendly_name() {
    assert_eq!(
        parse_command(&argv(&[
            "bash",
            "-lc",
            "export CHERE_INVOKING=1 MSYSTEM='UCRT64' PYTHONUTF8=\"1\"\nrg -n needle src",
        ])),
        vec![ParsedCommand::Search {
            cmd: "rg -n needle src".to_owned(),
            query: Some("needle".to_owned()),
            path: Some("src".to_owned()),
        }],
    );
}

#[test]
fn unknown_script_omits_the_export() {
    assert_eq!(
        parse_command(&argv(&[
            "bash",
            "-lc",
            "export MSYSTEM=UCRT64 CHERE_INVOKING=1 OPENBLAS_NUM_THREADS=2\ncd Vicky\npy -3 run.py",
        ])),
        vec![ParsedCommand::Unknown {
            cmd: "cd Vicky\npy -3 run.py".to_owned(),
        }],
    );
}

#[test]
fn keeps_exports_that_are_not_a_literal_bootstrap() {
    for script in [
        "export PYTHONUTF8=1; cat README.md",
        "export MSYSTEM=$(whoami); cat README.md",
        "export MSYSTEM=\"$HOME\"; cat README.md",
        "export MSYSTEM=UCRT64 && cat README.md",
        "export MSYSTEM=UCRT64 CHERE_INVOKING",
        "export MSYSTEM=UCRT64 CHERE_INVOKING=1",
        "cat README.md; export MSYSTEM=UCRT64",
    ] {
        assert_eq!(strip_msys_export(script), script);
    }
}

#[test]
fn parse_shell_script_strips_the_export() {
    assert_eq!(
        parse_shell_script("export MSYSTEM=UCRT64 CHERE_INVOKING=1; ls src"),
        parse_shell_script("ls src"),
    );
}

#[test]
fn powershell_call_operator_unwraps_bash() {
    let script = "$env:MSYSTEM='UCRT64'\n$env:CHERE_INVOKING='1'\n& 'C:\\msys64\\usr\\bin\\bash.exe' -lc 'rg -n ''it''''s'' src'";
    assert_eq!(
        unwrap_msys_invocation(&argv(&[PWSH, "-Command", script])),
        Some(argv(&["bash.exe", "-lc", "rg -n 'it''s' src"])),
    );
    assert_eq!(
        parse_command(&argv(&[PWSH, "-Command", script])),
        vec![ParsedCommand::Search {
            cmd: "rg -n its src".to_owned(),
            query: Some("its".to_owned()),
            path: Some("src".to_owned()),
        }],
    );
}

#[test]
fn powershell_here_string_unwraps_bash() {
    let script = format!(
        "$env:MSYSTEM = \"UCRT64\"; $env:CHERE_INVOKING='1'\r\n@'\r\nexport MSYSTEM=UCRT64 CHERE_INVOKING=1\nsed -n '1,20p' notes.txt\r\n'@ | & '{BASH}' -s"
    );
    assert_eq!(
        parse_command(&argv(&[PWSH, "-Command", &script])),
        vec![ParsedCommand::Read {
            cmd: "sed -n '1,20p' notes.txt".to_owned(),
            name: "notes.txt".to_owned(),
            path: PathBuf::from("notes.txt"),
        }],
    );
}

#[test]
fn powershell_without_bash_call_is_unchanged() {
    for script in [
        "$env:MSYSTEM='UCRT64'\nGet-ChildItem",
        "& 'C:\\Windows\\System32\\cmd.exe' /c dir",
        "& \"$env:BASH\" -lc 'ls'",
        "& 'C:\\msys64\\usr\\bin\\bash.exe' -lc 'ls'; Remove-Item x",
        "@'\nls\n'@ | & 'C:\\msys64\\usr\\bin\\bash.exe' -lc 'cat'",
    ] {
        assert_eq!(
            unwrap_msys_invocation(&argv(&[PWSH, "-Command", script])),
            None,
        );
    }
}

#[test]
fn bash_without_bootstrap_is_unchanged() {
    assert_eq!(
        unwrap_msys_invocation(&argv(&[BASH, "-lc", "cat README.md"])),
        None,
    );
}
