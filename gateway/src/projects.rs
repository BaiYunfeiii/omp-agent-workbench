use std::{
    collections::{BTreeMap, HashSet},
    fs, io,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::resources::Resource;

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProjectConfig {
    cwd: PathBuf,
    development_worker: Vec<String>,
    verifier: Option<Vec<String>>,
    integration_claim: Option<String>,
    environment_claim: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct ProjectEffects {
    pub worktree: Resource,
    pub integration: Option<Resource>,
    pub environment: Option<Resource>,
}

#[derive(Clone, Debug)]
pub struct Project {
    pub id: String,
    pub pin: String,
    pub cwd: PathBuf,
    pub development_worker: Vec<String>,
    pub verifier: Option<Vec<String>>,
    pub effects: ProjectEffects,
}

#[derive(Clone, Debug, Default)]
pub struct Projects {
    profiles: BTreeMap<String, Project>,
}

impl Projects {
    pub fn compile(config: BTreeMap<String, ProjectConfig>) -> io::Result<Self> {
        let mut roots = HashSet::new();
        let mut profiles = BTreeMap::new();
        for (id, config) in config {
            if id.is_empty()
                || id.len() > 256
                || !id
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"-_.:".contains(&byte))
            {
                return Err(invalid("invalid project launch profile ID"));
            }
            let project = compile_project(id.clone(), config)?;
            if !roots.insert(project.cwd.clone()) {
                return Err(invalid(
                    "project launch profiles must use distinct canonical roots",
                ));
            }
            profiles.insert(id, project);
        }
        Ok(Self { profiles })
    }

    pub fn find(&self, id: &str) -> Option<&Project> {
        self.profiles.get(id)
    }

    /// Resolve a trusted owner's actual cwd by component boundaries. If a nested
    /// root is explicitly configured, it takes precedence over its parent.
    pub fn for_cwd(&self, path: &Path) -> io::Result<Option<&Project>> {
        let path = canonical_directory(path)?;
        Ok(self
            .profiles
            .values()
            .filter(|project| path.starts_with(&project.cwd))
            .max_by_key(|project| project.cwd.components().count()))
    }
}

fn compile_project(id: String, config: ProjectConfig) -> io::Result<Project> {
    let cwd = canonical_directory(&config.cwd)?;
    validate_command(&config.development_worker)?;
    if let Some(args) = &config.verifier {
        validate_command(args)?;
    }
    let effects = ProjectEffects {
        worktree: Resource::worktree(&cwd)?,
        integration: config
            .integration_claim
            .as_deref()
            .map(Resource::integration)
            .transpose()?,
        environment: config
            .environment_claim
            .as_deref()
            .map(Resource::environment)
            .transpose()?,
    };
    // Hash the configured launch identity. File contents and toolchain versions
    // remain evidence checked by the implementation and verification stages.
    let material =
        serde_json::to_vec(&(&cwd, &config.development_worker, &config.verifier, &effects))
            .map_err(io::Error::other)?;
    let pin = format!("sha256-v1:{:x}", Sha256::digest(material));
    Ok(Project {
        id,
        pin,
        cwd,
        development_worker: config.development_worker,
        verifier: config.verifier,
        effects,
    })
}

fn canonical_directory(path: &Path) -> io::Result<PathBuf> {
    if !path.is_absolute() {
        return Err(invalid("project cwd must be an absolute directory"));
    }
    let path = fs::canonicalize(path)?;
    if !fs::metadata(&path)?.is_dir() {
        return Err(invalid("project cwd must be an existing directory"));
    }
    Ok(path)
}

/// Operator profiles and default launches share the same command boundary.
pub fn validate_command(args: &[String]) -> io::Result<()> {
    let executable = args
        .first()
        .ok_or_else(|| invalid("launch command is empty"))?;
    let executable = Path::new(executable);
    if !executable.is_absolute()
        || !executable.is_file()
        || args.iter().any(|arg| arg.contains('\0'))
    {
        return Err(invalid("launch executables must be absolute file paths"));
    }
    #[cfg(windows)]
    if !executable
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
    {
        return Err(invalid(
            "launch commands must use executable files, without shell wrappers",
        ));
    }
    Ok(())
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile(cwd: &Path) -> ProjectConfig {
        ProjectConfig {
            cwd: cwd.to_owned(),
            development_worker: vec![
                std::env::current_exe()
                    .unwrap()
                    .into_os_string()
                    .into_string()
                    .unwrap(),
            ],
            verifier: None,
            integration_claim: None,
            environment_claim: None,
        }
    }

    #[test]
    fn aliases_share_pin_and_longest_root_wins() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let src = root.join("src");
        let profiles = Projects::compile(BTreeMap::from([
            ("outer".into(), profile(root)),
            ("inner".into(), profile(&src)),
        ]))
        .unwrap();
        let by_alias = profiles
            .for_cwd(&src.join("..").join("src"))
            .unwrap()
            .unwrap();
        let by_id = profiles.find("inner").unwrap();
        assert_eq!(by_alias.id, "inner");
        assert_eq!(by_alias.pin, by_id.pin);
        let duplicate = Projects::compile(BTreeMap::from([
            ("outer".into(), profile(root)),
            ("alias".into(), profile(&src.join(".."))),
        ]));
        assert!(duplicate.is_err());
        assert!(profiles.for_cwd(Path::new("relative")).is_err());
    }

    #[test]
    fn pin_changes_with_command_or_exact_effect_scope() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let original = profile(root);
        let first = compile_project("wallet".into(), original.clone()).unwrap();
        let mut commands = original.clone();
        commands.development_worker.push("--change".into());
        let changed = compile_project("wallet".into(), commands).unwrap();
        assert_ne!(first.pin, changed.pin);
        let mut effects = original;
        effects.environment_claim = Some("wallet:shared-test".into());
        let changed = compile_project("wallet".into(), effects).unwrap();
        assert_ne!(first.pin, changed.pin);
        assert!(changed.effects.environment.is_some());
        assert_eq!(first.pin.len(), "sha256-v1:".len() + 64);
    }

    #[test]
    fn commands_are_absolute_existing_and_have_no_embedded_nulls() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let config = profile(root);
        assert!(validate_command(&config.development_worker).is_ok());
        assert!(validate_command(&["relative.exe".into()]).is_err());
        assert!(validate_command(&["".into()]).is_err());
        let mut bad = config;
        bad.development_worker.push("argument\0suffix".into());
        assert!(compile_project("wallet".into(), bad).is_err());
    }
}
