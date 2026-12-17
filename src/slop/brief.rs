use crate::git::slop::BriefReply;

const SHOWN: usize = 6;

pub fn text(b: &BriefReply) -> String {
    let mut out =
        format!("Rebase the branch {} onto {} ({}).\n", b.branch, b.base.name, b.base.short);
    out.push_str(&conflict_part(b));
    out.push_str(&format!(
        "Rebase onto {}, resolve each clash, and run the tests. Do not push.\n",
        b.base.name
    ));
    out
}

fn conflict_part(b: &BriefReply) -> String {
    if b.conflicts.is_empty() {
        return "git reports no clash now.\n".to_string();
    }
    let files = b.conflicts.join(", ");
    let noun = if b.conflicts.len() == 1 { "a clash in" } else { "clashes in" };
    let mut out = format!("git reports {noun} {files}.\n");
    if b.commits.is_empty() {
        return out;
    }
    out.push_str(&format!("{} changed these files since your branch left it:\n", b.base.name));
    for c in b.commits.iter().take(SHOWN) {
        out.push_str(&format!("  {} {}\n", c.id, c.subject));
    }
    if b.commits.len() > SHOWN {
        out.push_str(&format!("  and {} more\n", b.commits.len() - SHOWN));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::slop::{BaseInfo, CommitLine};

    fn reply(conflicts: &[&str], commits: usize) -> BriefReply {
        BriefReply {
            id: 1,
            branch: "docs-slop".into(),
            base: BaseInfo { name: "main".into(), id: "5444296aa".into(), short: "5444296".into() },
            conflicts: conflicts.iter().map(|c| c.to_string()).collect(),
            commits: (0..commits)
                .map(|i| CommitLine {
                    id: format!("abc000{i}"),
                    subject: format!("change {i}"),
                    time: 0,
                })
                .collect(),
        }
    }

    #[test]
    fn the_brief_names_the_branch_the_base_and_the_files() {
        let t = text(&reply(&["README.md", "src/a.rs"], 2));
        assert!(t.starts_with("Rebase the branch docs-slop onto main (5444296).\n"));
        assert!(t.contains("git reports clashes in README.md, src/a.rs."));
        assert!(t.contains("  abc0000 change 0\n  abc0001 change 1\n"));
        assert!(t.ends_with("resolve each clash, and run the tests. Do not push.\n"));
    }

    #[test]
    fn one_file_and_no_clash_read_right() {
        assert!(text(&reply(&["a.rs"], 0)).contains("a clash in a.rs."));
        assert!(text(&reply(&[], 0)).contains("no clash now"));
    }

    #[test]
    fn a_long_list_of_commits_is_cut() {
        let t = text(&reply(&["a.rs"], 9));
        assert_eq!(t.matches("  abc000").count(), SHOWN);
        assert!(t.contains("and 3 more"));
    }
}
