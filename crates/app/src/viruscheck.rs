//! Virus checking (Options → Downloads → Virus checking settings): when a downloaded Windows
//! program (`.exe`) finishes, MDM runs the scanner program the user chose with the file's path
//! and the configured arguments: `<program> <file path> <arguments>`. Windows only.

use std::path::Path;
#[cfg(windows)]
use std::process::Command;

/// Run the scanner on `path`. `exe` is the program chosen in Options, `args` its arguments as
/// typed (split on spaces, with double quotes for an argument that has spaces), and `name` the
/// download's name for the log. Runs on its own thread (`App::start_virus_check`), never on the
/// window's.
#[cfg(windows)]
pub fn run(exe: &str, args: &str, path: &Path, name: &str) {
    let program = Path::new(exe);
    if !program.is_file() {
        tracing::warn!(
            "virus check: the program {exe} isn't there; {name} wasn't scanned"
        );
        return;
    }
    let mut cmd = Command::new(program);
    cmd.arg(path);
    cmd.args(split_args(args));
    match cmd.spawn() {
        Ok(_child) => {
            tracing::info!(
                "virus check: {exe} started on {name} ({})",
                path.display()
            );
        }
        Err(e) => {
            tracing::warn!("virus check: couldn't start {exe}: {e}");
        }
    }
}

/// Split a typed argument string into arguments: spaces separate them, double quotes keep a
/// group together (a quoted argument's quotes are dropped), and a backslash before a quote
/// escapes it. Empty: no arguments.
pub fn split_args(args: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    let mut any = false;
    let mut chars = args.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                quoted = !quoted;
                any = true;
            }
            '\\' if chars.peek() == Some(&'"') => {
                cur.push('"');
                chars.next();
                any = true;
            }
            c if c.is_whitespace() && !quoted => {
                if any {
                    out.push(std::mem::take(&mut cur));
                    any = false;
                }
            }
            c => {
                cur.push(c);
                any = true;
            }
        }
    }
    if any {
        out.push(cur);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::split_args;

    #[test]
    fn arguments_split_like_a_command_line() {
        assert_eq!(split_args(""), Vec::<String>::new());
        assert_eq!(split_args("  /scan --quiet "), vec!["/scan", "--quiet"]);
        assert_eq!(
            split_args(r#"--name "a file" /x"#),
            vec!["--name", "a file", "/x"]
        );
        assert_eq!(split_args(r#"a \"b\" c"#), vec!["a", "\"b\"", "c"]);
    }
}