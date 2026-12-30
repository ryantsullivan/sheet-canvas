//! When files last changed in git, for those that a checkout gave the same time.

use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// How far apart files are written that one checkout writes one after the other, in milliseconds.
const APART: u64 = 2000;
/// How long git may take for all of it. What it did not say by then stays as it is on disk.
const LONG: Duration = Duration::from_secs(5);

/// git in this folder, which reads and changes nothing, and runs no program that the project names.
pub(crate) fn git(root: &Path) -> Command {
    let mut git = Command::new("git");
    // Without it a console window opens for a moment on Windows (CREATE_NO_WINDOW).
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut git, 0x0800_0000);
    git.args(["--no-optional-locks", "-c", "core.fsmonitor=false", "-C"]).arg(root);
    git.stdin(Stdio::null()).stderr(Stdio::null());
    git
}

/// Which of these times, the last first, are within a moment of the one before or after.
pub(crate) fn tied(times: &[u64]) -> Vec<bool> {
    let near = |a: usize, b: usize| times[a].abs_diff(times[b]) <= APART;
    let all = 0..times.len();
    all.map(|n| (n > 0 && near(n - 1, n)) || (n + 1 < times.len() && near(n, n + 1))).collect()
}

/// Give each part of what a command says, which end in a zero byte, to `each` until that has enough. True
/// when the command came to its end by itself and did not fail.
fn parts_of(mut command: Command, until: Instant, mut each: impl FnMut(&str) -> bool) -> bool {
    let Ok(mut child) = command.stdout(Stdio::piped()).spawn() else { return false };
    let said = child.stdout.take().expect("it is piped");
    let (over, wait) = mpsc::channel::<()>();
    let watch = std::thread::spawn(move || {
        let left = until.saturating_duration_since(Instant::now());
        // It ends when the time is over, and when nobody listens any more.
        let long = wait.recv_timeout(left) == Err(mpsc::RecvTimeoutError::Timeout);
        if long {
            let _ = child.kill();
        }
        // Without a reader it fails at its next word.
        child.wait().is_ok_and(|status| status.success()) && !long
    });
    let mut all = true;
    for part in BufReader::new(said).split(0).map_while(Result::ok) {
        if !each(&String::from_utf8_lossy(&part)) {
            all = false;
            break;
        }
    }
    drop(over);
    watch.join().unwrap_or_default() && all
}

/// The one of `all` files and folders that the file at `path` is or is in, the innermost where a board's
/// folder holds others. What is said about a file is none of it.
fn part_of<'a>(path: &'a str, all: &HashSet<&str>) -> Option<&'a str> {
    let ends = path.match_indices('/').map(|(n, _)| n).chain([path.len()]);
    let own = ends.map(|end| &path[..end]).rfind(|own| all.contains(own))?;
    let mut within = path[own.len()..].split('/');
    (!within.any(|name| crate::home::SAID.contains(&name))).then_some(own)
}

/// When the last commit of each of these files or folders was, in milliseconds since 1970. Without those that
/// were changed since, or that git does not have. `all` are the files of the project, these among them.
pub(crate) fn last_commits(root: &Path, wanted: &[String], all: &[String]) -> HashMap<String, u64> {
    let until = Instant::now() + LONG;
    let wanted: HashSet<&str> = wanted.iter().map(String::as_str).collect();
    let all: HashSet<&str> = all.iter().map(String::as_str).collect();
    let with = |args: &[&str]| {
        let mut git = git(root);
        git.args(args);
        git
    };
    // Only those that git has are looked for, so that the look through the commits comes to an end.
    let mut left = HashSet::new();
    let listed = parts_of(with(&["ls-files", "-z"]), until, |path| {
        let own = part_of(path, &all).filter(|own| wanted.contains(own));
        left.extend(own.map(str::to_string));
        true
    });
    let changed = ["diff", "--name-only", "--no-ext-diff", "--relative", "-z", "HEAD"];
    // A file that git does not have yet changes the folder it is in.
    let new = ["ls-files", "--others", "--exclude-standard", "-z"];
    let known = listed
        && [&changed[..], &new[..]].into_iter().all(|args| {
            left.is_empty()
                || parts_of(with(args), until, |path| {
                    if let Some(path) = part_of(path, &all) {
                        left.remove(path);
                    }
                    true
                })
        });
    let mut found = HashMap::new();
    if !known || left.is_empty() {
        return found;
    }
    let log = ["log", "--format=%x01%ct", "--name-only", "--no-renames", "--relative", "-z"];
    let mut at = 0;
    parts_of(with(&log), until, |part| {
        if let Some(time) = part.strip_prefix('\u{1}') {
            at = time.parse::<u64>().unwrap_or_default() * 1000;
        } else if let Some(path) = part_of(part.strip_prefix('\n').unwrap_or(part), &all)
            && let Some(path) = left.take(path)
        {
            found.insert(path, at);
        }
        !left.is_empty()
    });
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_of_one_checkout_are_near_each_other() {
        assert_eq!(tied(&[90_000, 50_000, 49_000, 47_500, 10]), [false, true, true, true, false]);
        assert_eq!(tied(&[5]), [false]);
    }

    #[test]
    fn a_file_belongs_to_the_innermost_folder_there_is() {
        let all: HashSet<&str> = ["a.deck", "b.md", "n/c", "plan", "plan/login"].into();
        assert_eq!(part_of("a.deck/slides/1.json", &all), Some("a.deck"));
        assert_eq!(part_of("n/c/clip.json", &all), Some("n/c"));
        assert_eq!(part_of("b.md", &all), Some("b.md"));
        assert_eq!(part_of("a.deck/comments/1.json", &all), None);
        assert_eq!(part_of("a.decks/1.json", &all), None);
        assert_eq!(part_of("plan/board.jsonl", &all), Some("plan"));
        assert_eq!(part_of("plan/login/canvas.json", &all), Some("plan/login"));
    }

    #[test]
    fn a_folder_has_the_time_of_its_last_commit_unless_it_was_changed() {
        let root = std::env::temp_dir().join(format!("canvas-dates-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let root = root.as_path();
        let write = |path: &str| {
            let file = root.join(path);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, path).unwrap();
        };
        let run = |args: &[&str], day: u32| {
            let at = format!("2026-01-0{day}T12:00:00Z");
            let who = ["-c", "user.name=T", "-c", "user.email=t@team.example"];
            let who = who.into_iter().chain(["-c", "commit.gpgsign=false"]);
            let done = git(root).args(who).args(args).env("GIT_COMMITTER_DATE", at).status();
            done.is_ok_and(|status| status.success())
        };
        if !run(&["init", "-q"], 1) {
            return;
        }
        let committed = ["plan/board.jsonl", "a.deck/1.json", "b.deck/1.json", "plan/login/c.json"];
        for (n, path) in committed.into_iter().enumerate() {
            write(path);
            assert!(run(&["add", "."], 1) && run(&["commit", "-qm", path], n as u32 + 1));
        }
        write("a.deck/2.json");
        let all = ["plan", "plan/login", "a.deck", "b.deck", "new.deck"].map(String::from);
        let mut found: Vec<_> = last_commits(root, &all, &all).into_iter().collect();
        found.sort();
        let day = |n: u64| 1_767_268_800_000 + (n - 1) * 86_400_000;
        let is = |path: &str, n| (path.to_string(), day(n));
        assert_eq!(found, [is("b.deck", 3), is("plan", 1), is("plan/login", 4)]);
        // One that is not asked about does not count for the one it is in.
        assert_eq!(last_commits(root, &all[..1], &all)["plan"], day(1));
        let _ = std::fs::remove_dir_all(root);
    }
}
