use super::*;
#[test]
fn compare_release_versions() {
    assert!(version("v0.1.10") > version("v0.1.9"));
    assert!(version("v1.0.0") > version("v0.10.1"));
    for v in [
        "v0.0",
        "v1.0.0-rc1",
        "vv1.2.3",
        "v0.1.02",
        "v+1.2.3",
        "v1.2.3/../x",
        "local-preview-ff",
    ] {
        assert_eq!(version(v), None)
    }
}
#[test]
fn release_is_complete_and_only_exact_files_are_eligible() {
    let hash = "a".repeat(64);
    let name = "omp-agent-workbench-v0.1.10-windows-x64.zip";
    let checksum = format!("{hash}  {name}\n");
    let mut meta = serde_json::json!({"tag_name":"v0.1.10","draft":false,"prerelease":false,"id":1,"assets":[
     {"name":name,"state":"uploaded","size":88,"id":1,"digest":format!("sha256:{hash}")},
     {"name":format!("{name}.sha256"),"state":"uploaded","size":109,"id":2,"digest":format!("sha256:{}",sha(checksum.as_bytes()))}
    ]});
    let p = |v: &serde_json::Value| parse_release(v.to_string().as_bytes());
    let r = p(&meta).unwrap();
    assert!(r.ready() && r.newer("v0.1.9"));
    assert!(!r.newer("v0.1.10") && !r.newer("local-preview-ff"));
    assert!(validate_sidecar(&r, checksum.as_bytes()).is_ok());
    assert!(validate_sidecar(&r, b"corrupted").is_err());
    let mut s = State {
        auto: true,
        last: 10,
        release: Some(r.clone()),
        ..Default::default()
    };
    assert!(!s.due(86409) && s.due(86410));
    assert!(s.badge("v0.1.9"));
    s.skipped = "v0.1.10".into();
    assert!(!s.badge("v0.1.9") && s.available("v0.1.9").is_some());
    s.failure = Some("无法连接".into());
    assert!(!s.headline("v0.1.10").contains("已是最新"));
    meta["assets"][1]["state"] = "pending".into();
    assert!(!p(&meta).unwrap().ready());
    meta["prerelease"] = true.into();
    assert!(p(&meta).is_err());
    meta["prerelease"] = false.into();
    meta["draft"] = true.into();
    assert!(p(&meta).is_err());
}
#[test]
#[ignore = "Read-only public network check, never install or use a real profile"]
fn official_release() {
    let meta = network::get(true, format!("/repos/{REPO}/releases/latest"), 1024 * 1024).unwrap();
    let r = parse_release(&meta).unwrap();
    assert!(r.ready());
    println!("{} {} bytes", r.tag, r.bytes);
    validate_sidecar(&r, &asset(&r, true).unwrap()).unwrap();
    let package = asset(&r, false).unwrap();
    assert_eq!(sha(&package), r.hash);
    assert_eq!(package.len() as u64, r.bytes);
}

#[test]
fn changelog_is_bounded_inert_text() {
    let text = excerpt("### 新版\n**修复**\n[更多](https://example.org)\n隐藏\u{202e}控制\0符");
    assert_eq!(text, "新版\r\n修复\r\n隐藏控制符");
    assert!(excerpt(&"字".repeat(20000)).len() <= 1050);
    assert!(excerpt(&("字".repeat(500) + "\n").repeat(400)).len() < 4096);
}
