//! Suggestions for the composer: "/" lists the agent's commands and skills, "@" the
//! project's files, as the agents' own input boxes do.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, LazyLock, Mutex},
    time::{Duration, Instant},
};

use mau_core::proto::Completion;

fn home() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap_or_default())
}

/// "description:" from a markdown file's front matter, or its first text line.
fn describe(path: &Path) -> String {
    let Ok(text) = std::fs::read_to_string(path) else { return String::new() };
    let mut in_front = false;
    for (i, line) in text.lines().enumerate() {
        let l = line.trim();
        if i == 0 && l == "---" {
            in_front = true;
            continue;
        }
        if in_front {
            if l == "---" {
                in_front = false;
                continue;
            }
            if let Some(d) = l.strip_prefix("description:") {
                return d.trim().trim_matches('"').chars().take(140).collect();
            }
            continue;
        }
        if !l.is_empty() && !l.starts_with('#') {
            return l.chars().take(140).collect();
        }
    }
    String::new()
}

fn md_commands(dir: &Path, prefix: &str, out: &mut Vec<(String, String)>) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        if p.extension().is_some_and(|x| x == "md") {
            let name = p.file_stem().unwrap_or_default().to_string_lossy().into_owned();
            out.push((format!("{prefix}{name}"), describe(&p)));
        }
    }
}

fn skills(dir: &Path, out: &mut Vec<(String, String)>) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path().join("SKILL.md");
        if p.exists() {
            out.push((e.file_name().to_string_lossy().into_owned(), describe(&p)));
        }
    }
}

/// The agent's commands matching `query` (what follows the "/").
pub fn slash(agent: &str, cwd: &str, query: &str) -> Vec<Completion> {
    let mut all: Vec<(String, String)> = Vec::new();
    // Agents we do not know get Claude Code's: most take after it.
    let kind = crate::transcript::Kind::of(agent).unwrap_or(crate::transcript::Kind::Claude);
    all.extend(kind.commands().iter().map(|(n, d)| (n.to_string(), d.to_string())));
    let sources = kind.command_sources(Path::new(cwd), &home());
    for (dir, prefix) in &sources.markdown {
        md_commands(dir, prefix, &mut all);
    }
    for dir in &sources.skills {
        skills(dir, &mut all);
    }
    let q = query.to_lowercase();
    let mut seen = std::collections::HashSet::new();
    let mut hits: Vec<(u8, Completion)> = all
        .into_iter()
        .filter(|(n, _)| seen.insert(n.clone()))
        .filter_map(|(n, d)| {
            let l = n.to_lowercase();
            let rank = if l.starts_with(&q) {
                0
            } else if l.contains(&q) {
                1
            } else if d.to_lowercase().contains(&q) && !q.is_empty() {
                2
            } else {
                return None;
            };
            Some((rank, Completion { insert: format!("/{n}"), title: format!("/{n}"), detail: d }))
        })
        .collect();
    hits.sort_by_key(|h| h.0);
    hits.into_iter().map(|(_, c)| c).take(40).collect()
}

/// How long a project's list of files is used before it is made again.
const FRESH: Duration = Duration::from_secs(30);
/// The most files listed, and folders looked into, for one project.
const MAX_FILES: usize = 20_000;
const MAX_DIRS: usize = 5_000;

/// A project's files as last listed (`at`: when; never yet when `None`).
#[derive(Default)]
struct Listing {
    at: Option<Instant>,
    files: Arc<Vec<String>>,
}

/// The listings by project folder. Each has its own lock, held while it is made: the keys
/// typed while a big project is listed wait for that one list rather than each starting
/// another.
static FILES: LazyLock<Mutex<HashMap<String, Arc<Mutex<Listing>>>>> = LazyLock::new(Default::default);

/// A project's files, for a while: git's list when it is a repository, else a short walk.
fn project_files(cwd: &str) -> Arc<Vec<String>> {
    let entry = {
        let mut all = FILES.lock().unwrap();
        // Lists past their time are dead weight (one being made is kept, and so is one not
        // started yet: its maker has yet to lock it).
        all.retain(|_, l| l.try_lock().map_or(true, |l| l.at.is_none_or(|t| t.elapsed() < FRESH)));
        all.entry(cwd.to_string()).or_default().clone()
    };
    let mut listing = entry.lock().unwrap_or_else(|e| e.into_inner());
    if listing.at.is_some_and(|t| t.elapsed() < FRESH) {
        return listing.files.clone();
    }
    let files = Arc::new(git_files(cwd).unwrap_or_else(|| walk(Path::new(cwd))));
    *listing = Listing { at: Some(Instant::now()), files: files.clone() };
    files
}

/// `git ls-files` in `cwd`, when it is a repository. The repository's own settings must not
/// run anything: an fsmonitor hook is a command of the repository's choosing.
fn git_files(cwd: &str) -> Option<Vec<String>> {
    let out = std::process::Command::new("git")
        .args(["--no-optional-locks", "-c", "core.fsmonitor=false", "-c", "core.untrackedCache=false", "-C", cwd])
        .args(["ls-files", "--cached", "--others", "--exclude-standard"])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()
        .filter(|o| o.status.success())?;
    Some(String::from_utf8_lossy(&out.stdout).lines().take(MAX_FILES).map(String::from).collect())
}

/// The files under `root`, not following links (a link to a folder above would never end),
/// within `MAX_DIRS` folders and `MAX_FILES` files.
fn walk(root: &Path) -> Vec<String> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    let mut dirs = 0;
    while let Some(dir) = stack.pop() {
        dirs += 1;
        if dirs > MAX_DIRS {
            break;
        }
        for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') || matches!(name.as_str(), "node_modules" | "target" | "build" | "dist" | "Pods") {
                continue;
            }
            let Ok(kind) = e.file_type() else { continue };
            let p = e.path();
            if kind.is_dir() {
                stack.push(p);
            } else if let Ok(rel) = p.strip_prefix(root) {
                out.push(rel.to_string_lossy().into_owned());
            }
            if out.len() >= MAX_FILES {
                return out;
            }
        }
    }
    out
}

/// Files whose path matches `query` (what follows the "@"): file names first.
pub fn files(cwd: &str, query: &str) -> Vec<Completion> {
    let q = query.to_lowercase();
    let list = project_files(cwd);
    let mut hits: Vec<(u8, usize, &String)> = list
        .iter()
        .filter_map(|p| {
            let l = p.to_lowercase();
            let name = l.rsplit('/').next().unwrap_or(&l);
            let rank = if q.is_empty() || name.starts_with(&q) {
                0
            } else if name.contains(&q) {
                1
            } else if l.contains(&q) {
                2
            } else {
                return None;
            };
            Some((rank, p.len(), p))
        })
        .collect();
    hits.sort();
    hits.into_iter()
        .take(30)
        .map(|(_, _, p)| {
            let name = p.rsplit('/').next().unwrap_or(p).to_string();
            let dir = p.strip_suffix(&name).unwrap_or("").trim_end_matches('/').to_string();
            Completion { insert: format!("@{p}"), title: name, detail: dir }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slash_and_files() {
        let dir = std::env::temp_dir().join(format!("mau-complete-{}", std::process::id()));
        std::fs::create_dir_all(dir.join(".claude/commands")).unwrap();
        std::fs::create_dir_all(dir.join("src/ui")).unwrap();
        std::fs::write(dir.join(".claude/commands/ship.md"), "---\ndescription: Ship it\n---\nDo it").unwrap();
        std::fs::write(dir.join("src/ui/LoginView.swift"), "").unwrap();
        std::fs::write(dir.join("src/login.rs"), "").unwrap();
        let cwd = dir.to_str().unwrap();
        let s = slash("claude", cwd, "sh");
        assert_eq!(s[0].insert, "/ship");
        assert_eq!(s[0].detail, "Ship it");
        assert!(slash("claude", cwd, "comp").iter().any(|c| c.insert == "/compact"));
        assert!(slash("codex", cwd, "appr").iter().any(|c| c.insert == "/approvals"));
        assert!(slash("omp", cwd, "goa").iter().any(|c| c.insert == "/goal"));
        assert!(slash("omp", cwd, "eff").iter().any(|c| c.insert == "/effort"));
        assert!(!slash("omp", cwd, "cos").iter().any(|c| c.insert == "/cost"), "not Claude's commands");
        let f = files(cwd, "login");
        assert_eq!(f.iter().map(|c| c.insert.as_str()).collect::<Vec<_>>(), ["@src/login.rs", "@src/ui/LoginView.swift"]);
        assert_eq!(f[1].title, "LoginView.swift");
        assert_eq!(f[1].detail, "src/ui");
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn the_walk_does_not_follow_links() {
        let dir = std::env::temp_dir().join(format!("mau-walk-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("a/b")).unwrap();
        std::fs::write(dir.join("a/b/main.rs"), "").unwrap();
        // A link back up: followed, the walk would go round forever.
        std::os::unix::fs::symlink(&dir, dir.join("a/b/loop")).unwrap();
        std::os::unix::fs::symlink("/", dir.join("root")).unwrap();
        let mut files = walk(&dir);
        files.sort();
        assert_eq!(files, ["a/b/loop", "a/b/main.rs", "root"]);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn the_walk_stops_somewhere() {
        let dir = std::env::temp_dir().join(format!("mau-walk-wide-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for i in 0..(MAX_DIRS + 50) {
            std::fs::create_dir_all(dir.join(format!("d{i}"))).unwrap();
            std::fs::write(dir.join(format!("d{i}/f")), "").unwrap();
        }
        // The root and MAX_DIRS - 1 of its folders, a file in each.
        assert_eq!(walk(&dir).len(), MAX_DIRS - 1);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn one_listing_at_a_time() {
        let dir = std::env::temp_dir().join(format!("mau-list-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("x.txt"), "").unwrap();
        let cwd = dir.to_str().unwrap().to_string();
        let lists: Vec<Arc<Vec<String>>> = std::thread::scope(|s| {
            let runs: Vec<_> = (0..8).map(|_| s.spawn(|| project_files(&cwd))).collect();
            runs.into_iter().map(|r| r.join().unwrap()).collect()
        });
        // Everyone got the one list that was made.
        assert!(lists.iter().all(|l| Arc::ptr_eq(l, &lists[0])));
        assert_eq!(*lists[0], ["x.txt"]);
        std::fs::remove_dir_all(dir).ok();
    }
}
