//! Dedicated loopback server for the d9 Flow application.

use d9_flow_server::{
    api::{AppState, router},
    config::Config,
    runner::{RunnerSettings, RunnerSupervisor},
    storage::Store,
};
use std::{error::Error, sync::Arc};

/**

* Opens isolated storage, serves workflow APIs, and releases its catalog lock on exit.

*/
#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let config = Config::from_env()?;
    let store = Arc::new(Store::open_with_repository_root(
        &config.data_dir,
        config.repository_root.clone(),
    )?);
    let listener = tokio::net::TcpListener::bind(config.address()).await?;
    println!("d9 Flow API: http://{}", listener.local_addr()?);
    let state = AppState::new(config, store.clone());
    let runner = RunnerSupervisor::new(store, RunnerSettings::from_env());
    let app = router(state.with_runner(runner.clone()));
    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown(runner.clone()))
        .await?;
    runner.shutdown().await;
    Ok(())
}

/**

* Stops accepting requests when the owning terminal receives Ctrl+C.

*/
async fn shutdown(runner: Arc<RunnerSupervisor>) {
    if let Err(error) = tokio::signal::ctrl_c().await {
        eprintln!("Shutdown signal unavailable: {error}");
    }
    runner.shutdown().await;
}
