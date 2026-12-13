//! Alone in its binary: it moves the process into a subfolder of the scratch
//! repository, which a test sharing the process would feel.
#![cfg(unix)]
mod support;
use support::Scratch;

#[test]
fn unenterable_from_subfolder() {
    use std::os::unix::fs::PermissionsExt;
    let scratch = Scratch::new("unenterable-cwd");
    scratch.write("src/top.rs", "one\n");
    scratch.write("secret/kept.rs", "one\n");
    scratch.commit_all("one");
    scratch.write("src/top.rs", "one\ntwo\n");
    let secret = scratch.root().join("secret");
    std::fs::set_permissions(&secret, std::fs::Permissions::from_mode(0o000)).expect("chmod");
    if std::fs::read_dir(&secret).is_ok() {
        eprintln!("unenterable_from_subfolder: skipped, a folder with no access is still readable");
        return;
    }
    std::env::set_current_dir(scratch.root().join("src")).expect("cd");
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    worktree.retry_untracked();
    let advanced = frame.advance();
    std::fs::set_permissions(&secret, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    advanced.expect("the folder left out is taken as under the current folder");
    let listed: Vec<&str> = frame.files().iter().map(|c| c.path.as_str()).collect();
    assert_eq!(listed, ["src/top.rs"]);
}
