mod api;
mod child_work;
#[cfg(windows)]
mod console;
mod deployment_events;
mod launch;
mod limits;
mod migrations;
mod projects;
mod resources;
mod store;
mod verification;
mod verification_store;
#[cfg(windows)]
mod windows_job;

use std::{env, error::Error, path::PathBuf, sync::Arc};

use api::App;
use launch::Launch;
use store::Store;

fn required(name: &str) -> Result<String, env::VarError> {
    env::var(name)
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let port = env::var("OMP_WORKBENCH_PORT")
        .unwrap_or_else(|_| "41741".into())
        .parse()?;
    let limit = env::var("OMP_WORKBENCH_LIMIT")
        .unwrap_or_else(|_| "1".into())
        .parse::<u32>()?;
    if limit == 0 {
        return Err("OMP_WORKBENCH_LIMIT must be positive".into());
    }
    let control = required("OMP_WORKBENCH_TOKEN")?;
    let source = required("OMP_WORKBENCH_SOURCE_TOKEN")?;
    if control.len() < 24
        || source.len() < 24
        || control == source
        || [&control, &source]
            .iter()
            .any(|token| !token.bytes().all(|b| b.is_ascii_graphic()))
    {
        return Err("set distinct local tokens of at least 24 printable ASCII characters".into());
    }
    let database = PathBuf::from(required("OMP_WORKBENCH_DB")?);
    let launch = env::var_os("OMP_WORKBENCH_LAUNCH")
        .map(|path| Launch::read(PathBuf::from(path)))
        .transpose()?;
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", port)).await?;
    let address = listener.local_addr()?;
    let app = Arc::new(App::new(
        Store::open(&database, limit)?,
        control,
        source,
        launch,
    ));
    if let Some(launch) = app.launch.clone().filter(Launch::dispatch_enabled) {
        tokio::spawn(launch::schedule(
            app.clone(),
            launch,
            format!("http://{address}"),
        ));
    }
    println!("OMP_WORKBENCH_URL=http://{address}");
    axum::serve(listener, api::routes(app))
        .with_graceful_shutdown(shutdown())
        .await?;
    Ok(())
}

async fn shutdown() {
    if let Err(error) = tokio::signal::ctrl_c().await {
        eprintln!("Gateway could not listen for console shutdown: {error}");
        std::future::pending::<()>().await;
    }
}
