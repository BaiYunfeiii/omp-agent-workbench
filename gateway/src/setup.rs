//! Produce a launch file from an explicit Windows OMP installation.
//! Never execute a shell wrapper or search the project for executables.
use serde_json::{Value, json};
use std::{
    env,
    error::Error,
    ffi::OsString,
    fs,
    io::Write,
    path::{Path, PathBuf},
};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

fn argument(path: &Path) -> Result<String> {
    Ok(path.to_str().ok_or("expected a Unicode path")?.to_owned())
}

fn omp_command(omp: &Path) -> Result<Vec<String>> {
    if !omp.is_absolute() || !omp.is_file() {
        return Err("choose an existing absolute OMP executable path".into());
    }
    if omp
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
    {
        return Ok(vec![argument(omp)?]);
    }
    if !omp
        .file_name()
        .is_some_and(|s| s.eq_ignore_ascii_case("omp.cmd"))
    {
        return Err("expected omp.exe or the standard npm omp.cmd".into());
    }
    let bin = omp.parent().ok_or("missing npm prefix")?;
    let modules = if bin.ends_with("node_modules/.bin") {
        bin.parent().unwrap().to_owned()
    } else {
        bin.join("node_modules")
    };
    let package = modules.join("@oh-my-pi/pi-coding-agent");
    let info: Value = serde_json::from_slice(&fs::read(package.join("package.json"))?)?;
    let entry = package.join("dist/cli.js");
    let shim = fs::read_to_string(omp)?.replace('\\', "/");
    if info["name"] != "@oh-my-pi/pi-coding-agent"
        || info["bin"]["omp"] != "dist/cli.js"
        || !entry.is_file()
        || !shim.contains("@oh-my-pi/pi-coding-agent/dist/cli.js")
        || !shim.contains("bun")
    {
        return Err("unsupported npm OMP installation".into());
    }
    // The npm installation may own its runtime privately, outside PATH.
    let path = env::var_os("PATH").unwrap_or_default();
    let runtime = [bin.join("bun.exe"), modules.join("bun/bin/bun.exe")]
        .into_iter()
        .chain(
            env::split_paths(&path)
                .filter(|dir| dir.is_absolute())
                .map(|dir| dir.join("bun.exe")),
        )
        .find(|file| file.is_file())
        .ok_or("cannot locate the runtime used by this npm OMP installation")?;
    Ok(vec![argument(&runtime)?, argument(&entry)?])
}

pub fn configure(args: &[OsString]) -> Result<()> {
    let [output, project, rest @ ..] = args else {
        return Err("configure <new-file> <project-directory> [<omp.exe|omp.cmd> [model]]".into());
    };
    let gateway = env::current_exe()?;
    let cwd = PathBuf::from(project);
    if !cwd.is_dir() || !cwd.is_absolute() {
        return Err("choose an existing absolute project directory".into());
    }
    let mut config = json!({"cwd": cwd, "activation": [gateway, "activate"]});
    if let Some(omp) = rest.first() {
        let mut command = omp_command(Path::new(omp))?;
        if let Some(model) = rest.get(1) {
            if rest.len() > 2 || model.is_empty() || model.to_string_lossy().starts_with('-') {
                return Err("expected one OMP model ID".into());
            }
            command.extend([
                "--model".into(),
                model.to_str().ok_or("invalid model ID")?.to_owned(),
            ]);
        }
        let extension = gateway.with_file_name("omp").join("workbench.ts");
        if !extension.is_file() {
            return Err("expected omp/workbench.ts beside the Gateway".into());
        }
        config["ompRouter"] = json!(command);
        let extension = argument(&extension)?;
        // Only the owner's board entry uses their normal OMP tools and approval policy.
        let mut board_worker = command.clone();
        board_worker.extend(["--extension".into(), extension.clone()]);
        config["boardWorker"] = json!(board_worker);
        config["boardInheritApproval"] = json!(true);
        command.extend([
            "--tools".into(),
            "ask,workbench_report".into(),
            "--extension".into(),
            extension,
        ]);
        config["worker"] = json!(command);
    }
    let bytes = serde_json::to_vec_pretty(&config)?;
    fs::File::create_new(output)?.write_all(&bytes)?;
    Ok(())
}
