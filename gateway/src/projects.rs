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
    #[serde(default)]
    child_profiles: Vec<String>,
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
    canonical_cwd: PathBuf,
    pub development_worker: Vec<String>,
    pub verifier: Option<Vec<String>>,
    pub effects: ProjectEffects,
    pub child_profiles: Vec<String>,
}

impl Project {
    pub fn check_cwd(&self) -> io::Result<()> {
        if canonical_directory(&self.cwd)? == self.canonical_cwd {
            Ok(())
        } else {
            Err(invalid("configured project directory changed after it was pinned"))
        }
    }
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
            if !roots.insert(project.canonical_cwd.clone()) {
                return Err(invalid(
                    "project launch profiles must use distinct canonical roots",
                ));
            }
            profiles.insert(id, project);
        }
        let base_pins: BTreeMap<_, _> = profiles
            .iter()
            .map(|(id, project)| (id.clone(), project.pin.clone()))
            .collect();
        for project in profiles.values_mut() {
            if project.child_profiles.is_empty() {
                continue;
            }
            project.child_profiles.sort_unstable();
            project.child_profiles.dedup();
            // Only directly allowed worktrees can be delegated to. Resolve
            // their base pins here so replacing a target invalidates old grants.
            let allowed = project
                .child_profiles
                .iter()
                .map(|id| {
                    let base = base_pins.get(id).ok_or_else(|| {
                        invalid("childProfiles must name configured project profiles")
                    })?;
                    Ok((id, base))
                })
                .collect::<io::Result<Vec<_>>>()?;
            project.pin = pin((&project.pin, allowed))?;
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
            .filter(|project| path.starts_with(&project.canonical_cwd))
            .max_by_key(|project| project.canonical_cwd.components().count()))
    }
}

fn compile_project(id: String, config: ProjectConfig) -> io::Result<Project> {
    let canonical_cwd = canonical_directory(&config.cwd)?;
    let cwd = native_cwd(&config.cwd, &canonical_cwd);
    validate_command(&config.development_worker)?;
    if let Some(args) = &config.verifier {
        validate_command(args)?;
    }
    let effects = ProjectEffects {
        worktree: Resource::worktree(&canonical_cwd)?,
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
    let pin = pin((&canonical_cwd, &config.development_worker, &config.verifier, &effects))?;
    Ok(Project {
        id,
        pin,
        cwd,
        canonical_cwd,
        development_worker: config.development_worker,
        verifier: config.verifier,
        effects,
        child_profiles: config.child_profiles,
    })
}

fn pin(material: impl Serialize) -> io::Result<String> {
    let bytes = serde_json::to_vec(&material).map_err(io::Error::other)?;
    Ok(format!("sha256-v1:{:x}", Sha256::digest(bytes)))
}

fn native_cwd(configured: &Path, canonical: &Path) -> PathBuf {
    #[cfg(windows)]
    {
        // OMP hashes path.resolve(cwd) for the default Mnemopi bank.
        // Preserve spelling only for the same direct Windows directory.
        fn normalize(path: &Path) -> String {
            let raw = path.to_string_lossy().replace('/', "\\");
            raw.strip_prefix(r"\\?\").unwrap_or(&raw).to_owned()
        }
        if normalize(configured).eq_ignore_ascii_case(&normalize(canonical)) {
            return configured.to_owned();
        }
    }
    let _ = configured;
    canonical.to_owned()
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
            child_profiles: Vec::new(),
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
    fn only_direct_child_targets_are_pinned_with_parent_grants() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let child = profile(&root.join("src"));
        let mut parent = profile(root);
        parent.child_profiles = vec!["child".to_owned()];
        let before = Projects::compile(BTreeMap::from([
            ("parent".into(), parent.clone()),
            ("child".into(), child.clone()),
        ]))
        .unwrap();
        assert_eq!(
            before.find("child").unwrap().pin,
            compile_project("child".into(), child.clone()).unwrap().pin,
        );
        let mut retargeted = child;
        retargeted
            .development_worker
            .push("--changed-fixture".into());
        let after = Projects::compile(BTreeMap::from([
            ("parent".into(), parent),
            ("child".into(), retargeted),
        ]))
        .unwrap();
        assert_ne!(
            before.find("parent").unwrap().pin,
            after.find("parent").unwrap().pin
        );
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
