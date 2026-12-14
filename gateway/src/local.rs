//! Default Windows account setup. No credentials are copied from a process
//! into user settings. Explicit pairs never touch the registry.
use std::{env, error::Error, path::PathBuf};

type Result<T> = std::result::Result<T, Box<dyn Error>>;
const CONTROL: &str = "OMP_WORKBENCH_TOKEN";
const SOURCE: &str = "OMP_WORKBENCH_SOURCE_TOKEN";

fn value(name: &str) -> Result<Option<String>> {
    match env::var(name) {
        Ok(value) => Ok(Some(value)),
        Err(env::VarError::NotPresent) => Ok(None),
        Err(_) => Err(format!("{name} is not valid Unicode").into()),
    }
}

pub fn required(name: &str) -> Result<String> {
    value(name)?.ok_or_else(|| format!("Missing environment variable: {name}").into())
}

pub fn database() -> Result<PathBuf> {
    match env::var_os("OMP_WORKBENCH_DB") {
        Some(path) if path.is_empty() => Err("OMP_WORKBENCH_DB cannot be empty".into()),
        Some(path) => Ok(path.into()),
        #[cfg(windows)]
        None => default_database()
            .ok_or_else(|| "Set LOCALAPPDATA or OMP_WORKBENCH_DB to an absolute path".into()),
        #[cfg(not(windows))]
        None => Err("Missing environment variable: OMP_WORKBENCH_DB".into()),
    }
}

#[cfg(windows)]
fn default_database() -> Option<PathBuf> {
    env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .map(|path| path.join("OMP-Agent-Workbench").join("workbench.sqlite"))
}

fn validate(name: &str, token: &str) -> Result<()> {
    if token.len() < 24 || !token.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(format!(
            "{name} must contain at least 24 printable ASCII characters without spaces"
        )
        .into());
    }
    Ok(())
}

fn pair(control: String, source: String) -> Result<(String, String)> {
    validate(CONTROL, &control)?;
    validate(SOURCE, &source)?;
    if control == source {
        return Err("OMP_WORKBENCH_TOKEN and OMP_WORKBENCH_SOURCE_TOKEN must be different".into());
    }
    Ok((control, source))
}

pub fn credentials(port: u16, db: &std::path::Path) -> Result<(String, String)> {
    let control = value(CONTROL)?;
    let source = value(SOURCE)?;
    if let (Some(a), Some(b)) = (&control, &source) {
        return pair(a.clone(), b.clone());
    }
    #[cfg(windows)]
    if port == 41741
        && default_database().as_deref() == Some(db)
        && env::var_os("OMP_WORKBENCH_RUN").is_none()
    {
        return windows::load(control, source);
    }
    #[cfg(not(windows))]
    let _ = (port, db);
    let missing = if control.is_none() { CONTROL } else { SOURCE };
    Err(format!("Missing {missing}. Set both {CONTROL} and {SOURCE} for a custom Gateway.").into())
}

#[cfg(windows)]
mod windows {
    use super::*;
    use std::{io, ptr};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        HWND_BROADCAST, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_SETTINGCHANGE,
    };
    use winreg::{
        RegKey,
        enums::{HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE},
    };

    fn read(key: &RegKey, name: &str) -> Result<Option<String>> {
        match key.get_value(name) {
            Ok(value) => Ok(Some(value)),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(err) => Err(format!("Cannot read user environment variable {name}: {err}").into()),
        }
    }

    fn resolve(
        control: Option<String>,
        source: Option<String>,
        mut read_user: impl FnMut(&str) -> Result<Option<String>>,
        mut save: impl FnMut(&str, &str) -> Result<()>,
    ) -> Result<(String, String)> {
        let mut resolve_one = |name, supplied| match supplied {
            Some(value) => Ok(Some(value)),
            None => read_user(name),
        };
        let a = resolve_one(CONTROL, control)?;
        let b = resolve_one(SOURCE, source)?;
        let generate = || uuid::Uuid::new_v4().simple().to_string();
        let (save_a, save_b) = (a.is_none(), b.is_none());
        let tokens = pair(a.unwrap_or_else(generate), b.unwrap_or_else(generate))?;
        if save_a {
            save(CONTROL, &tokens.0)?;
        }
        if save_b {
            save(SOURCE, &tokens.1)?;
        }
        Ok(tokens)
    }

    pub(super) fn load(
        control: Option<String>,
        source: Option<String>,
    ) -> Result<(String, String)> {
        // The caller holds the default loopback port for the entire initialization.
        let user = RegKey::predef(HKEY_CURRENT_USER);
        let key = user
            .open_subkey_with_flags("Environment", KEY_QUERY_VALUE)
            .map_err(|err| format!("Cannot open HKCU\\Environment: {err}"))?;
        let mut changed = false;
        let result = resolve(
            control,
            source,
            |name| read(&key, name),
            |name, value| {
                let writable = user
                    .open_subkey_with_flags("Environment", KEY_SET_VALUE)
                    .map_err(|err| format!("Cannot open HKCU\\Environment for writing: {err}"))?;
                writable.set_value(name, &value).map_err(|err| {
                    format!("Cannot save user environment variable {name}: {err}")
                })?;
                changed = true;
                Ok(())
            },
        );
        if changed {
            // Explorer can refresh its environment. Existing shells keep their own copy.
            let topic = windows_sys::w!("Environment");
            unsafe {
                SendMessageTimeoutW(
                    HWND_BROADCAST,
                    WM_SETTINGCHANGE,
                    0,
                    topic as isize,
                    SMTO_ABORTIFHUNG,
                    500,
                    ptr::null_mut(),
                );
            }
            eprintln!("Saved missing Gateway credentials in the Windows user environment.");
        }
        result
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::collections::HashMap;

        #[test]
        fn create_reuse_and_repair_without_overwriting() {
            let mut saved = HashMap::new();
            let first = resolve(
                None,
                None,
                |_| Ok(None),
                |name, v| {
                    saved.insert(name.to_owned(), v.to_owned());
                    Ok(())
                },
            )
            .unwrap();
            assert_ne!(first.0, first.1);
            assert_eq!(saved.len(), 2);
            let reused = resolve(
                None,
                None,
                |name| Ok(saved.get(name).cloned()),
                |_, _| panic!(),
            )
            .unwrap();
            assert_eq!(first, reused);
            saved.remove(CONTROL);
            let repaired = resolve(
                None,
                None,
                |name| Ok(saved.get(name).cloned()),
                |name, _| {
                    assert_eq!(name, CONTROL);
                    Ok(())
                },
            )
            .unwrap();
            assert_ne!(first.0, repaired.0);
            assert_eq!(first.1, repaired.1);
        }

        #[test]
        fn process_override_is_never_persisted() {
            let override_token = "process-only".repeat(3);
            let tokens = resolve(
                Some(override_token.clone()),
                None,
                |name| {
                    assert_eq!(name, SOURCE);
                    Ok(None)
                },
                |name, _| {
                    assert_eq!(name, SOURCE);
                    Ok(())
                },
            )
            .unwrap();
            assert_eq!(tokens.0, override_token);
        }

        #[test]
        fn invalid_and_inaccessible_values_are_not_replaced() {
            for value in ["", "short", "spaces are not valid in this token"] {
                assert!(resolve(None, Some(value.into()), |_| Ok(None), |_, _| panic!()).is_err());
            }
            assert!(resolve(None, None, |_| Ok(Some("same".repeat(8))), |_, _| panic!()).is_err());
            assert!(resolve(None, None, |_| Err("access denied".into()), |_, _| panic!()).is_err());
            assert!(resolve(None, None, |_| Ok(None), |_, _| Err("read only".into())).is_err());
        }
    }
}
