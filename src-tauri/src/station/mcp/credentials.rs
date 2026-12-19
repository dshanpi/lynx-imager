use keyring::{Entry, Error};

// Neither the app version, install directory nor listener port is part of the
// credential identity. Test harnesses must never touch the desktop keyring.
const SERVICE: &str = "com.dshanpi.lynx.mcp";
const ACCOUNT: &str = "station-bearer";
const UNAVAILABLE: &str = "无法访问系统凭据库，请解锁后重试。";

fn generate() -> String {
    hex::encode(rand::random::<[u8; 32]>())
}

fn stored(entry: &Entry, reset: bool) -> Result<String, String> {
    if !reset {
        match entry.get_password() {
            Ok(value) if value.len() == 64 && value.bytes().all(|b| b.is_ascii_hexdigit()) => {
                return Ok(value)
            }
            Ok(_) | Err(Error::BadEncoding(_)) => {
                return Err("已保存的 MCP 令牌无效，请在「Agent 接入」中重置令牌。".into())
            }
            Err(Error::NoEntry) => {}
            Err(_) => return Err(UNAVAILABLE.into()),
        }
    }
    let token = generate();
    entry.set_password(&token).map_err(|_| UNAVAILABLE)?;
    Ok(token)
}

pub(super) async fn load(reset: bool) -> Result<String, String> {
    if cfg!(all(windows, feature = "a1-ui-test")) || crate::isolated_test_instance() {
        return if reset {
            Err("隔离测试实例不能重置正式版令牌".into())
        } else {
            Ok(generate())
        };
    }
    tauri::async_runtime::spawn_blocking(move || {
        let entry =
            Entry::new(&crate::keyring_service(SERVICE), ACCOUNT).map_err(|_| UNAVAILABLE)?;
        stored(&entry, reset)
    })
    .await
    .map_err(|_| UNAVAILABLE)?
}

#[cfg(test)]
mod tests {
    use super::*;
    use keyring::mock::MockCredential;

    fn mock() -> Entry {
        Entry::new_with_credential(Box::new(MockCredential::default()))
    }

    #[test]
    fn reuse_until_reset_and_never_replace_a_locked_or_invalid_entry() {
        let entry = mock();
        let first = stored(&entry, false).unwrap();
        assert!(first.len() == 64 && stored(&entry, false).unwrap() == first);
        let credential = entry
            .get_credential()
            .downcast_ref::<MockCredential>()
            .unwrap();
        for reset in [false, true] {
            credential.set_error(Error::Invalid("mock".into(), "locked".into()));
            assert!(stored(&entry, reset).is_err());
            assert!(stored(&entry, false).unwrap() == first);
        }
        entry.set_password("invalid").unwrap();
        assert!(stored(&entry, false).is_err());
        assert!(entry.get_password().unwrap() == "invalid");
        let next = stored(&entry, true).unwrap();
        assert!(next != first && stored(&entry, false).unwrap() == next);
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "creates and removes a separate, random Windows test credential"]
    fn windows_credential_survives_reopening_and_reset() {
        let account = format!("offline-test-{:032x}", rand::random::<u128>());
        let open = || Entry::new("com.dshanpi.lynx.mcp.test", &account).unwrap();
        let entry = open();
        assert!(matches!(entry.get_password(), Err(Error::NoEntry)));
        struct Cleanup(Entry);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = self.0.delete_credential();
            }
        }
        let cleanup = Cleanup(entry);
        let first = stored(&cleanup.0, false).unwrap();
        assert!(stored(&open(), false).unwrap() == first);
        let next = stored(&open(), true).unwrap();
        assert!(first != next && stored(&open(), false).unwrap() == next);
        drop(cleanup);
        assert!(matches!(open().get_password(), Err(Error::NoEntry)));
    }
}
