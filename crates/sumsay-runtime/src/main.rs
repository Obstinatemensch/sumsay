use std::{
    net::{IpAddr, Ipv4Addr, SocketAddr},
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use tracing_subscriber::EnvFilter;
use sumsay_runtime::{
    LoopbackRuntime, ManagedStdioRuntime, RuntimeConfig, RuntimePaths, SumSayExecutor,
};
use sumsay_state::StateStore;

/// Run and maintain the single local SumSay MCP runtime.
#[derive(Debug, Parser)]
#[command(name = "sumsay-runtime", version, about)]
struct Cli {
    /// Override the platform-local SumSay state directory.
    #[arg(long, global = true, env = "SUMSAY_DATA_DIR")]
    data_dir: Option<PathBuf>,

    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Serve the developer-only stateless MCP endpoint on loopback.
    #[command(name = "serve-dev", visible_alias = "serve")]
    ServeDev {
        /// Loopback TCP port for the local MCP endpoint.
        #[arg(long, default_value_t = 4317)]
        port: u16,
    },
    /// Run as a Runtime-owned stdio MCP provider.
    ///
    /// The parent must first write the private SumSay managed bootstrap line
    /// to stdin. This mode never creates runtime.token or an HTTP/UI surface.
    ManagedStdio,
    /// Create a consistent SQLite export using SQLite's online backup API.
    Backup {
        /// Destination SQLite file. Defaults to the runtime backup directory.
        #[arg(long)]
        output: Option<PathBuf>,
    },
}

#[tokio::main]
async fn main() -> Result<()> {
    init_tracing();
    let cli = Cli::parse();
    match cli.command {
        Command::ServeDev { port } => serve_developer(cli.data_dir, port).await,
        Command::ManagedStdio => serve_managed_stdio(cli.data_dir).await,
        Command::Backup { output } => backup(cli.data_dir, output).await,
    }
}

async fn serve_developer(data_dir: Option<PathBuf>, port: u16) -> Result<()> {
    let runtime = LoopbackRuntime::prepare(runtime_config(data_dir, port)?)?;
    let store = StateStore::open(runtime.paths().data_dir.clone())
        .await
        .context("open SumSay local SQLite state")?;
    let executor = SumSayExecutor::new(store.clone());
    let result = runtime.serve(executor).await;
    // The server has stopped accepting work, so a passive checkpoint provides
    // a clean hand-off without turning shutdown into a long blocking rewrite.
    let shutdown = store
        .shutdown()
        .await
        .context("checkpoint SumSay SQLite state");
    result.and(shutdown)
}

async fn serve_managed_stdio(data_dir: Option<PathBuf>) -> Result<()> {
    let runtime = ManagedStdioRuntime::prepare(runtime_config(data_dir, 4317)?)?;
    let store = StateStore::open(runtime.paths().data_dir.clone())
        .await
        .context("open SumSay local SQLite state")?;
    let executor = SumSayExecutor::new(store.clone());
    let result = runtime.serve(executor).await;
    let shutdown = store
        .shutdown()
        .await
        .context("checkpoint SumSay SQLite state");
    result.and(shutdown)
}

async fn backup(data_dir: Option<PathBuf>, output: Option<PathBuf>) -> Result<()> {
    // Backups own the state lock but do not start an HTTP endpoint or create a
    // reusable developer bearer token.
    let runtime = ManagedStdioRuntime::prepare(runtime_config(data_dir, 4317)?)?;
    let store = StateStore::open(runtime.paths().data_dir.clone())
        .await
        .context("open SumSay local SQLite state")?;
    let destination = output.unwrap_or_else(|| {
        runtime
            .paths()
            .backups_dir
            .join(format!("sumsay-{}.db", timestamp_ms()))
    });
    store
        .backup_to(&destination)
        .await
        .with_context(|| format!("export SumSay SQLite backup to {}", destination.display()))?;
    store
        .shutdown()
        .await
        .context("checkpoint SumSay SQLite state")?;
    println!("{}", destination.display());
    Ok(())
}

fn runtime_config(data_dir: Option<PathBuf>, port: u16) -> Result<RuntimeConfig> {
    let mut config = RuntimeConfig::local_default()?;
    if let Some(data_dir) = data_dir {
        config.paths = RuntimePaths::from_data_dir(data_dir);
    }
    config.bind_addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port);
    Ok(config)
}

fn timestamp_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
}

fn init_tracing() {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .without_time()
        .init();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn data_directory_and_loopback_port_are_configurable() {
        let config = runtime_config(Some(PathBuf::from("test-state")), 8899).unwrap();
        assert_eq!(config.paths.data_dir, PathBuf::from("test-state"));
        assert_eq!(config.bind_addr, "127.0.0.1:8899".parse().unwrap());
    }
}
