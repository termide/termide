//! termide's side of the agent's `fs/` requests and the directory of its
//! commands.

use super::*;

/// `fs/read_text_file` serves a range of a file without loading it whole
/// and refuses a whole read past its cap.
#[test]
fn read_text_file_pages_ranges_and_caps_whole_reads() {
    let dir = tempfile::tempdir().unwrap();
    let body: String = (1..=1000).map(|n| format!("l{n}\r\n")).collect();
    std::fs::write(dir.path().join("a.txt"), &body).unwrap();
    let range = |params: Value| read_text_file(dir.path(), &params).unwrap()["content"].clone();
    assert_eq!(
        range(json!({ "path": "a.txt", "line": 500, "limit": 3 })),
        "l500\nl501\nl502"
    );
    assert_eq!(
        range(json!({ "path": "a.txt", "line": 999 })),
        "l999\nl1000"
    );
    assert_eq!(range(json!({ "path": "a.txt", "limit": 1 })), "l1");
    assert_eq!(range(json!({ "path": "a.txt" })), body.as_str());

    let big = std::fs::File::create(dir.path().join("big.txt")).unwrap();
    big.set_len(READ_TEXT_MAX_BYTES as u64 + 1).unwrap();
    let error = read_text_file(dir.path(), &json!({ "path": "big.txt" })).unwrap_err();
    assert!(error.contains("in parts"), "{error}");
}

/// A request of the agent's with a string id is answered under that id,
/// not taken for a notification.
#[test]
fn a_request_with_a_string_id_is_answered() {
    let dir = tempfile::tempdir().unwrap();
    let Running { runtime, seen, .. } = FakeAgent::new(dir.path())
        .on("session/prompt", |peer, _| {
            peer.out.send(json!({ "jsonrpc": "2.0", "id": "req-1",
                "method": "x/unknown", "params": {} }));
            if peer
                .wait_for(|m| m["id"] == "req-1" && m.get("method").is_none())
                .is_none()
            {
                return Reply::Hangup;
            }
            Reply::Result(json!({ "stopReason": "end_turn" }))
        })
        .start();
    runtime.prompt(UserMessage::text("go")).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    let answer = loop {
        if let Some(answer) = seen_where(&seen, |m| m["id"] == "req-1").pop() {
            break answer;
        }
        assert!(Instant::now() < deadline, "the request was never answered");
        std::thread::sleep(Duration::from_millis(5));
    };
    assert_eq!(answer["error"]["code"], -32601);
}

/// `fs/write_text_file` replaces a file whole, through a symlink to its
/// target, keeping the target's permissions.
#[cfg(unix)]
#[test]
fn write_text_file_is_atomic_and_follows_symlinks() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let real = dir.path().join("tool.sh");
    std::fs::write(&real, "old").unwrap();
    std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o700)).unwrap();
    std::os::unix::fs::symlink("tool.sh", dir.path().join("link.sh")).unwrap();
    write_text_file(dir.path(), &json!({ "path": "link.sh", "content": "new" })).unwrap();
    assert_eq!(std::fs::read_to_string(&real).unwrap(), "new");
    assert!(std::fs::symlink_metadata(dir.path().join("link.sh"))
        .unwrap()
        .file_type()
        .is_symlink());
    let mode = std::fs::metadata(&real).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o700);
}

/// An `execute` call's command is judged where its raw input says it runs;
/// a directory it names that is not there leaves that unknown.
#[test]
fn a_command_is_judged_in_the_directory_its_call_names() {
    let project = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    std::fs::create_dir(project.path().join("sub")).unwrap();
    let cwd = project.path();
    let dir = |raw: Value| command_dir(cwd, SHELL_TOOL, &raw);
    assert_eq!(dir(json!({ "command": "ls" })), CommandDir::Cwd);
    assert_eq!(dir(json!({ "command": "ls", "cwd": "." })), CommandDir::Cwd);
    assert_eq!(
        dir(json!({ "command": "ls", "workdir": "sub" })),
        CommandDir::At(cwd.join("sub"))
    );
    assert_eq!(
        dir(json!({ "command": "ls", "directory": outside.path() })),
        CommandDir::At(dunce::canonicalize(outside.path()).unwrap())
    );
    for unknown in [json!("nope"), json!(""), json!(7)] {
        assert_eq!(
            dir(json!({ "command": "ls", "cwd": unknown })),
            CommandDir::Unknown
        );
    }
    assert_eq!(
        command_dir(cwd, "read", &json!({ "cwd": "nope" })),
        CommandDir::Cwd
    );
}
