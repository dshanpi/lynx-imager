use super::*;

#[test]
fn serial_view_resets_foreign_cursors_and_keeps_exact_bytes() {
    let mut log = Stream::new();
    log.receive(&[0, 255]);
    let ui = log
        .replay("COM7", Some("another-session"), Some(777))
        .unwrap();
    let value = serde_json::to_value(&ui).unwrap();
    assert_eq!(value["port"], "COM7");
    assert_eq!(value["frames"], json!([{"source":"rx","data":[0,255]}]));
    assert_eq!(value["nextCursor"], 1);
    assert_eq!(value["hasMore"], false);
    log.receive(b"after");
    let next = log
        .replay("COM7", Some(&ui.session_id), Some(ui.next_cursor))
        .unwrap();
    assert_eq!(next.frames.len(), 1);
    assert_eq!(next.frames[0].data, b"after");
    assert_eq!(ui.frames.len(), 1);
}

#[test]
fn serial_shared_replay_is_independent_and_excludes_private_bytes() {
    let mut stream = Stream::new();
    let user = stream.id.clone();
    let token = CancellationToken::new();
    let mut writer = Vec::new();
    stream.receive(b"before");
    assert!(stream.agent_read(&user, None).is_err());
    stream.set_share(Access::Read, token.clone());
    let id = stream.grant().unwrap().id.clone();
    assert_ne!(id, user);
    assert!(stream.agent_read(&id, Some(0)).is_err());
    assert!(stream
        .transmit(&mut writer, &id, Some(&token), "unauthorized")
        .is_err());
    assert!(writer.is_empty());
    stream.receive(b"board ");
    stream
        .transmit(&mut writer, &user, None, "private\r")
        .unwrap();
    stream.receive(b"ready");
    let a = stream.agent_read(&id, None).unwrap();
    assert_eq!(a["text"], "board ready");
    assert_eq!(stream.agent_read(&id, None).unwrap(), a);
    let (ui, end, lost) = stream.page(0, 4096).unwrap();
    assert!(!lost);
    assert_eq!(ui.len(), 4);
    assert_eq!(ui[0].data, b"before");
    assert_eq!(ui[2].data, b"private\r");
    assert_eq!(a["nextCursor"], end);
    stream.receive(b"!");
    assert_eq!(stream.agent_read(&id, Some(end)).unwrap()["text"], "!");
    assert_eq!(
        stream.agent_read(&id, None).unwrap()["text"],
        "board ready!"
    );
}

#[test]
fn serial_write_requires_exact_live_grant_and_has_no_implicit_newline() {
    let mut stream = Stream::new();
    let mut other = Stream::new();
    let service = CancellationToken::new();
    let token = service.child_token();
    let mut writer = Vec::new();
    stream.set_share(Access::ReadWrite, service.child_token());
    other.set_share(Access::ReadWrite, service.child_token());
    let id = stream.grant().unwrap().id.clone();
    assert!(other.transmit(&mut writer, &id, Some(&token), "x").is_err());
    assert!(stream
        .transmit(&mut writer, &stream.id.clone(), Some(&token), "x")
        .is_err());
    assert!(stream.transmit(&mut writer, &id, Some(&token), "").is_err());
    assert!(stream
        .transmit(&mut writer, &id, Some(&token), &"a".repeat(MAX_SEND + 1))
        .is_err());
    stream
        .transmit(&mut writer, &id, Some(&token), "hello\r")
        .unwrap();
    assert_eq!(writer, b"hello\r");
    let (ui, _, _) = stream.page(0, 1024).unwrap();
    assert!(ui[0].source == Source::Agent);
    assert_eq!(ui[0].data, writer);
    token.cancel();
    assert!(stream
        .transmit(&mut writer, &id, Some(&token), "x")
        .is_err());
    service.cancel();
    assert!(stream.grant().is_none());
    assert!(stream.agent_read(&id, None).is_err());
    assert!(stream
        .transmit(&mut writer, &id, Some(&CancellationToken::new()), "x")
        .is_err());
    assert_eq!(writer, b"hello\r");
}

#[test]
fn serial_revoke_and_reconnect_invalidate_the_old_session() {
    let mut stream = Stream::new();
    let token = CancellationToken::new();
    let mut writer = Vec::new();
    stream.set_share(Access::ReadWrite, token.clone());
    let old = stream.grant().unwrap().id.clone();
    stream.receive(b"old");
    stream.set_share(Access::Off, token.clone());
    assert!(stream.agent_read(&old, None).is_err());
    assert!(stream
        .transmit(&mut writer, &old, Some(&token), "x")
        .is_err());
    stream.set_share(Access::Read, token.clone());
    let new = stream.grant().unwrap().id.clone();
    assert_ne!(new, old);
    assert!(stream.agent_read(&old, None).is_err());
    assert_eq!(stream.agent_read(&new, None).unwrap()["text"], "");
    let mut reopened = Stream::new();
    reopened.set_share(Access::ReadWrite, token.clone());
    assert!(reopened.agent_read(&new, None).is_err());
    assert!(reopened
        .transmit(&mut writer, &stream.id, None, "x")
        .is_err());
    assert!(writer.is_empty());
}

#[test]
fn serial_ring_overflow_and_binary_paging_are_explicit() {
    let mut stream = Stream::new();
    stream.set_share(Access::Read, CancellationToken::new());
    let id = stream.grant().unwrap().id.clone();
    let mut sent = vec![];
    for n in 0..530 {
        let data = vec![n as u8; 4096];
        stream.receive(&data);
        sent.extend(data);
    }
    assert_eq!(stream.size, MAX_LOG);
    let mut received = vec![];
    let mut cursor = None;
    loop {
        let v = stream.agent_read(&id, cursor).unwrap();
        assert_eq!(v["lost"], cursor.is_none());
        received.extend(STANDARD.decode(v["dataBase64"].as_str().unwrap()).unwrap());
        cursor = v["nextCursor"].as_u64();
        if v["hasMore"] == false {
            break;
        }
    }
    assert_eq!(received, sent[sent.len() - MAX_LOG..]);
    assert!(stream.agent_read(&id, Some(u64::MAX)).is_err());
}

#[test]
fn serial_actions_use_typed_fields_and_agent_cannot_grant() {
    let req =
        json!({"kind":"share","port":"COM9","sessionId":"id","access":"readWrite","lan":false});
    assert!(matches!(
        serde_json::from_value::<Action>(req.clone()).unwrap(),
        Action::Share {
            access: Access::ReadWrite,
            ..
        }
    ));
    assert!(serde_json::from_value::<AgentRead>(req.clone()).is_err());
    assert!(serde_json::from_value::<AgentWrite>(req).is_err());
    assert!(serde_json::from_value::<AgentWrite>(json!({"port":"COM9","text":"x"})).is_err());
    assert!(serde_json::from_value::<AgentRead>(json!({"port":"COM9","sessionId":"x"})).is_ok());
}
