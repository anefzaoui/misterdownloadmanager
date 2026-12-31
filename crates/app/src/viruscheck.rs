//! Post-download external virus scanner hook (#2739).
//!
//! Follows the IDM/FDM delegation model: runs the configured scanner directly via argv
//! (no shell), sequentially in a background thread, with a timeout; its output isn't read.
//! Exit codes are recorded for visibility rather than treated as threats, leaving detection
//! UI, quarantine, and removal to the antivirus software itself.

use crate::model::{Item, Status, VirusCheck};
use crate::settings::Settings;
use std::collections::VecDeque;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Debug, Clone)]
struct Job {
    id: u64,
    file_name: String,
    path: PathBuf,
    program: String,
    args: String,
    timeout: Duration,
}

#[derive(Debug, PartialEq, Eq)]
enum ScanOutcome {
    Exited(i32),
    Failed(String),
}

struct Running {
    job: Job,
    result: Arc<Mutex<Option<ScanOutcome>>>,
}

#[derive(Default)]
pub struct VirusChecks {
    queue: VecDeque<Job>,
    running: Option<Running>,
    notices: VecDeque<(&'static str, String)>,
    settled: bool,
}

impl VirusChecks {
    /// Whether `id` is currently being scanned or waiting in the queue.
    pub fn scanning(&self, id: u64) -> bool {
        self.queue.iter().any(|j| j.id == id)
            || self.running.as_ref().is_some_and(|r| r.job.id == id)
    }

    /// Queue a finished download for scanning when enabled and configured.
    pub fn finished(&mut self, id: u64, items: &[Item], settings: &Settings) {
        if !settings.virus_check {
            return;
        }
        self.check(id, items, settings);
    }

    /// Queue a finished download for manual scanning, ignoring the auto-check toggle.
    pub fn check(&mut self, id: u64, items: &[Item], settings: &Settings) {
        let program = settings.virus_check_path.trim();
        if program.is_empty() {
            return;
        }
        let Some(item) = items.iter().find(|i| i.id == id) else {
            return;
        };
        if item.status != Status::Complete || !item.dest.exists() {
            return;
        }
        if self.scanning(id) {
            return;
        }
        let args = if settings.virus_check_args.is_empty() {
            "%path%".to_owned()
        } else {
            settings.virus_check_args.clone()
        };
        let timeout_secs = settings.virus_check_timeout_secs.clamp(5, 3600) as u64;
        self.queue.push_back(Job {
            id,
            file_name: item.file_name.clone(),
            path: item.dest.clone(),
            program: program.to_owned(),
            args,
            timeout: Duration::from_secs(timeout_secs),
        });
    }

    /// Collect finished scan results and start the next queued job.
    /// Returns `true` if any item's note changed.
    pub fn poll(&mut self, items: &mut [Item], ctx: &egui::Context) -> bool {
        let mut changed = false;
        if !self.settled {
            self.settled = true;
            for item in items.iter_mut() {
                if item.virus_check == Some(VirusCheck::Checking)
                    && !self.queue.iter().any(|j| j.id == item.id)
                    && !self.running.as_ref().is_some_and(|r| r.job.id == item.id)
                {
                    // i18n: status note when MDM closed before the external antivirus scanner finished
                    item.note(crate::i18n::t("Virus check: interrupted"));
                    item.virus_check = Some(VirusCheck::Interrupted);
                    changed = true;
                }
            }
        }
        let done = self
            .running
            .as_ref()
            .and_then(|r| r.result.lock().unwrap().take());
        if let Some(outcome) = done
            && let Some(run) = self.running.take()
        {
            self.finish(run.job, outcome, items);
            changed = true;
        }
        if self.running.is_none()
            && let Some(job) = self.queue.pop_front()
        {
            changed = true;
            let folder = job.path.is_dir();
            if let Some(item) = items.iter_mut().find(|i| i.id == job.id) {
                if folder {
                    // i18n: a download's log: a finished torrent with several files is a folder, which MDM doesn't hand to the external antivirus scanner (many scan only a folder's first level)
                    item.note(crate::i18n::t(
                        "Virus check: not checked, the download is a folder; check it with your antivirus",
                    ));
                    item.virus_check = Some(VirusCheck::Folder);
                } else {
                    // i18n: status note while the external antivirus scanner checks a finished file
                    item.note(crate::i18n::t("Checking for viruses..."));
                    item.virus_check = Some(VirusCheck::Checking);
                }
            }
            if folder {
                // The next one waits for no result.
                ctx.request_repaint();
            } else {
                self.running = Some(start(job, ctx));
            }
        }
        changed
    }

    pub fn take_notice(&mut self) -> Option<(&'static str, String)> {
        self.notices.pop_front()
    }

    fn finish(&mut self, job: Job, outcome: ScanOutcome, items: &mut [Item]) {
        if let Some(item) = items.iter_mut().find(|i| i.id == job.id) {
            item.virus_check = Some(match outcome {
                ScanOutcome::Exited(code) => VirusCheck::Exited(code),
                ScanOutcome::Failed(_) => VirusCheck::Failed,
            });
        }
        match outcome {
            ScanOutcome::Exited(0) => {
                tracing::info!(id = job.id, path = %job.path.display(), "virus check finished");
                if let Some(item) = items.iter_mut().find(|i| i.id == job.id) {
                    // i18n: status note after the external virus scanner exited with code 0
                    item.note(crate::i18n::t("Virus check: finished"));
                }
            }
            ScanOutcome::Exited(code) => {
                tracing::info!(
                    id = job.id,
                    path = %job.path.display(),
                    exit_code = code,
                    "virus check finished with non-zero exit code"
                );
                if let Some(item) = items.iter_mut().find(|i| i.id == job.id) {
                    let msg = crate::i18n::fmt(
                        // i18n: status note after the external virus scanner exited with a non-zero code; {code} is the exit code
                        crate::i18n::t("Virus check: finished (exit code {code})"),
                        &[("code", &code.to_string())],
                    );
                    item.note(msg);
                }
            }
            ScanOutcome::Failed(detail) => {
                tracing::warn!(
                    id = job.id,
                    path = %job.path.display(),
                    detail = %detail,
                    "virus check failed to run"
                );
                let msg = crate::i18n::fmt(
                    // i18n: notice body when the external virus scanner fails to launch or times out; {file} is the download file name, {detail} is the reason
                    crate::i18n::t("Virus check failed for {file}: {detail}"),
                    &[("file", &job.file_name), ("detail", &detail)],
                );
                if let Some(item) = items.iter_mut().find(|i| i.id == job.id) {
                    item.note(msg.clone());
                }
                // i18n: notice window title for external virus scanner results
                self.notices
                    .push_back((crate::i18n::mark("Virus check"), msg));
            }
        }
    }
}

fn start(job: Job, ctx: &egui::Context) -> Running {
    let result: Arc<Mutex<Option<ScanOutcome>>> = Default::default();
    let out = result.clone();
    let wake = ctx.clone();
    let work = job.clone();
    std::thread::spawn(move || {
        let outcome = run_scanner(&work);
        *out.lock().unwrap() = Some(outcome);
        wake.request_repaint();
    });
    Running { job, result }
}

/// Split command-line arguments respecting single/double quotes without shell expansion.
/// Backslashes are preserved literally so paths remain intact.
fn split_args(input: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut current = String::new();
    let mut in_arg = false;
    let mut quote: Option<char> = None;

    for ch in input.chars() {
        match quote {
            Some(q) if ch == q => {
                quote = None;
            }
            Some(_) => {
                current.push(ch);
            }
            None if ch == '\'' || ch == '"' => {
                quote = Some(ch);
                in_arg = true;
            }
            None if ch.is_whitespace() => {
                if in_arg {
                    args.push(std::mem::take(&mut current));
                    in_arg = false;
                }
            }
            None => {
                current.push(ch);
                in_arg = true;
            }
        }
    }
    if in_arg {
        args.push(current);
    }
    args
}

/// Replace `%path%` inside a single argv token while preserving non-UTF-8 `Path` bytes.
fn expand_path_token(token: &str, path: &Path) -> OsString {
    if token == "%path%" {
        return path.as_os_str().to_os_string();
    }
    if !token.contains("%path%") {
        return OsString::from(token);
    }
    let mut out = OsString::new();
    let mut rest = token;
    while let Some(idx) = rest.find("%path%") {
        out.push(&rest[..idx]);
        out.push(path.as_os_str());
        rest = &rest[idx + "%path%".len()..];
    }
    out.push(rest);
    out
}

fn build_command_args(template: &str, path: &Path) -> Result<Vec<OsString>, String> {
    if !template.contains("%path%") {
        return Err("Arguments must contain %path% variable".to_owned());
    }
    Ok(split_args(template)
        .into_iter()
        .map(|tok| expand_path_token(&tok, path))
        .collect())
}

#[cfg(not(target_os = "android"))]
fn run_scanner(job: &Job) -> ScanOutcome {
    use std::process::{Command, Stdio};
    use std::time::Instant;

    let argv = match build_command_args(&job.args, &job.path) {
        Ok(a) => a,
        Err(e) => return ScanOutcome::Failed(e),
    };

    let mut cmd = Command::new(&job.program);
    cmd.args(argv)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    // A process group of its own, which the time limit ends whole.
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }

    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => return ScanOutcome::Failed(e.to_string()),
    };

    let deadline = Instant::now() + job.timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break Ok(st),
            Ok(None) => {
                if Instant::now() >= deadline {
                    end_with_children(&mut child);
                    break Err(format!("timed out after {} s", job.timeout.as_secs()));
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(e) => break Err(e.to_string()),
        }
    };

    match status {
        Ok(s) => match s.code() {
            Some(code) => ScanOutcome::Exited(code),
            None => ScanOutcome::Failed("scanner terminated by signal".to_owned()),
        },
        Err(msg) => ScanOutcome::Failed(msg),
    }
}

#[cfg(target_os = "android")]
fn run_scanner(_job: &Job) -> ScanOutcome {
    ScanOutcome::Failed("external scanners are not supported on Android".to_owned())
}

/// End the scanner and every program it started: a launcher's child would go on scanning.
#[cfg(not(target_os = "android"))]
fn end_with_children(child: &mut std::process::Child) {
    #[cfg(unix)]
    crate::unix::kill_group(child.id());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let _ = std::process::Command::new("taskkill")
            .args(["/T", "/F", "/PID", &child.id().to_string()])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
            .status();
    }
    let _ = child.kill();
    let _ = child.wait();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_args_handles_quotes_and_spaces() {
        assert_eq!(split_args("%path%"), vec!["%path%"]);
        assert_eq!(
            split_args("--no-summary --exclude=\"my folder\" '%path%'"),
            vec!["--no-summary", "--exclude=my folder", "%path%"]
        );
    }

    #[test]
    fn build_command_args_keeps_special_chars_literal() {
        let weird = Path::new("/tmp/a file $(whoami); rm -rf.txt");
        let args = build_command_args("--no-summary %path%", weird).unwrap();
        assert_eq!(args.len(), 2);
        assert_eq!(args[0], OsString::from("--no-summary"));
        assert_eq!(args[1], weird.as_os_str());
    }

    #[test]
    fn build_command_args_replaces_embedded_placeholder() {
        let p = Path::new("/tmp/test file.zip");
        let args = build_command_args("--file=%path%", p).unwrap();
        assert_eq!(args, vec![OsString::from("--file=/tmp/test file.zip")]);
    }

    #[test]
    fn build_command_args_requires_placeholder() {
        assert!(build_command_args("--no-summary", Path::new("/tmp/x")).is_err());
    }

    #[test]
    fn finish_delegates_exit_codes_without_notice() {
        let mut vc = VirusChecks::default();
        let job = Job {
            id: 1,
            file_name: "a.zip".to_owned(),
            path: PathBuf::from("/tmp/a.zip"),
            program: "/bin/clamscan".to_owned(),
            args: "%path%".to_owned(),
            timeout: Duration::from_secs(30),
        };
        vc.finish(job.clone(), ScanOutcome::Exited(0), &mut []);
        assert!(vc.take_notice().is_none());
        vc.finish(job.clone(), ScanOutcome::Exited(1), &mut []);
        assert!(vc.take_notice().is_none());
        vc.finish(job.clone(), ScanOutcome::Exited(50), &mut []);
        assert!(vc.take_notice().is_none());

        vc.finish(job, ScanOutcome::Failed("No such file".to_owned()), &mut []);
        assert!(vc.take_notice().is_some());
    }

    fn item(dir: &Path, name: &str) -> Item {
        let url = "https://example.com/a".parse().unwrap();
        let mut it = Item::new(7, url, dir.join(name), crate::model::Category::General);
        it.status = Status::Complete;
        it
    }

    /// The result is a value of the download's, whatever the language: kept in the saved list, and
    /// worded only when shown. A folder isn't handed over, and its row says so.
    #[test]
    fn the_result_is_kept_as_a_value() {
        let dir = tempfile::tempdir().unwrap();
        let mut items = [item(dir.path(), "a.zip")];
        let ctx = egui::Context::default();
        let mut vc = VirusChecks::default();
        let job = Job {
            id: 7,
            file_name: "a.zip".to_owned(),
            path: items[0].dest.clone(),
            program: "no-such-scanner".to_owned(),
            args: "%path%".to_owned(),
            timeout: Duration::from_secs(30),
        };
        vc.finish(job.clone(), ScanOutcome::Exited(1), &mut items);
        assert_eq!(items[0].virus_check, Some(VirusCheck::Exited(1)));
        assert_eq!(items[0].status_text(), "Complete (scan exit 1)");
        let saved = serde_json::to_string(&items[0]).unwrap();
        let read: Item = serde_json::from_str(&saved).unwrap();
        assert_eq!(read.virus_check, Some(VirusCheck::Exited(1)));
        // A folder: said, and nothing runs.
        vc.queue.push_back(Job {
            path: dir.path().to_path_buf(),
            ..job
        });
        assert!(vc.poll(&mut items, &ctx));
        assert_eq!(items[0].virus_check, Some(VirusCheck::Folder));
        assert!(vc.running.is_none());
        // MDM closed during a scan: the next start says so.
        items[0].virus_check = Some(VirusCheck::Checking);
        assert!(VirusChecks::default().poll(&mut items, &ctx));
        assert_eq!(items[0].virus_check, Some(VirusCheck::Interrupted));
    }

    /// The time limit ends what the scanner started too.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_time_limit_ends_the_scanners_children() {
        let dir = tempfile::tempdir().unwrap();
        let child = dir.path().join("child");
        let script = format!("sleep 60 & echo $! > '{}'; wait", child.display());
        let job = Job {
            id: 1,
            file_name: "a".to_owned(),
            path: PathBuf::from("a"),
            program: "/bin/sh".to_owned(),
            args: format!("-c \"{script}\" %path%"),
            timeout: Duration::from_secs(1),
        };
        assert!(matches!(run_scanner(&job), ScanOutcome::Failed(_)));
        let pid = std::fs::read_to_string(&child).unwrap();
        let stat = Path::new("/proc").join(pid.trim()).join("stat");
        let runs = || std::fs::read_to_string(&stat).is_ok_and(|s| !s.contains(") Z "));
        let begun = std::time::Instant::now();
        while runs() {
            assert!(begun.elapsed().as_secs() < 10, "its child still runs");
            // sleep-ok: a poll for the child's end, under the deadline above
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}
