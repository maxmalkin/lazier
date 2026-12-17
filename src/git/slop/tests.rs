use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

pub struct Fix {
    pub parent: PathBuf,
    pub main: PathBuf,
}

impl Drop for Fix {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.parent);
    }
}

pub fn git_in(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git").arg("-C").arg(dir).args(args).output().expect("run git");
    assert!(out.status.success(), "git {args:?} failed: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

pub fn write_in(dir: &Path, name: &str, text: &str) {
    let path = dir.join(name);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

pub fn commit_in(dir: &Path, name: &str, text: &str) {
    write_in(dir, name, text);
    git_in(dir, &["add", name]);
    git_in(dir, &["commit", "--quiet", "-m", &format!("edit {name}")]);
}

impl Fix {
    pub fn new() -> Fix {
        static COUNT: AtomicUsize = AtomicUsize::new(0);
        let n = COUNT.fetch_add(1, Ordering::Relaxed);
        let raw = std::env::temp_dir().join(format!("lazier-slop-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&raw);
        std::fs::create_dir_all(&raw).unwrap();
        let parent = crate::git::canonical(&raw).unwrap();
        let main = parent.join("repo");
        std::fs::create_dir_all(&main).unwrap();
        let fix = Fix { parent, main };
        fix.git(&["init", "--quiet", "-b", "main"]);
        for (k, v) in [
            ("user.name", "Lazier Test"),
            ("user.email", "test@example.com"),
            ("commit.gpgsign", "false"),
            ("tag.gpgsign", "false"),
        ] {
            fix.git(&["config", k, v]);
        }
        commit_in(&fix.main, "start.txt", "first\n");
        fix
    }

    pub fn git(&self, args: &[&str]) -> String {
        git_in(&self.main, args)
    }

    pub fn write(&self, name: &str, text: &str) {
        write_in(&self.main, name, text);
    }

    pub fn commit(&self, name: &str, text: &str) {
        commit_in(&self.main, name, text);
    }

    pub fn tree(&self, name: &str) -> PathBuf {
        let path = self.parent.join(format!("repo-{name}"));
        self.git(&["worktree", "add", "--quiet", "-b", name, path.to_str().unwrap(), "main"]);
        crate::git::canonical(&path).unwrap()
    }

    pub fn nested(&self, name: &str) -> PathBuf {
        let path = self.main.join(".claude").join("worktrees").join(name);
        self.git(&["worktree", "add", "--quiet", "-b", name, path.to_str().unwrap(), "main"]);
        crate::git::canonical(&path).unwrap()
    }

    pub fn age(&self) {
        let common = self.main.join(".git");
        let mut dirs = vec![common.clone()];
        let linked = std::fs::read_dir(common.join("worktrees"));
        dirs.extend(linked.into_iter().flatten().flatten().map(|e| e.path()));
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(300);
        for dir in dirs {
            for file in [dir.join("index"), dir.join("logs").join("HEAD")] {
                let open = std::fs::OpenOptions::new().write(true).open(&file);
                if let Ok(f) = open {
                    f.set_modified(old).unwrap();
                }
            }
        }
    }

    pub fn open(&self) -> gix::Repository {
        gix::open(&self.main).unwrap()
    }
}
