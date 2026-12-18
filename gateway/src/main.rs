mod api;
mod child_work;
#[cfg(windows)]
mod console;
mod deployment_events;
mod deployment_review;
mod diagnostics;
#[cfg(windows)]
mod foreground;
mod launch;
mod limits;
mod local;
mod loopback;
#[path = "../../shared/media.rs"]
mod media;
mod migrations;
mod picker;
mod projects;
mod reminders;
mod resources;
mod setup;
mod store;
#[cfg(windows)]
mod supervisor;
#[cfg(windows)]
mod terminal;
mod verification;
mod verification_store;
#[cfg(windows)]
mod windows_job;
#[cfg(windows)]
mod windows_notifications;

use std::{env, error::Error, path::PathBuf, sync::Arc};

use api::App;
use launch::Launch;
use store::Store;

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let guarded_boot = env::args_os()
        .nth(1)
        .is_some_and(|cmd| cmd == "--tray-upgrade");
    let supervised = match env::args_os().skip(1).collect::<Vec<_>>().as_slice() {
        [] => false,
        #[cfg(windows)]
        [command] if command == "--tray-child" || command == "--tray-upgrade" => true,
        #[cfg(windows)]
        [cmd, copy] if cmd == "--validate-upgrade" => {
            // Test the new migrations on a disposable, consistent copy only.
            let path = PathBuf::from(copy);
            if !path.is_absolute()
                || path
                    .file_name()
                    .is_none_or(|n| n != "migration-probe.sqlite")
            {
                return Err("invalid upgrade probe".into());
            }
            if let Some(config) = env::var_os("OMP_WORKBENCH_LAUNCH") {
                Launch::read(config.into())?;
            }
            let _probe = Store::open(&path, 1, false)?;
            drop(_probe);
            let db = rusqlite::Connection::open_with_flags(
                path,
                rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
            )?;
            if store::upgrade_blocker(&db)? != "ready"
                || db.query_row("PRAGMA quick_check", [], |r| r.get::<_, String>(0))? != "ok"
            {
                return Err("database not ready for upgrade".into());
            }
            let version: i64 = db.query_row(
                "SELECT max(version) FROM refinery_schema_history",
                [],
                |r| r.get(0),
            )?;
            println!("verified {version}");
            return Ok(());
        }
        #[cfg(windows)]
        [command, label] if command == "terminal-view" => return Ok(terminal::viewer(label)?),
        #[cfg(windows)]
        [command, path, hash] if command == "--check-launch" => {
            let launch = Launch::read(PathBuf::from(path))?;
            if hash.to_str() != Some(launch.config_key.as_str()) {
                return Err("launch configuration changed".into());
            }
            return Ok(());
        }
        [command, args @ ..] if command == "configure" => return setup::configure(args),
        [command] if command == "listener" => return loopback::listen().await,
        [command] if command == "activate" => return Ok(loopback::activate().await),
        #[cfg(windows)]
        [command] if command == "foreground" => return Ok(foreground::activate()),
        _ => {
            return Err(
                "expected no arguments, configure, listener, activate or foreground".into(),
            );
        }
    };
    #[cfg(windows)]
    if !guarded_boot
        && env::current_exe()?
            .parent()
            .and_then(|p| p.parent())
            .is_some_and(|p| p.join(".workbench-installing").exists())
    {
        return Err("incomplete update: review the workbench backup before starting".into());
    }
    let database = local::database()?;
    let _log = diagnostics::start(&database);
    diagnostics::service("starting", false, None);
    let result = serve(supervised, guarded_boot, database).await;
    match &result {
        Ok(()) => diagnostics::service("stopped", false, None),
        Err(e) => diagnostics::service(
            "service_failed",
            true,
            e.downcast_ref::<std::io::Error>()
                .and_then(|e| e.raw_os_error()),
        ),
    }
    result
}

async fn serve(
    supervised: bool,
    guarded_boot: bool,
    database: PathBuf,
) -> Result<(), Box<dyn Error>> {
    let port = env::var("OMP_WORKBENCH_PORT")
        .unwrap_or_else(|_| "41741".into())
        .parse()?;
    let limit = env::var("OMP_WORKBENCH_LIMIT")
        .unwrap_or_else(|_| "1".into())
        .parse::<u32>()?;
    if limit == 0 {
        return Err("OMP_WORKBENCH_LIMIT must be positive".into());
    }
    let notifications = match env::var("OMP_WORKBENCH_NOTIFICATIONS").as_deref() {
        Ok("on") | Err(env::VarError::NotPresent) => cfg!(windows),
        Ok("off") => false,
        _ => return Err("OMP_WORKBENCH_NOTIFICATIONS must be on or off".into()),
    };
    let launch = env::var_os("OMP_WORKBENCH_LAUNCH")
        .map(|path| Launch::read(PathBuf::from(path)))
        .transpose()
        .inspect_err(|_| diagnostics::service("launch_config_failed", true, None))?;
    if supervised
        && let Ok(expected) = env::var("OMP_WORKBENCH_CONFIG_HASH")
        && launch.as_ref().map(|l| &l.config_key) != Some(&expected)
    {
        return Err("launch configuration changed, choose the file again".into());
    }
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", port))
        .await
        .inspect_err(|e| diagnostics::service("listen_failed", true, e.raw_os_error()))?;
    let address = listener.local_addr()?;
    let (control, source) = local::credentials(port, &database)?;
    if guarded_boot {
        // The old tray still holds the exclusive database lease. Do not open
        // the live DB, serve HTTP, dispatch or notify until it commits.
        use std::io::Write;
        println!("OMP_WORKBENCH_URL=http://{address}");
        std::io::stdout().flush()?;
        let mut line = String::new();
        std::io::stdin().read_line(&mut line)?;
        if line.trim() != "activate" {
            return Err("upgrade cancelled before activation".into());
        }
    }
    let app = Arc::new(App::new(
        Store::open(&database, limit, notifications)
            .inspect_err(|_| diagnostics::service("database_open_failed", true, None))?,
        control,
        source,
        launch,
        format!("http://{address}"),
    ));
    if guarded_boot {
        use std::io::Write;
        println!("activated");
        std::io::stdout().flush()?;
    }
    if let Some(launch) = app.launch.clone().filter(Launch::dispatch_enabled) {
        tokio::spawn(launch::schedule(
            app.clone(),
            launch,
            format!("http://{address}"),
        ));
    }
    #[cfg(windows)]
    if notifications {
        match windows_notifications::WindowsNotifier::new() {
            Ok(notifier) => {
                tokio::spawn(notify_owner(app.clone(), notifier));
            }
            Err(error) => eprintln!("Windows notifications unavailable: {error}"),
        }
    }
    tokio::spawn(review_deployments(app.clone()));
    #[cfg(windows)]
    let _online = supervisor::online_marker(address.port());
    diagnostics::service("ready", false, None);
    if !guarded_boot {
        println!("OMP_WORKBENCH_URL=http://{address}");
    }
    #[cfg(windows)]
    let signal = supervisor::shutdown(supervised, app.clone());
    #[cfg(not(windows))]
    let signal = {
        let _ = supervised;
        shutdown()
    };
    axum::serve(listener, api::routes(app))
        .with_graceful_shutdown(signal)
        .await?;
    Ok(())
}

#[cfg(windows)]
async fn notify_owner(app: Arc<App>, notifier: windows_notifications::WindowsNotifier) {
    use reminders::Offer;
    let mut ticks = tokio::time::interval(std::time::Duration::from_millis(900));
    loop {
        ticks.tick().await;
        let batch = app.db().claim_notification();
        let batch = match batch {
            Ok(Some(batch)) => batch,
            Ok(None) => continue,
            Err(error) => {
                eprintln!("Notification queue: {error:?}");
                continue;
            }
        };
        let content = app.db().notification_content(&batch).unwrap_or(None);
        let offer = if let Some((title, body)) = content {
            // The shell response acknowledges the offer, not display or reading.
            match notifier.offer(title, &body).await {
                Ok(()) => Offer::Submitted,
                Err(error) => {
                    eprintln!("Windows notification offer failed: {}", error.kind());
                    Offer::Unavailable
                }
            }
        } else {
            Offer::Obsolete
        };
        if let Err(error) = app.db().finish_notification(&batch, offer) {
            eprintln!("Notification receipt: {error:?}");
        }
    }
}

async fn review_deployments(app: Arc<App>) {
    let mut ticks = tokio::time::interval(std::time::Duration::from_secs(1));
    loop {
        ticks.tick().await;
        if let Err(error) = app.db().review_deployments() {
            eprintln!("Deployment review: {error:?}");
        }
    }
}

async fn shutdown() {
    if let Err(error) = tokio::signal::ctrl_c().await {
        eprintln!("Gateway could not listen for console shutdown: {error}");
        std::future::pending::<()>().await;
    }
}

fn check_tokens(control: &str, source: &str) -> Result<(), Box<dyn Error>> {
    if control.len() < 24
        || source.len() < 24
        || control == source
        || [control, source]
            .iter()
            .any(|token| !token.bytes().all(|b| b.is_ascii_graphic()))
    {
        return Err("set distinct local tokens of at least 24 printable ASCII characters".into());
    }
    Ok(())
}
