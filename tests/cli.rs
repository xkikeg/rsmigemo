//! The `rsmigemo` command, run as a separate process.

// The fixture directory has no `.dat` files, so the command falls back to
// the built-in tables.
#![cfg(feature = "embedded-tables")]

mod common;

use std::io::Write as _;
use std::process::{Command, Output, Stdio};

use common::TempDir;

const FIXTURE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/migemo-dict");

/// The pattern for `ak` with the fixture, in each syntax.
const RUST: &str = "(?:[悪明朱秋紅赤]|ak|あ[かきくけこっ]|ア[カキクケコッ]|ａｋ|ｱ[ｯｶｷｸｹｺ])";
const CMIGEMO: &str = "([悪明朱秋紅赤]|ak|あ[かきくけこっ]|ア[カキクケコッ]|ａｋ|ｱ[ｯｶｷｸｹｺ])";
const EMACS: &str = r"\([悪明朱秋紅赤]\|a\s-*k\|あ\s-*[かきくけこっ]\|ア\s-*[カキクケコッ]\|ａ\s-*ｋ\|ｱ\s-*[ｯｶｷｸｹｺ]\)";
const VIM: &str = r"\%([悪明朱秋紅赤]\|a\_s*k\|あ\_s*[かきくけこっ]\|ア\_s*[カキクケコッ]\|ａ\_s*ｋ\|ｱ\_s*[ｯｶｷｸｹｺ]\)";

fn rsmigemo(args: &[&str], stdin: &str) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_rsmigemo"))
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(stdin.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

/// Run successfully and return stdout.
fn stdout(args: &[&str], stdin: &str) -> String {
    let out = rsmigemo(args, stdin);
    assert!(
        out.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

/// Fail and return stderr.
fn stderr(args: &[&str]) -> String {
    let out = rsmigemo(args, "");
    assert!(!out.status.success(), "{args:?} should fail");
    String::from_utf8(out.stderr).unwrap()
}

#[test]
fn word_in_each_syntax() {
    let word = |flags: &[&str]| stdout(&[&["-d", FIXTURE, "-w", "ak"], flags].concat(), "");
    assert_eq!(word(&[]), format!("{RUST}\n"), "the default");
    assert_eq!(word(&["-r"]), format!("{RUST}\n"));
    assert_eq!(word(&["-c"]), format!("{CMIGEMO}\n"));
    assert_eq!(word(&["-e"]), format!("{EMACS}\n"));
    // No trailing newline with -v: Vim's `system()` would keep it.
    assert_eq!(word(&["-v"]), VIM);
    assert_eq!(word(&["--vim", "--nonewline"]), VIM.replace(r"\_s*", ""));
}

#[test]
fn last_syntax_flag_wins() {
    let word = |flags: &[&str]| stdout(&[&["-d", FIXTURE, "-w", "ak"], flags].concat(), "");
    assert_eq!(word(&["-v", "-e"]), format!("{EMACS}\n"));
    assert_eq!(word(&["-e", "-c"]), format!("{CMIGEMO}\n"));
    assert_eq!(word(&["-c", "-r"]), format!("{RUST}\n"));
}

#[test]
fn queries_from_stdin() {
    // CRLF line ends are accepted.
    let quiet = stdout(&["-q", "-d", FIXTURE], "ak\r\nn\n");
    assert_eq!(
        quiet,
        format!("{RUST}\n[nなにぬねのんナニヌネノンｎﾅﾆﾇﾈﾉﾝ]\n")
    );

    let chatty = stdout(&["-d", FIXTURE], "ak\n");
    assert!(chatty.starts_with("QUERY: PATTERN: "), "{chatty}");
    assert!(chatty.contains(RUST), "{chatty}");
}

#[test]
fn save_and_load_sdict() {
    let dir = TempDir::new("save");
    let sdict = dir.path().join("migemo-sdict");
    let sdict = sdict.to_str().unwrap();
    let saved = stdout(&["-d", FIXTURE, "--save", sdict], "");
    assert!(saved.starts_with("sdict saved to: "), "{saved}");
    assert_eq!(
        stdout(&["--sdict", sdict, "-w", "ak"], ""),
        format!("{RUST}\n")
    );
    // A text dictionary is not an sdict.
    assert!(stderr(&["--sdict", FIXTURE]).contains("missing MGS1 signature"));
}

#[test]
fn strict_rejects_malformed_files() {
    let dir = TempDir::new("strict");
    // A word with a NUL: dropped leniently, an error strictly.
    let dict = dir.write("migemo-dict", "あか\t赤\tx\0y\n");
    let dict = dict.to_str().unwrap();
    assert!(stdout(&["-d", dict, "-c", "-w", "aka"], "").starts_with("(赤|aka|"));
    let err = stderr(&["--strict", "-d", dict, "-w", "aka"]);
    assert!(err.contains("line contains a NUL character"), "{err}");

    // An sdict with a byte after the words: ignored leniently, an error
    // strictly.
    let sdict = dir.path().join("migemo-sdict");
    let sdict = sdict.to_str().unwrap();
    stdout(&["-d", FIXTURE, "--save", sdict], "");
    let mut bytes = std::fs::read(sdict).unwrap();
    bytes.push(0);
    std::fs::write(sdict, bytes).unwrap();
    assert_eq!(
        stdout(&["--sdict", sdict, "-w", "ak"], ""),
        format!("{RUST}\n")
    );
    let err = stderr(&["--strict", "--sdict", sdict, "-w", "ak"]);
    assert!(err.contains("trailing data after the words"), "{err}");
}

#[test]
fn subdict_is_merged() {
    let dir = TempDir::new("subdict");
    let sub = dir.write("sub-dict", "あお\t青\n");
    let sub = sub.to_str().unwrap();
    for flag in ["-s", "-u"] {
        let out = stdout(&["-d", FIXTURE, flag, sub, "-c", "-w", "ao"], "");
        assert!(out.starts_with("(青|ao|あお"), "{flag}: {out}");
    }
}

#[test]
fn long_option_with_value_after_equals() {
    let dict = format!("--dict={FIXTURE}");
    assert_eq!(stdout(&[&dict, "--word=ak"], ""), format!("{RUST}\n"));
    // Only the first `=` splits.
    let out = stdout(&[&dict, "-c", "--word=a=k"], "");
    assert!(out.starts_with("(a=k|"), "{out}");
    assert!(stderr(&["--quiet=yes"]).contains("--quiet takes no value"));
    assert!(stderr(&["--bogus=1"]).contains("unknown option: --bogus"));
}

#[test]
fn usage_errors() {
    assert!(stderr(&["kensaku"]).contains("unexpected argument: kensaku (use -w"));
    assert!(stderr(&["--bogus"]).contains("unknown option: --bogus"));
    assert!(stderr(&["-w"]).contains("missing argument: -w"));
    assert!(stderr(&["--sdict", FIXTURE, "-d", FIXTURE]).contains("--sdict conflicts"));
    assert!(
        stderr(&["-d", "/nonexistent/migemo-dict"])
            .starts_with("ERROR: /nonexistent/migemo-dict: ")
    );
}

#[test]
fn help() {
    let help = stdout(&["--help"], "");
    assert!(help.contains("USAGE: rsmigemo [OPTIONS]"), "{help}");
    assert!(help.contains("-c --cmigemo"), "{help}");
}
