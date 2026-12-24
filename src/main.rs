#![deny(unsafe_code)]

mod admin;
mod adopt;
mod archive;
mod blob;
mod config;
mod control;
mod discovery;
mod docs;
mod engine;
mod hf;
mod import;
mod index;
mod init;
mod jobs;
mod llm;
mod metainfo;
mod oci;
mod ollama;
mod planning;
mod release;
mod retention;
mod runner;
mod scan;
mod server;
mod settings;
mod sharing;
#[allow(dead_code, unused_imports)]
mod trust;
mod update;
mod volumes;

use anyhow::{bail, Context, Result};
use clap::{Args, Parser, Subcommand};
use config::Config;
use fs2::FileExt;
use hf::{FileProgress, ProgressFn};
use index::{build, human_bytes, write_cache};
use server::AppState;
use std::io::{IsTerminal, Write};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::RwLock;
use tracing::{info, warn};

#[derive(Parser)]
#[command(
    name = "arcad",
    version,
    about = "Arca - the offline ark for AI models.",
    subcommand_required = false,
    arg_required_else_help = false
)]
struct Cli {
    /// Configuration file
    #[arg(short, long, global = true, default_value = "arca.toml")]
    config: PathBuf,

    /// Archive directory on first start (default: next to the configuration)
    #[arg(long, global = true)]
    data_dir: Option<PathBuf>,

    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Create an empty Arca instance: configuration, volume and manifest
    Init(InitArgs),
    /// Adopt an existing Arca archive as a volume without copying it
    Adopt(AdoptArgs),
    /// Import a local folder: adopt in place, copy or hardlink
    Import(ImportArgs),
    /// Start the read-only HTTP server
    Serve(ServeArgs),
    /// Build the index from manifests and locks
    Index(IndexArgs),
    /// Show the plan: what is missing, space and budget
    Plan(PlanArgs),
    /// Download with the native engine (HF) or clone git
    Download(DownloadArgs),
    /// Verify file size and SHA256
    Verify(VerifyArgs),
    /// Show configuration, volumes and index status
    Info,
    /// Manage per-item sharing: opt-in, start/stop and backfill
    Share(ShareArgs),
    /// Pull an archived Ollama bundle into a local Ollama store
    Runner(RunnerArgs),
    /// Manage publisher keys, signed locks and .arcalink descriptors
    Trust(TrustArgs),
}

#[derive(Args)]
struct InitArgs {
    /// Archive name
    #[arg(long, default_value = "Arca")]
    name: String,
    /// Overwrite arca.toml (with backup); never touches the manifest
    #[arg(long)]
    force: bool,
}

#[derive(Args)]
struct AdoptArgs {
    /// ID of the new volume
    #[arg(long)]
    id: String,
    /// Existing archive folder with manifest.json
    #[arg(long)]
    root: PathBuf,
    /// Enable writes on the adopted volume immediately
    #[arg(long)]
    writable: bool,
}

#[derive(Args)]
struct ImportArgs {
    /// Local folder to import
    #[arg(long)]
    source: PathBuf,
    /// Item ID in the manifest and lock
    #[arg(long)]
    id: String,
    /// Target folder relative to the volume (required for copy/hardlink)
    #[arg(long)]
    target: Option<String>,
    /// Target volume ID (default: the first one)
    #[arg(long)]
    volume: Option<String>,
    /// adopt (files stay in place), copy, hardlink or move
    #[arg(long, default_value = "adopt")]
    mode: String,
    /// model, dataset, git or manual (default: manual)
    #[arg(long)]
    kind: Option<String>,
    /// Source Hugging Face repo, if known
    #[arg(long)]
    repo: Option<String>,
    /// Tier: core, extended or optional
    #[arg(long)]
    tier: Option<String>,
    /// Compute hashes and show the plan without writing
    #[arg(long)]
    dry_run: bool,
    /// Ignore duplicates and quarantine mismatched files
    #[arg(long)]
    force: bool,
    /// Do not ask for confirmation
    #[arg(long)]
    yes: bool,
}

#[derive(Args)]
struct ServeArgs {
    /// Override the configured listen address
    #[arg(long)]
    bind: Option<String>,
}

#[derive(Args)]
struct IndexArgs {
    /// Write the index to an alternate file
    #[arg(long)]
    output: Option<PathBuf>,
}

#[derive(Args)]
struct PlanArgs {
    /// Maximum tier: core, extended, optional or all
    #[arg(long, default_value = "core")]
    tier: String,
    /// Only these IDs (comma-separated)
    #[arg(long, value_delimiter = ',')]
    only: Vec<String>,
    /// Filter by kind: model, dataset, git, manual
    #[arg(long)]
    kind: Option<String>,
    /// Filter by manifest category
    #[arg(long)]
    category: Option<String>,
    /// Include optional items even with tier extended
    #[arg(long)]
    include_optional: bool,
    /// Manifest volume (default: the first configured)
    #[arg(long)]
    volume: Option<String>,
}

#[derive(Args)]
struct DownloadArgs {
    /// Maximum tier: core, extended, optional or all
    #[arg(long, default_value = "core")]
    tier: String,
    /// Only these IDs (comma-separated)
    #[arg(long, value_delimiter = ',')]
    only: Vec<String>,
    /// Filter by kind: model, dataset, git, manual
    #[arg(long)]
    kind: Option<String>,
    /// Filter by manifest category
    #[arg(long)]
    category: Option<String>,
    /// Include optional items even with tier extended
    #[arg(long)]
    include_optional: bool,
    /// Manifest volume (default: the first configured)
    #[arg(long)]
    volume: Option<String>,
    /// Do not ask for confirmation
    #[arg(long, short = 'y')]
    yes: bool,
    /// Show the plan without downloading
    #[arg(long)]
    dry_run: bool,
    /// Parallel files (default: engine.download_jobs)
    #[arg(long)]
    jobs: Option<u32>,
    /// Free space to leave in GB (default: engine.reserve_gb)
    #[arg(long)]
    reserve_gb: Option<f64>,
    /// Ignore locks and free-space checks
    #[arg(long)]
    force: bool,
    /// Resolve a new upstream revision
    #[arg(long)]
    update: bool,
}

#[derive(Args)]
struct ShareArgs {
    #[command(subcommand)]
    command: ShareCommand,
}

#[derive(Args)]
struct RunnerArgs {
    #[command(subcommand)]
    command: RunnerCommand,
}

#[derive(Subcommand)]
enum RunnerCommand {
    /// Pull the current release of an Ollama item into a local store
    Pull(RunnerPullArgs),
}

#[derive(Args)]
struct RunnerPullArgs {
    /// Item id, or arca://<item>[:<tag>]
    source: String,
    /// Arca base URL
    #[arg(long, default_value = "http://127.0.0.1:8080")]
    server: String,
    /// Ollama models directory (default: OLLAMA_MODELS or ~/.ollama/models)
    #[arg(long)]
    models_dir: Option<PathBuf>,
    /// Store name, with or without a namespace (default: arca/<item>)
    #[arg(long)]
    name: Option<String>,
    /// Store tag (default: source tag, revision tag, then latest)
    #[arg(long)]
    tag: Option<String>,
    /// Public runner token
    #[arg(long)]
    token: Option<String>,
    /// Re-hash existing blobs instead of trusting their size
    #[arg(long)]
    verify: bool,
    /// Show the plan without writing
    #[arg(long)]
    dry_run: bool,
    /// Print a JSON report
    #[arg(long)]
    json: bool,
}

#[derive(Subcommand)]
enum ShareCommand {
    /// Turn global peer-to-peer sharing on (permission only; nothing starts)
    On,
    /// Turn global peer-to-peer sharing off and stop foreground sessions
    Off,
    /// Opt an item into sharing and persist it in state/sharing.json
    Enable {
        /// Item id
        id: String,
        /// auto, download or seed
        #[arg(long, default_value = "auto")]
        mode: String,
        /// Accept the license/redistribution risk for this item
        #[arg(long)]
        accept_license_risk: bool,
    },
    /// Opt an item out of sharing and stop its session
    Disable {
        /// Item id
        id: String,
    },
    /// Show persisted opt-ins and runtime counts
    Status,
    /// Run sharing sessions in the foreground until stopped
    Start {
        /// Only these items (comma-separated); default: all opted-in items
        #[arg(long, value_delimiter = ',')]
        id: Vec<String>,
    },
    /// Ask a running foreground `share start` to stop
    Stop,
    /// Derive and persist v1 piece metainfo for complete locks
    Backfill {
        /// Only these items (comma-separated); default: all locks
        #[arg(long, value_delimiter = ',')]
        id: Vec<String>,
    },
    /// Re-probe reachability for active sharing sessions
    Reprobe {
        /// Only these items (comma-separated); default: all active sessions
        #[arg(long, value_delimiter = ',')]
        id: Vec<String>,
    },
    /// Delete active reachability mappings without stopping sessions
    Cleanup {
        /// Only these items (comma-separated); default: all active sessions
        #[arg(long, value_delimiter = ',')]
        id: Vec<String>,
    },
    /// Fetch metadata for an info hash or magnet and download the item
    Download {
        /// 40-hex v1 info hash or a magnet URI with xt=urn:btih:
        input: String,
        /// Item id
        #[arg(long)]
        id: String,
        /// Target folder relative to the first writable volume
        #[arg(long)]
        target: String,
    },
}

#[derive(Args)]
struct VerifyArgs {
    /// Recompute SHA256 hashes (slow on large files)
    #[arg(long)]
    hash: bool,
    /// Verify only these items (comma-separated)
    #[arg(long, value_delimiter = ',')]
    id: Vec<String>,
    /// Manifest volume (default: the first configured)
    #[arg(long)]
    volume: Option<String>,
    /// Public key (SPKI DER) used for the additive trust status
    #[arg(long)]
    trust_public_key: Option<PathBuf>,
}

#[derive(Args)]
struct TrustArgs {
    #[command(subcommand)]
    command: TrustCommand,
}

#[derive(Subcommand)]
enum TrustCommand {
    /// Generate or export publisher keys
    Key(TrustKeyArgs),
    /// Sign a complete verified item and write its trust sidecar
    Sign(TrustSignArgs),
    /// Verify the trust status of an item
    Verify(TrustVerifyArgs),
    /// Inspect an item's trust sidecar
    #[command(alias = "status")]
    Inspect(TrustInspectArgs),
    /// Produce, verify or inspect .arcalink descriptors
    Arcalink(TrustArcalinkArgs),
    /// List persisted trust quarantine blocks
    Quarantine(TrustQuarantineArgs),
    /// Explicitly clear a trust quarantine block (optionally restoring files)
    Recover(TrustRecoverArgs),
}

#[derive(Args)]
struct TrustQuarantineArgs {
    #[command(subcommand)]
    command: TrustQuarantineCommand,
}

#[derive(Subcommand)]
enum TrustQuarantineCommand {
    /// List quarantined/blocked items and their audit state
    List,
}

#[derive(Args)]
struct TrustRecoverArgs {
    /// Item id to recover
    id: String,
    /// Move the quarantined directory back to its original target
    #[arg(long)]
    restore: bool,
}

#[derive(Args)]
struct TrustKeyArgs {
    #[command(subcommand)]
    command: TrustKeyCommand,
}

#[derive(Subcommand)]
enum TrustKeyCommand {
    /// Generate an RSA-4096 publisher key pair
    Generate(TrustKeyGenerateArgs),
    /// Export the SPKI DER public key from a private key
    #[command(name = "export-public", alias = "export")]
    ExportPublic(TrustKeyExportArgs),
    /// List trusted keys, overlap, retirement and revocation state
    List(TrustKeyListArgs),
    /// Add a public key to the trust keys policy file
    Add(TrustKeyAddArgs),
    /// Add a revocation record for a publisher key
    Revoke(TrustKeyRevokeArgs),
    /// Schedule or record retirement of a trusted key
    Retire(TrustKeyRetireArgs),
}

#[derive(Args)]
struct TrustKeyListArgs {
    /// Trust keys policy file (default: from the configuration)
    #[arg(long)]
    keys_file: Option<PathBuf>,
}

#[derive(Args)]
struct TrustKeyAddArgs {
    /// Publisher public key file (SPKI DER)
    #[arg(long)]
    public_key: PathBuf,
    /// Comma-separated scopes: seeding, runner, import
    #[arg(long, value_delimiter = ',', required = true)]
    scopes: Vec<String>,
    /// Informational publisher label
    #[arg(long)]
    name: Option<String>,
    /// Optional retirement timestamp (RFC3339); the key is retired from this time
    #[arg(long)]
    not_after: Option<String>,
    /// Trust keys policy file (default: from the configuration)
    #[arg(long)]
    keys_file: Option<PathBuf>,
}

#[derive(Args)]
struct TrustKeyRevokeArgs {
    /// Publisher key id (rsa4096:<sha256-spki-hex>)
    key_id: String,
    /// Reason for the revocation (required)
    #[arg(long)]
    reason: String,
    /// RFC3339 effective timestamp (default: now)
    #[arg(long)]
    effective: Option<String>,
    /// Trust keys policy file (default: from the configuration)
    #[arg(long)]
    keys_file: Option<PathBuf>,
}

#[derive(Args)]
struct TrustKeyRetireArgs {
    /// Publisher key id (rsa4096:<sha256-spki-hex>)
    key_id: String,
    /// RFC3339 retirement timestamp (default: now)
    #[arg(long, alias = "not-after")]
    effective: Option<String>,
    /// Trust keys policy file (default: from the configuration)
    #[arg(long)]
    keys_file: Option<PathBuf>,
}

#[derive(Args)]
struct TrustKeyGenerateArgs {
    /// Private key output path (PKCS#8 PEM, mode 0600 on Unix)
    #[arg(long)]
    output: PathBuf,
    /// Public key output path (SPKI DER); default: <output>.spki
    #[arg(long)]
    public_output: Option<PathBuf>,
    /// Overwrite an existing private key file
    #[arg(long)]
    force: bool,
}

#[derive(Args)]
struct TrustKeyExportArgs {
    /// Private key file (PKCS#8 PEM)
    #[arg(long)]
    key: PathBuf,
    /// Public key output path (SPKI DER)
    #[arg(long)]
    output: PathBuf,
}

#[derive(Args)]
struct TrustSignArgs {
    /// Item id
    id: String,
    /// Publisher private key file (PKCS#8 PEM)
    #[arg(long)]
    key: PathBuf,
    /// Volume ID (default: the first configured)
    #[arg(long)]
    volume: Option<String>,
    /// Informational publisher label (not signed)
    #[arg(long, alias = "publisher-name")]
    name: Option<String>,
    /// Override the signed timestamp (RFC3339)
    #[arg(long)]
    signed_at: Option<String>,
}

#[derive(Args)]
struct TrustVerifyArgs {
    /// Item id
    id: String,
    /// Publisher public key file (SPKI DER)
    #[arg(long)]
    public_key: Option<PathBuf>,
    /// Volume ID (default: the first configured)
    #[arg(long)]
    volume: Option<String>,
}

#[derive(Args)]
struct TrustInspectArgs {
    /// Item id
    id: String,
    /// Volume ID (default: the first configured)
    #[arg(long)]
    volume: Option<String>,
}

#[derive(Args)]
struct TrustArcalinkArgs {
    #[command(subcommand)]
    command: TrustArcalinkCommand,
}

#[derive(Subcommand)]
enum TrustArcalinkCommand {
    /// Produce a signed .arcalink descriptor for a complete verified item
    #[command(alias = "produce")]
    Create(TrustArcalinkCreateArgs),
    /// Verify a local .arcalink descriptor
    Verify(TrustArcalinkVerifyArgs),
    /// Inspect a local .arcalink descriptor
    Inspect(TrustArcalinkInspectArgs),
}

#[derive(Args)]
struct TrustArcalinkCreateArgs {
    /// Item id
    id: String,
    /// Publisher private key file (PKCS#8 PEM)
    #[arg(long)]
    key: PathBuf,
    /// Output .arcalink JSON path
    #[arg(long)]
    output: PathBuf,
    /// Volume ID (default: the first configured)
    #[arg(long)]
    volume: Option<String>,
    /// Informational publisher label (not signed)
    #[arg(long, alias = "publisher-name")]
    name: Option<String>,
    /// Override the signed timestamp (RFC3339)
    #[arg(long)]
    signed_at: Option<String>,
}

#[derive(Args)]
struct TrustArcalinkVerifyArgs {
    /// Local .arcalink JSON file
    file: PathBuf,
    /// Publisher public key file (SPKI DER)
    #[arg(long)]
    public_key: PathBuf,
    /// Also match this local item id and its files
    #[arg(long)]
    id: Option<String>,
    /// Volume ID used with --id (default: the first configured)
    #[arg(long)]
    volume: Option<String>,
}

#[derive(Args)]
struct TrustArcalinkInspectArgs {
    /// Local .arcalink JSON file
    file: PathBuf,
}

#[cfg(windows)]
#[allow(unsafe_code)] // Two plain Win32 calls; no memory is handed across the boundary.
fn setup_console() {
    #[link(name = "kernel32")]
    extern "system" {
        #[link_name = "SetConsoleOutputCP"]
        fn set_console_output_cp(code_page: u32) -> i32;
        #[link_name = "SetConsoleCP"]
        fn set_console_cp(code_page: u32) -> i32;
    }
    // UTF-8: keeps accents and messages readable in the CMD window.
    unsafe {
        set_console_output_cp(65001);
        set_console_cp(65001);
    }
}

#[tokio::main]
async fn main() {
    #[cfg(windows)]
    setup_console();
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "arcad=info,tower_http=info".into()),
        )
        .with_target(false)
        .init();

    if let Err(err) = run().await {
        eprintln!("error: {err:#}");
        std::process::exit(1);
    }
}

async fn run() -> Result<()> {
    let mut cli = Cli::parse();
    // Double-click with no arguments: portable layout with config\ and archivio\
    // next to the exe. Other commands still use arca.toml unless --config is given.
    if std::env::args_os().len() == 1 {
        let base = std::env::current_exe()
            .ok()
            .and_then(|path| path.parent().map(Path::to_path_buf))
            .unwrap_or_else(|| PathBuf::from("."));
        cli.config = base.join("config").join("arca.toml");
    }
    if matches!(cli.command, Some(Command::Trust(_))) {
        let Some(Command::Trust(args)) = cli.command.take() else {
            unreachable!()
        };
        return cmd_trust(&cli, &args);
    }
    match &cli.command {
        Some(Command::Init(args)) => return cmd_init(&cli, args),
        Some(Command::Adopt(args)) => return cmd_adopt(&cli.config, args),
        Some(Command::Import(args)) => return cmd_import(&cli.config, args),
        Some(Command::Runner(args)) => return cmd_runner(args, &cli.config).await,
        _ => {}
    }
    if !cli.config.exists() {
        let result = init::init(&init::InitOptions {
            config_path: cli.config.clone(),
            data_dir: cli.data_dir.clone(),
            name: "Arca".to_string(),
            force: false,
        })?;
        print_init(&result);
        println!("First start complete: Arca is empty and ready.");
    }
    let config = Config::load(&cli.config)?;
    match cli.command {
        None => {
            let result = cmd_serve(config, &cli.config, ServeArgs { bind: None }, true).await;
            if let Err(err) = result {
                if std::io::stdin().is_terminal() {
                    eprintln!("error: {err:#}");
                    println!("\nPress Enter to close this window.");
                    let mut line = String::new();
                    let _ = std::io::stdin().read_line(&mut line);
                    std::process::exit(1);
                }
                return Err(err);
            }
            Ok(())
        }
        Some(Command::Init(_)) => unreachable!(),
        Some(Command::Adopt(_)) => unreachable!(),
        Some(Command::Import(args)) => cmd_import(&cli.config, &args),
        Some(Command::Index(args)) => cmd_index(&config, args),
        Some(Command::Plan(args)) => cmd_plan(&config, args, None),
        Some(Command::Download(args)) => cmd_download(&config, args).await,
        Some(Command::Verify(args)) => cmd_verify(&config, args).await,
        Some(Command::Info) => cmd_info(&config, &cli.config),
        Some(Command::Share(args)) => cmd_share(&config, args).await,
        Some(Command::Runner(_)) => unreachable!(),
        Some(Command::Trust(_)) => unreachable!(),
        Some(Command::Serve(args)) => cmd_serve(config, &cli.config, args, false).await,
    }
}

fn cmd_init(cli: &Cli, args: &InitArgs) -> Result<()> {
    let result = init::init(&init::InitOptions {
        config_path: cli.config.clone(),
        data_dir: cli.data_dir.clone(),
        name: args.name.clone(),
        force: args.force,
    })?;
    print_init(&result);
    println!("Arca is empty and ready: add items to the manifest to get started.");
    Ok(())
}

fn cmd_import(config_path: &Path, args: &ImportArgs) -> Result<()> {
    if !config_path.exists() {
        bail!(
            "configuration not found: {} (first create an instance with `arcad init` or adopt an archive)",
            config_path.display()
        );
    }
    let config = Config::load(config_path)?;
    let mode = import::ImportMode::parse(&args.mode)?;
    let options = import::ImportOptions {
        volume: args.volume.clone(),
        source: args.source.clone(),
        target: args.target.clone(),
        id: args.id.clone(),
        kind: args.kind.clone(),
        repo: args.repo.clone(),
        tier: args.tier.clone(),
        mode,
    };
    let plan = import::plan_import(&config, config_path, &options)?;
    println!();
    println!("Import {} -> {}", plan.id, plan.target);
    println!("  volume: {}", plan.volume);
    println!("  source: {}", plan.source);
    println!(
        "  {} files, {} · mode {}{}",
        plan.files.len(),
        human_bytes(plan.total_bytes),
        plan.mode.label(),
        if plan.existing_item {
            " · updates an existing item"
        } else {
            " · new item in the manifest"
        }
    );
    println!("  tier: {} · kind: {}", plan.tier, plan.kind);
    if !plan.repo.is_empty() {
        println!("  repo: {} · revision: {}", plan.repo, plan.revision);
    }
    if !plan.commit.is_empty() {
        println!("  commit: {}", plan.commit);
    }
    if let Some(other) = &plan.duplicate_of {
        println!("  content already present in lock {other}: no copy needed");
    }
    if let Some(archive) = &plan.source_archive {
        println!(
            "  warning: the source is inside archive {archive}; move will leave its locks orphaned"
        );
    }
    if plan.mode == import::ImportMode::Move {
        println!("  move: files will be removed from the source only after verification");
    }
    if plan.duplicate_of.is_some() && !args.force {
        println!("\nImport skipped: use --force to import anyway.");
        return Ok(());
    }
    if args.dry_run {
        println!("\nPreview complete: no files written.");
        return Ok(());
    }
    if !args.yes {
        println!("\nContinue? [yes/no]");
        let mut answer = String::new();
        std::io::stdin()
            .read_line(&mut answer)
            .context("reading confirmation")?;
        if !matches!(
            answer.trim().to_lowercase().as_str(),
            "si" | "sì" | "s" | "yes" | "y"
        ) {
            println!("Import canceled.");
            return Ok(());
        }
    }
    let result = import::apply_import(&config, &plan, args.force)?;
    if let Some(other) = &result.skipped_duplicate {
        println!("Import skipped: content identical to lock {other}. No files written.");
        return Ok(());
    }
    println!(
        "\nImport complete: {} files, {} ({} copied, {} moved, {} already present{})",
        result.files,
        human_bytes(result.bytes),
        result.copied,
        result.moved,
        result.reused,
        if result.object_sourced > 0 {
            format!(", {} from objects", result.object_sourced)
        } else {
            String::new()
        }
    );
    if !result.quarantined.is_empty() {
        println!("Quarantined files:");
        for path in &result.quarantined {
            println!("  {path}");
        }
    }
    println!("Lock: {}", result.lock_path);
    if result.manifest_changed {
        if let Some(backup) = &result.backup {
            println!("Backup manifest: {backup}");
        }
        let index = build(&config)?;
        write_cache(&index, &config.server.cache)?;
        println!(
            "Index updated: {} items, {} complete, {}",
            index.items.len(),
            index.complete_count(),
            human_bytes(index.total_bytes_complete())
        );
    }
    Ok(())
}

async fn cmd_runner(args: &RunnerArgs, config_path: &Path) -> Result<()> {
    let trust = if config_path.exists() {
        let config = Config::load(config_path)?;
        let policy = trust::TrustPolicy::from_config(&config)
            .map_err(|error| anyhow::anyhow!("cannot load trust policy: {error}"))?;
        Some((policy, config.state_dir().to_path_buf()))
    } else {
        None
    };
    match &args.command {
        RunnerCommand::Pull(pull) => {
            let report = runner::pull(&runner::PullOptions {
                source: pull.source.clone(),
                server: pull.server.clone(),
                models_dir: pull.models_dir.clone(),
                name: pull.name.clone(),
                tag: pull.tag.clone(),
                token: pull.token.clone(),
                verify: pull.verify,
                dry_run: pull.dry_run,
                trust_policy: trust.as_ref().map(|(policy, _)| policy.clone()),
                trust_state_dir: trust.as_ref().map(|(_, state_dir)| state_dir.clone()),
            })
            .await?;
            if pull.json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                runner::print_report(&report);
            }
            Ok(())
        }
    }
}

fn cmd_adopt(config_path: &Path, args: &AdoptArgs) -> Result<()> {
    let result = adopt::adopt(&adopt::AdoptOptions {
        config_path: config_path.to_path_buf(),
        id: args.id.clone(),
        root: args.root.clone(),
        writable: args.writable,
    })?;
    println!("Volume adopted: {} -> {}", result.id, result.root.display());
    println!(
        "  {} items in the manifest, {} locks ({}), mode {}",
        result.items,
        result.locks,
        human_bytes(result.lock_bytes),
        if result.read_only {
            "read-only"
        } else {
            "read-write"
        }
    );
    if result.created_config {
        println!("Configuration created: {}", result.config_path.display());
    } else {
        println!("Configuration updated: {}", result.config_path.display());
    }
    if let Some(backup) = &result.backup {
        println!("Configuration backup: {}", backup.display());
    }
    println!("Restart Arca to see the new volume. No archive files were modified.");
    Ok(())
}

fn print_init(result: &init::InitResult) {
    if result.created_config {
        println!("Configuration: {}", result.config_path.display());
    } else {
        println!("Existing configuration: {}", result.config_path.display());
    }
    if result.created_manifest {
        println!("Empty archive: {}", result.data_dir.display());
        println!("Manifest: {}", result.manifest_path.display());
    } else {
        println!("Existing manifest: {}", result.manifest_path.display());
    }
}

fn selection_options(
    tier: String,
    only: Vec<String>,
    kind: Option<String>,
    category: Option<String>,
    include_optional: bool,
) -> engine::SelectionOptions {
    engine::SelectionOptions {
        tier,
        only,
        kind,
        category,
        include_optional,
    }
}

fn cmd_plan(config: &Config, args: PlanArgs, reserve_gb: Option<f64>) -> Result<()> {
    let options = selection_options(
        args.tier,
        args.only,
        args.kind,
        args.category,
        args.include_optional,
    );
    let control = crate::control::Control::load_optional(config)?;
    let reserve_gb = reserve_gb.or_else(|| control.as_ref().map(|c| c.engine.reserve_gb));
    let report = engine::plan(config, &options, args.volume.as_deref(), reserve_gb)?;
    println!(
        "Arca: {} items in the manifest, {} selected on volume {}",
        report.manifest_items,
        report.rows.len(),
        report.volume
    );
    println!("Archive: {}", report.root.display());
    println!(
        "Selected size: {} (already complete: {})",
        human_bytes(report.selected_bytes),
        human_bytes(report.complete_bytes)
    );
    println!(
        "Free space: {} · reserve: {} · budget: {}",
        human_bytes(report.free_bytes),
        human_bytes(report.reserve_bytes),
        human_bytes(report.budget_bytes)
    );
    println!();
    for row in &report.rows {
        let status = match row.status {
            engine::PlanStatus::Complete => "OK",
            engine::PlanStatus::Planned => "PLANNED",
            engine::PlanStatus::Unsupported => "MANUAL",
        };
        println!(
            "[{status:7}] {:34} {:10} {:8} {:8} {} -> {}",
            row.id,
            human_bytes(row.expected_bytes),
            row.kind,
            row.tier,
            row.detail,
            row.target
        );
    }
    if report.selected_bytes > report.budget_bytes {
        warn!(
            "selected plan ({}) exceeds the manifest budget ({})",
            human_bytes(report.selected_bytes),
            human_bytes(report.budget_bytes)
        );
    }
    let missing = report.selected_bytes.saturating_sub(report.complete_bytes);
    if missing + report.reserve_bytes > report.free_bytes {
        warn!(
            "the plan requires {} beyond the reserve, but only {} is free",
            human_bytes(missing + report.reserve_bytes),
            human_bytes(report.free_bytes)
        );
    }
    Ok(())
}

async fn cmd_download(config: &Config, args: DownloadArgs) -> Result<()> {
    // The console stores the operator's engine and Hugging Face choices in
    // state/control.json. The CLI follows the same values unless a flag
    // overrides them, so both paths see one configuration.
    let control = crate::control::Control::load_optional(config)?;
    let options = engine::DownloadOptions {
        selection: selection_options(
            args.tier,
            args.only,
            args.kind,
            args.category,
            args.include_optional,
        ),
        volume: args.volume,
        force: args.force,
        update: args.update,
        dry_run: args.dry_run,
        jobs: args
            .jobs
            .or_else(|| control.as_ref().map(|c| c.engine.download_jobs)),
        reserve_gb: args
            .reserve_gb
            .or_else(|| control.as_ref().map(|c| c.engine.reserve_gb)),
        hf_endpoint: control.as_ref().map(|c| c.hf_endpoint(config)),
        hf_token: control.as_ref().and_then(|c| c.hf_token(config)),
        cancel: None,
    };
    if args.dry_run {
        return cmd_plan(
            config,
            PlanArgs {
                tier: options.selection.tier.clone(),
                only: options.selection.only.clone(),
                kind: options.selection.kind.clone(),
                category: options.selection.category.clone(),
                include_optional: options.selection.include_optional,
                volume: options.volume.clone(),
            },
            options.reserve_gb,
        );
    }
    let volume_id = options
        .volume
        .clone()
        .or_else(|| config.volumes.first().map(|volume| volume.id.clone()))
        .unwrap_or_default();
    if let Some(volume) = config.volume(&volume_id) {
        if volume.read_only {
            bail!(
                "volume {} is read-only: enable writes in the configuration to download",
                volume.id
            );
        }
    }
    if !args.yes {
        let report = engine::plan(
            config,
            &options.selection,
            options.volume.as_deref(),
            options.reserve_gb,
        )?;
        println!(
            "About to download {} ({} selected). Continue? [yes/no]",
            human_bytes(report.selected_bytes.saturating_sub(report.complete_bytes)),
            report.rows.len()
        );
        let mut answer = String::new();
        std::io::stdin()
            .read_line(&mut answer)
            .context("reading confirmation")?;
        if !matches!(
            answer.trim().to_lowercase().as_str(),
            "si" | "sì" | "s" | "yes" | "y"
        ) {
            println!("Canceled.");
            return Ok(());
        }
    }
    let progress = cli_progress();
    let report = engine::download(config, &options, progress).await?;
    println!();
    println!(
        "Download: {} complete, {} skipped, {} failed, {} transferred",
        report.done,
        report.skipped,
        report.failed,
        human_bytes(report.bytes)
    );
    for (id, error) in &report.errors {
        println!("  [ERROR] {id}: {error}");
    }
    if report.failed > 0 {
        std::process::exit(1);
    }
    Ok(())
}

fn cli_progress() -> ProgressFn {
    let last_path = Arc::new(Mutex::new(String::new()));
    let last_pct = Arc::new(Mutex::new(-1i32));
    Arc::new(move |update: FileProgress| {
        let pct = (update.bytes_done.min(update.bytes_total) * 100)
            .checked_div(update.bytes_total)
            .map(|value| value as i32)
            .unwrap_or(100);
        if update.phase == "resume" {
            println!(
                "  resuming: {} of {} already on disk",
                human_bytes(update.bytes_done),
                human_bytes(update.bytes_total)
            );
            return;
        }
        let mut path = last_path.lock().unwrap_or_else(|e| e.into_inner());
        let mut previous = last_pct.lock().unwrap_or_else(|e| e.into_inner());
        if *path != update.path {
            *path = update.path.clone();
            *previous = -1;
        }
        if pct >= 100 || *previous < 0 || pct - *previous >= 25 {
            if update.path.is_empty() {
                println!("  {} transferred", human_bytes(update.bytes_done));
            } else if update.phase == "hash" {
                println!("  checking {} ({}%)", update.path, pct);
            } else if pct >= 100 {
                println!(
                    "  [file {}/{}] {} (100%)",
                    update.files_done, update.files_total, update.path
                );
            } else {
                println!("  {} ({}%)", update.path, pct);
            }
            *previous = pct;
        }
    })
}

fn cmd_index(config: &Config, args: IndexArgs) -> Result<()> {
    let index = build(config)?;
    let path = args.output.unwrap_or_else(|| config.server.cache.clone());
    write_cache(&index, &path)?;
    println!(
        "Arca: {} items ({} complete, {})",
        index.items.len(),
        index.complete_count(),
        human_bytes(index.total_bytes_complete())
    );
    for volume in &index.volumes {
        println!(
            "  {}  {}  ({} items, {} complete)",
            volume.id, volume.root, volume.items, volume.complete
        );
    }
    println!("Index written: {}", path.display());
    Ok(())
}

fn cmd_info(config: &Config, config_path: &Path) -> Result<()> {
    let index = build(config)?;
    println!("Arca {}", env!("CARGO_PKG_VERSION"));
    println!("Config: {}", config_path.display());
    println!("Listen: {}", config.server.bind);
    println!(
        "Token: {}",
        if config.server.token.is_empty() {
            "disabled"
        } else {
            "enabled"
        }
    );
    println!(
        "Admin: {} ({})",
        if config.admin_enabled() {
            "enabled"
        } else {
            "disabled"
        },
        if config.admin_token().is_empty() {
            "localhost only"
        } else {
            "dedicated token"
        }
    );
    println!("State: {}", config.state_dir().display());
    println!("Volumes:");
    for volume in &config.volumes {
        println!(
            "  {}  {}  [{}]",
            volume.id,
            volume.root.display(),
            if !volume.root.exists() {
                "missing"
            } else if volume.read_only {
                "ok, read-only"
            } else {
                "ok"
            }
        );
    }
    println!(
        "Index: {} items, {} complete, {}",
        index.items.len(),
        index.complete_count(),
        human_bytes(index.total_bytes_complete())
    );
    match trust::TrustPolicy::from_config(config) {
        Ok(policy) => {
            let blocked = trust::TrustStore::load(config.state_dir())
                .map(|store| store.len())
                .unwrap_or(0);
            println!(
                "Trust: mode={} keys={} blocked={} keys_file={}",
                policy.mode().as_str(),
                policy.keys().len(),
                blocked,
                policy.keys_file().display()
            );
        }
        Err(error) => println!("Trust: invalid ({error})"),
    }
    Ok(())
}

async fn cmd_share(config: &Config, args: ShareArgs) -> Result<()> {
    let manager =
        crate::sharing::manager::SharingManager::new(std::sync::Arc::new(config.clone()))?;
    match args.command {
        ShareCommand::On => {
            manager.set_master(true, Duration::from_secs(0)).await?;
            println!("Global sharing is on.");
            println!("Opt-ins are unchanged. Run `arcad share start` to serve them.");
        }
        ShareCommand::Off => {
            manager.set_master(false, Duration::from_secs(0)).await?;
            let path = manager.state_dir_path().join("sharing.stop");
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::write(&path, b"stop\n")?;
            println!("Global sharing is off. Foreground sessions will stop within a second.");
            println!("Opt-ins are preserved; partial downloads stay resumable.");
        }
        ShareCommand::Enable {
            id,
            mode,
            accept_license_risk,
        } => {
            let mode = crate::sharing::state::ItemMode::parse(&mode)?;
            let recorded = manager.enable(&id, mode, accept_license_risk)?;
            println!("Sharing enabled for {id} (mode {}).", mode.as_str());
            if recorded {
                println!("License risk acknowledged and recorded for this item.");
            }
            println!(
                "Sharing stays inert until global sharing is on and you run `arcad share start`."
            );
        }
        ShareCommand::Disable { id } => {
            let removed = manager.disable(&id)?;
            if removed {
                println!("Sharing disabled for {id}.");
            } else {
                println!("{id} was not opted in; nothing to disable.");
            }
        }
        ShareCommand::Status => print_sharing_status(&manager.status()),
        ShareCommand::Backfill { id } => {
            let ids = if id.is_empty() { None } else { Some(id) };
            let summary = manager.backfill(ids)?;
            println!(
                "Backfill: {} processed, {} derived, {} reused, {} conflicts, {} errors, {} skipped, {} hashed",
                summary.processed,
                summary.derived,
                summary.reused,
                summary.conflicts,
                summary.errors,
                summary.skipped,
                human_bytes(summary.bytes_hashed)
            );
            for failure in &summary.failures {
                println!("  [ERROR] {failure}");
            }
            if summary.errors > 0 {
                std::process::exit(1);
            }
        }
        ShareCommand::Reprobe { id } => {
            let ids = if id.is_empty() { None } else { Some(id) };
            let path = manager.state_dir_path().join("sharing.reprobe");
            write_share_signal(&path, ids.as_deref())?;
            println!("Re-probe requested: {}", path.display());
            println!("A foreground `arcad share start` will act within a second.");
        }
        ShareCommand::Cleanup { id } => {
            let ids = if id.is_empty() { None } else { Some(id) };
            let path = manager.state_dir_path().join("sharing.cleanup");
            write_share_signal(&path, ids.as_deref())?;
            println!("Cleanup requested: {}", path.display());
            println!("A foreground `arcad share start` will act within a second.");
        }
        ShareCommand::Download { input, id, target } => {
            let report = manager.download_metadata(&input, &id, &target).await?;
            println!(
                "Metadata: {} bytes, {} pieces from {} endpoint(s)",
                report.metadata_bytes, report.pieces, report.endpoints
            );
            println!(
                "Download: {} -> {} (info hash {})",
                report.id, report.target, report.info_hash
            );
            println!();
            println!("Sharing foreground running. Press Ctrl+C or run `arcad share stop` to stop.");
            run_sharing_foreground(&manager).await;
            print_sharing_status(&manager.status());
        }
        ShareCommand::Stop => {
            let path = manager.state_dir_path().join("sharing.stop");
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::write(
                &path, b"stop
",
            )?;
            println!("Stop requested: {}", path.display());
            println!("A foreground `arcad share start` will stop within a second.");
        }
        ShareCommand::Start { id } => {
            let requested = if id.is_empty() { None } else { Some(id) };
            let results = manager.start(requested).await?;
            for result in &results {
                if result.started {
                    println!("[started] {} ({})", result.id, result.mode);
                } else {
                    println!("[error] {}: {}", result.id, result.error);
                }
                for warning in &result.warnings {
                    println!("  [warning] {warning}");
                }
            }
            if !results.iter().any(|result| result.started) {
                anyhow::bail!("no sharing session was started");
            }
            println!();
            println!("Sharing foreground running. Press Ctrl+C or run `arcad share stop` to stop.");
            run_sharing_foreground(&manager).await;
            print_sharing_status(&manager.status());
        }
    }
    Ok(())
}

async fn run_sharing_foreground(manager: &crate::sharing::manager::SharingManager) {
    let stop_path = manager.state_dir_path().join("sharing.stop");
    let reprobe_path = manager.state_dir_path().join("sharing.reprobe");
    let cleanup_path = manager.state_dir_path().join("sharing.cleanup");
    for path in [&stop_path, &reprobe_path, &cleanup_path] {
        let _ = std::fs::remove_file(path);
    }
    let mut tick = tokio::time::interval(Duration::from_millis(500));
    // Register the shutdown signals once: rebuilding the futures every loop
    // iteration can drop a signal delivered between polls.
    let shutdown = shutdown_requested();
    tokio::pin!(shutdown);
    loop {
        tokio::select! {
            _ = &mut shutdown => {
                println!("\nStopping sharing sessions...");
                stop_sharing(manager).await;
                break;
            }
            _ = tick.tick() => {
                if stop_path.exists() {
                    let _ = std::fs::remove_file(&stop_path);
                    println!("Stop requested: stopping sharing sessions...");
                    stop_sharing(manager).await;
                    break;
                }
                if reprobe_path.exists() {
                    let ids = read_share_signal(&reprobe_path);
                    let _ = std::fs::remove_file(&reprobe_path);
                    let count = manager.reprobe_reachability(ids);
                    println!("Re-probed reachability for {count} session(s).");
                }
                if cleanup_path.exists() {
                    let ids = read_share_signal(&cleanup_path);
                    let _ = std::fs::remove_file(&cleanup_path);
                    let count = manager.cleanup_reachability(ids);
                    println!("Cleaned up reachability for {count} session(s).");
                }
                if manager.status().sessions.is_empty() {
                    println!("All sharing sessions finished.");
                    break;
                }
            }
        }
    }
}

async fn stop_sharing(manager: &crate::sharing::manager::SharingManager) {
    match manager.stop_and_wait(None, Duration::from_secs(10)).await {
        Ok(report) if !report.timed_out.is_empty() => {
            eprintln!(
                "warning: {} sharing session(s) did not stop in time: {}",
                report.timed_out.len(),
                report.timed_out.join(", ")
            );
        }
        Ok(_) => {}
        Err(error) => eprintln!("warning: cannot stop sharing sessions: {error:#}"),
    }
}

fn write_share_signal(path: &Path, ids: Option<&[String]>) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let body = ids.map(|ids| ids.join("\n")).unwrap_or_default();
    std::fs::write(path, body)?;
    Ok(())
}

fn read_share_signal(path: &Path) -> Option<Vec<String>> {
    let body = std::fs::read_to_string(path).ok()?;
    let ids: Vec<String> = body
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_string)
        .collect();
    if ids.is_empty() {
        None
    } else {
        Some(ids)
    }
}

fn print_sharing_status(status: &crate::sharing::manager::SharingStatus) {
    println!(
        "Global:  {}",
        if status.master_enabled { "on" } else { "off" }
    );
    println!(
        "Discovery: {}",
        if status.config_enabled {
            "enabled in [sharing]"
        } else {
            "disabled in [sharing]"
        }
    );
    println!("State:   {}", status.state_path);
    if status.items.is_empty() {
        println!("Items:   none opted in");
    } else {
        println!("Items:");
        for item in &status.items {
            println!(
                "  {}  {}  mode={}{}{}",
                item.id,
                if item.enabled { "on " } else { "off" },
                item.mode,
                if item.active { "  active" } else { "" },
                if item.license_ack {
                    "  license-risk-accepted"
                } else {
                    ""
                }
            );
            for warning in &item.warnings {
                println!("    [warning] {warning}");
            }
        }
    }
    if !status.sessions.is_empty() {
        println!("Sessions:");
        for session in &status.sessions {
            let progress = &session.progress;
            println!(
                "  {}  mode={}  state={}  pieces {}/{}  peers {}/{}  endpoints {}",
                session.id,
                session.mode,
                progress.state,
                progress.pieces_present,
                progress.pieces_present + progress.pieces_missing,
                progress.peers_requesting,
                progress.peers_connected
                    + progress.peers_choked
                    + progress.peers_interested
                    + progress.peers_requesting,
                progress.endpoints
            );
        }
    }
    let stats = &status.stats;
    println!(
        "Counts:  sessions {} started / {} stopped · peers {} up / {} down",
        stats.sessions_started,
        stats.sessions_stopped,
        stats.peers_connected,
        stats.peers_disconnected
    );
    println!(
        "Pieces:  {} verified · {} failed · {} bytes down / {} up ({} / {} per s)",
        stats.pieces_verified,
        stats.pieces_failed,
        human_bytes(stats.bytes_downloaded),
        human_bytes(stats.bytes_uploaded),
        human_bytes(stats.download_rate_bytes),
        human_bytes(stats.upload_rate_bytes)
    );
    println!(
        "Health:  {} timeouts · {} cancellations · {} verification failures · {} backoffs · {} errors",
        stats.timeouts,
        stats.cancellations,
        stats.verification_failures,
        stats.backoff_events,
        stats.connect_failures + stats.receive_errors + stats.disk_errors
    );
    println!(
        "Locks:   {} written · {} failed · bitmap saves {}",
        stats.lock_written, stats.lock_failed, stats.bitmap_saves
    );
    let metadata = &status.metadata;
    println!(
        "Metadata: {} started · {} succeeded · {} failed · {} · {} pieces · {} parse rejections",
        metadata.fetches_started,
        metadata.fetches_succeeded,
        metadata.fetches_failed,
        human_bytes(metadata.metadata_bytes),
        metadata.parsed_pieces,
        metadata.parse_rejections
    );
    let reachability = &status.reachability;
    println!(
        "Reach:   {} · wide={} · ipv6={} · reason={}",
        if reachability.enabled {
            "enabled"
        } else {
            "disabled"
        },
        reachability.wide,
        reachability.ipv6,
        reachability.reason.as_deref().unwrap_or("none")
    );
    if !reachability.sessions.is_empty() {
        for session in &reachability.sessions {
            println!(
                "  {}  ipv4={}  ipv6={}  external={}",
                session.id,
                session.view.ipv4,
                session.view.ipv6_state,
                if session.view.external_present {
                    "present"
                } else {
                    "none"
                }
            );
        }
    }
    let mapping = &reachability.mapping;
    println!(
        "Mapping: {} add ok / {} failed · {} renew ok / {} failed · {} delete ok / {} failed · {} conflicts",
        mapping.add_succeeded,
        mapping.add_failed,
        mapping.renew_succeeded,
        mapping.renew_failed,
        mapping.delete_succeeded,
        mapping.delete_failed,
        mapping.conflicts
    );
}

fn load_trust_config(cli: &Cli) -> Result<Config> {
    if !cli.config.exists() {
        let result = init::init(&init::InitOptions {
            config_path: cli.config.clone(),
            data_dir: cli.data_dir.clone(),
            name: "Arca".to_string(),
            force: false,
        })?;
        print_init(&result);
        println!("First start complete: Arca is empty and ready.");
    }
    Config::load(&cli.config)
}

fn trust_volume_and_lock(
    config: &Config,
    volume: Option<&str>,
    id: &str,
) -> Result<(String, PathBuf, crate::archive::Lock)> {
    let (volume_id, root) = engine::volume_root(config, volume)?;
    let lock = crate::archive::Lock::load(&root, id)?
        .ok_or_else(|| anyhow::anyhow!("item {id} has no lock (not complete)"))?;
    Ok((volume_id, root, lock))
}

fn load_trust_public_key(path: &Path) -> Result<trust::PublicKey> {
    trust::PublicKey::load_spki_der_file(path).map_err(Into::into)
}

fn print_trust_status(status: &trust::TrustStatus) {
    println!("Item: {}", status.item_id);
    println!("Trust: {}", status.state);
    if let Some(key_id) = &status.key_id {
        println!("Key id: {key_id}");
    }
    if let Some(content_root) = &status.content_root {
        println!("Content root: {content_root}");
    }
    if let Some(signed_at) = &status.signed_at {
        println!("Signed at: {signed_at}");
    }
    if let Some(detail) = &status.detail {
        println!("Detail: {detail}");
    }
}

fn print_item_trust_status(status: &trust::ItemTrustStatus) {
    println!(
        "Item trust state: {} (verified: {}, allowed: {}, blocked: {})",
        status.state, status.verified, status.allowed, status.blocked
    );
    println!(
        "Policy: {} (mode: {}, scope: {})",
        status.reason.as_str(),
        status.mode.as_str(),
        status.scope.as_str()
    );
    if let Some(key_id) = &status.key_id {
        println!("Publisher key id: {key_id}");
    }
    if let Some(content_root) = &status.content_root {
        println!("Content root: {content_root}");
    }
    if let Some(signed_at) = &status.signed_at {
        println!("Signed at: {signed_at}");
    }
    println!(
        "Checked at: {} (source: {})",
        status.checked_at, status.checked_at_source
    );
    if let Some(blocked_at) = &status.blocked_at {
        println!("Blocked at: {blocked_at}");
    }
    if let Some(detail) = &status.detail {
        println!("Policy detail: {detail}");
    }
}

fn trust_checked_now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

fn evaluate_item_status(
    config: &Config,
    root: &Path,
    lock: &crate::archive::Lock,
    verify_disk: bool,
) -> Result<trust::ItemTrustStatus> {
    Ok(trust::evaluate_item_status_for_config(
        config,
        Some(root),
        Some(lock),
        None,
        &lock.id,
        trust::TrustScope::Serving,
        verify_disk,
    ))
}

fn cmd_trust(cli: &Cli, args: &TrustArgs) -> Result<()> {
    match &args.command {
        TrustCommand::Key(args) => cmd_trust_key(cli, args),
        TrustCommand::Sign(args) => cmd_trust_sign(cli, args),
        TrustCommand::Verify(args) => cmd_trust_verify(cli, args),
        TrustCommand::Inspect(args) => cmd_trust_inspect(cli, args),
        TrustCommand::Arcalink(args) => cmd_trust_arcalink(cli, &args.command),
        TrustCommand::Quarantine(args) => cmd_trust_quarantine(cli, &args.command),
        TrustCommand::Recover(args) => cmd_trust_recover(cli, args),
    }
}

fn cmd_trust_quarantine(cli: &Cli, command: &TrustQuarantineCommand) -> Result<()> {
    let config = load_trust_config(cli)?;
    match command {
        TrustQuarantineCommand::List => {
            let store = trust::TrustStore::load(config.state_dir())?;
            if store.is_empty() {
                println!("No quarantined or blocked items.");
                return Ok(());
            }
            for entry in store.entries() {
                println!("Item: {}", entry.item_id);
                println!("  Reason: {}", entry.reason);
                if let Some(key_id) = &entry.key_id {
                    println!("  Key id: {key_id}");
                }
                if let Some(root) = &entry.content_root {
                    println!("  Content root: {root}");
                }
                println!("  Blocked at: {}", entry.recorded_at);
                if let Some(destination) = &entry.destination {
                    println!("  Quarantine path: {destination}");
                } else if let Some(target) = &entry.target {
                    println!("  Target left in place: {target}");
                }
                if let Some(detail) = &entry.detail {
                    println!("  Detail: {detail}");
                }
            }
            Ok(())
        }
    }
}

fn cmd_trust_recover(cli: &Cli, args: &TrustRecoverArgs) -> Result<()> {
    let config = load_trust_config(cli)?;
    match trust::recover_item(config.state_dir(), &args.id, args.restore)? {
        Some(entry) => {
            println!("Recovered item: {}", entry.item_id);
            if args.restore {
                println!("Restore requested from: {:?}", entry.destination);
            }
            Ok(())
        }
        None => bail!("item {} is not blocked by trust quarantine", args.id),
    }
}

fn cmd_trust_key(cli: &Cli, args: &TrustKeyArgs) -> Result<()> {
    match &args.command {
        TrustKeyCommand::Generate(args) => {
            if args.output.exists() && !args.force {
                bail!(
                    "private key already exists: {} (use --force to overwrite)",
                    args.output.display()
                );
            }
            let public_path = args.public_output.clone().unwrap_or_else(|| {
                let mut value = args.output.as_os_str().to_os_string();
                value.push(".spki");
                PathBuf::from(value)
            });
            if public_path == args.output {
                bail!("public key path must differ from the private key path");
            }
            let key = trust::SigningKey::generate()?;
            key.write_private_key_file(&args.output)?;
            if let Some(parent) = public_path.parent() {
                if !parent.as_os_str().is_empty() {
                    std::fs::create_dir_all(parent)?;
                }
            }
            key.public_key().write_spki_der_file(&public_path)?;
            println!("Key id: {}", key.key_id());
            println!(
                "Private key: {} (PKCS#8 PEM, mode 0600 on Unix)",
                args.output.display()
            );
            println!("Public key (SPKI DER): {}", public_path.display());
            println!("Keep the private key outside every archive, backup, log and repository.");
            Ok(())
        }
        TrustKeyCommand::ExportPublic(args) => {
            let key = trust::SigningKey::load_pkcs8_pem_file(&args.key)?;
            if let Some(parent) = args.output.parent() {
                if !parent.as_os_str().is_empty() {
                    std::fs::create_dir_all(parent)?;
                }
            }
            key.public_key().write_spki_der_file(&args.output)?;
            println!("Key id: {}", key.key_id());
            println!("Public key (SPKI DER): {}", args.output.display());
            Ok(())
        }
        TrustKeyCommand::List(args) => cmd_trust_key_list(cli, args),
        TrustKeyCommand::Add(args) => cmd_trust_key_add(cli, args),
        TrustKeyCommand::Revoke(args) => cmd_trust_key_revoke(cli, args),
        TrustKeyCommand::Retire(args) => cmd_trust_key_retire(cli, args),
    }
}

fn trust_key_management_paths(cli: &Cli, keys_file: Option<&Path>) -> Result<(PathBuf, PathBuf)> {
    match Config::load(&cli.config) {
        Ok(config) => Ok((
            keys_file
                .map(Path::to_path_buf)
                .unwrap_or_else(|| config.trust.keys_file.clone()),
            config.state_dir().to_path_buf(),
        )),
        Err(error) => match keys_file {
            Some(path) => {
                let state_dir = cli
                    .config
                    .parent()
                    .filter(|parent| !parent.as_os_str().is_empty())
                    .unwrap_or_else(|| Path::new("."))
                    .join("state");
                Ok((path.to_path_buf(), state_dir))
            }
            None => Err(error.context(
                "cannot load configuration to resolve trust key paths; pass --keys-file to manage a keys file directly",
            )),
        },
    }
}

fn print_key_lifecycle_entry(entry: &trust::KeyLifecycleEntry) {
    println!("Key: {}", entry.key_id);
    println!("  State: {}", entry.state.as_str());
    println!("  Active: {}", if entry.active { "yes" } else { "no" });
    println!("  Overlap: {}", if entry.overlap { "yes" } else { "no" });
    if let Some(name) = &entry.name {
        println!("  Name: {name}");
    }
    if !entry.scopes.is_empty() {
        println!("  Scopes: {}", entry.scopes.join(", "));
    }
    if let Some(not_after) = &entry.not_after {
        println!("  Retires at: {not_after}");
    }
    if let Some(effective) = &entry.revocation_effective {
        println!("  Revoked effective: {effective}");
    }
    if let Some(reason) = &entry.revocation_reason {
        println!("  Revocation reason: {reason}");
    }
}

fn cmd_trust_key_list(cli: &Cli, args: &TrustKeyListArgs) -> Result<()> {
    let (keys_file, _) = trust_key_management_paths(cli, args.keys_file.as_deref())?;
    let entries = trust::list_keys(&keys_file, chrono::Utc::now())
        .map_err(|error| anyhow::anyhow!("cannot read trust keys file: {error}"))?;
    if entries.is_empty() {
        println!("No trusted keys in {}.", keys_file.display());
        return Ok(());
    }
    println!("Trust keys file: {}", keys_file.display());
    for entry in &entries {
        print_key_lifecycle_entry(entry);
    }
    Ok(())
}

fn cmd_trust_key_add(cli: &Cli, args: &TrustKeyAddArgs) -> Result<()> {
    let (keys_file, state_dir) = trust_key_management_paths(cli, args.keys_file.as_deref())?;
    let public_key = trust::PublicKey::load_spki_der_file(&args.public_key)
        .map_err(|error| anyhow::anyhow!("cannot load public key: {error}"))?;
    let mut scopes = Vec::new();
    for raw in &args.scopes {
        let scope = trust::TrustScope::parse_policy_scope(raw).ok_or_else(|| {
            anyhow::anyhow!("invalid scope {raw:?} (allowed: seeding, runner, import)")
        })?;
        scopes.push(scope);
    }
    let entry = trust::add_key(
        &keys_file,
        &public_key,
        args.name.as_deref(),
        &scopes,
        args.not_after.as_deref(),
    )
    .map_err(|error| anyhow::anyhow!("cannot add public key: {error}"))?;
    trust::append_lifecycle_audit(
        &state_dir,
        "key_add",
        None,
        Some(&entry.key_id),
        "key_added",
        None,
        Some(&format!(
            "scopes={:?} not_after={:?} name={:?}",
            entry.scopes, entry.not_after, entry.name
        )),
    )?;
    println!("Trust keys file: {}", keys_file.display());
    print_key_lifecycle_entry(&entry);
    Ok(())
}

fn cmd_trust_key_revoke(cli: &Cli, args: &TrustKeyRevokeArgs) -> Result<()> {
    let (keys_file, state_dir) = trust_key_management_paths(cli, args.keys_file.as_deref())?;
    let entry = trust::revoke_key(
        &keys_file,
        &args.key_id,
        args.effective.as_deref(),
        &args.reason,
    )
    .map_err(|error| anyhow::anyhow!("cannot revoke key: {error}"))?;
    let detail = entry
        .revocation_effective
        .as_deref()
        .map(|effective| format!("effective {effective}"));
    trust::append_lifecycle_audit(
        &state_dir,
        "key_revoke",
        None,
        Some(&entry.key_id),
        &args.reason,
        None,
        detail.as_deref(),
    )?;
    println!("Trust keys file: {}", keys_file.display());
    print_key_lifecycle_entry(&entry);
    Ok(())
}

fn cmd_trust_key_retire(cli: &Cli, args: &TrustKeyRetireArgs) -> Result<()> {
    let (keys_file, state_dir) = trust_key_management_paths(cli, args.keys_file.as_deref())?;
    let entry = trust::retire_key(&keys_file, &args.key_id, args.effective.as_deref())
        .map_err(|error| anyhow::anyhow!("cannot retire key: {error}"))?;
    let detail = entry
        .not_after
        .as_deref()
        .map(|when| format!("retired at {when}"));
    trust::append_lifecycle_audit(
        &state_dir,
        "key_retire",
        None,
        Some(&entry.key_id),
        "retired",
        None,
        detail.as_deref(),
    )?;
    println!("Trust keys file: {}", keys_file.display());
    print_key_lifecycle_entry(&entry);
    Ok(())
}

fn cmd_trust_sign(cli: &Cli, args: &TrustSignArgs) -> Result<()> {
    let config = load_trust_config(cli)?;
    let (volume_id, root, lock) = trust_volume_and_lock(&config, args.volume.as_deref(), &args.id)?;
    let writable = config
        .volume(&volume_id)
        .map(|volume| !volume.read_only)
        .unwrap_or(false);
    if !writable {
        bail!("volume {volume_id} is read-only: refusing to write a trust sidecar");
    }
    let key = trust::SigningKey::load_pkcs8_pem_file(&args.key)?;
    let signed_at = args.signed_at.clone().unwrap_or_else(trust::signed_at_now);
    let replacing = trust::read_lock_sidecar(&root, &lock.id)
        .ok()
        .flatten()
        .is_some();
    let (sidecar, path) = trust::sign_item(
        &root,
        writable,
        &lock,
        &key,
        args.name.as_deref(),
        &signed_at,
    )?;
    trust::append_lifecycle_audit(
        config.state_dir(),
        if replacing { "resign" } else { "sign" },
        Some(&sidecar.item_id),
        Some(&sidecar.publisher.key_id),
        "signed",
        Some(&sidecar.content_root),
        Some(if replacing {
            "re-signed item with a new signature"
        } else {
            "signed item"
        }),
    )?;
    println!("Item: {}", sidecar.item_id);
    println!("Key id: {}", sidecar.publisher.key_id);
    println!("Content root: {}", sidecar.content_root);
    println!("Sidecar: {}", path.display());
    Ok(())
}

fn cmd_trust_verify(cli: &Cli, args: &TrustVerifyArgs) -> Result<()> {
    let config = load_trust_config(cli)?;
    let (_, root, lock) = trust_volume_and_lock(&config, args.volume.as_deref(), &args.id)?;
    let public_key = args
        .public_key
        .as_deref()
        .map(load_trust_public_key)
        .transpose()?;
    let status = trust::lock_trust_status(&root, &lock, public_key.as_ref())?;
    print_trust_status(&status);
    let item_status = evaluate_item_status(&config, &root, &lock, true)?;
    print_item_trust_status(&item_status);
    if item_status.blocked || (item_status.mode.requires_signatures() && !item_status.allowed) {
        bail!(
            "trust policy denied item {}: {}{}",
            lock.id,
            item_status.reason.as_str(),
            item_status
                .detail
                .as_deref()
                .map(|detail| format!(" ({detail})"))
                .unwrap_or_default()
        );
    }
    match status.state {
        trust::TrustState::Unsigned | trust::TrustState::Verified => Ok(()),
        trust::TrustState::Signed => {
            bail!("signed sidecar was not cryptographically verified: pass --public-key")
        }
        trust::TrustState::Mismatch | trust::TrustState::Invalid => bail!(
            "trust verification failed: {}",
            status
                .detail
                .as_deref()
                .unwrap_or("trust status is not verified")
        ),
    }
}

fn cmd_trust_inspect(cli: &Cli, args: &TrustInspectArgs) -> Result<()> {
    let config = load_trust_config(cli)?;
    let (_, root, lock) = trust_volume_and_lock(&config, args.volume.as_deref(), &args.id)?;
    let path = trust::lock_sidecar_path(&root, &lock.id)?;
    println!("Item: {}", lock.id);
    println!("Sidecar: {}", path.display());
    match trust::read_lock_sidecar(&root, &lock.id)? {
        None => {
            println!("Trust: unsigned");
            println!("Sidecar present: no");
        }
        Some(sidecar) => {
            println!("Trust: signed");
            println!("Sidecar present: yes");
            println!("Schema: {}", sidecar.schema);
            println!("Algorithm: {}", sidecar.algorithm);
            println!("Publisher key id: {}", sidecar.publisher.key_id);
            if let Some(name) = &sidecar.publisher.name {
                println!("Publisher name: {name}");
            }
            println!("Content root: {}", sidecar.content_root);
            println!("Signed at: {}", sidecar.payload.signed_at);
            println!("Repo: {}", sidecar.payload.repo);
            println!("Commit: {}", sidecar.payload.commit);
            println!("Revision requested: {}", sidecar.payload.revision_requested);
            println!("Total bytes: {}", sidecar.payload.total_bytes);
            println!("Files: {}", sidecar.payload.files.len());
            match trust::sidecar::validate_lock_sidecar_format(&sidecar) {
                Ok(_) => println!("Format: ok"),
                Err(error) => println!("Format: invalid ({error})"),
            }
            if let Ok(policy) = trust::TrustPolicy::from_config(&config) {
                if let Some(state) = policy
                    .keys()
                    .key_state(&sidecar.publisher.key_id, chrono::Utc::now())
                {
                    println!("Key state: {}", state.as_str());
                } else {
                    println!("Key state: unknown");
                }
            }
        }
    }
    let item_status = evaluate_item_status(&config, &root, &lock, false)?;
    print_item_trust_status(&item_status);
    Ok(())
}

fn cmd_trust_arcalink(cli: &Cli, command: &TrustArcalinkCommand) -> Result<()> {
    match command {
        TrustArcalinkCommand::Create(args) => {
            let config = load_trust_config(cli)?;
            let (_, root, lock) = trust_volume_and_lock(&config, args.volume.as_deref(), &args.id)?;
            let manifest = crate::archive::Manifest::load(&root)?;
            let item = manifest.items.iter().find(|item| item.id == args.id);
            let key = trust::SigningKey::load_pkcs8_pem_file(&args.key)?;
            let signed_at = args.signed_at.clone().unwrap_or_else(trust::signed_at_now);
            let link = trust::build_arcalink_for_item(
                &root,
                &lock,
                item,
                &key,
                args.name.as_deref(),
                &signed_at,
            )?;
            trust::write_arcalink_file(&args.output, &link)?;
            println!("ArcLink: {}", args.output.display());
            println!("Item: {}", link.item_id);
            println!("Key id: {}", link.publisher.key_id);
            println!("Content root: {}", link.content_root);
            println!("Files: {}", link.files.len());
            println!("License: {}", link.license);
            println!("Gated: {}", link.gated);
            println!("Redistributable: {}", link.redistributable);
            println!("Note: an .arcalink is provenance metadata, not redistribution permission.");
            Ok(())
        }
        TrustArcalinkCommand::Verify(args) => {
            let link = trust::read_arcalink_file(&args.file)?;
            let public_key = load_trust_public_key(&args.public_key)?;
            if let Some(id) = &args.id {
                let config = load_trust_config(cli)?;
                let (_, root, lock) = trust_volume_and_lock(&config, args.volume.as_deref(), id)?;
                let content_root =
                    trust::verify_arcalink_for_item(&root, &lock, &public_key, &link)?;
                println!("ArcLink: verified");
                println!("Item: {}", link.item_id);
                println!("Local match: yes");
                println!("Key id: {}", link.publisher.key_id);
                println!("Content root: {content_root}");
            } else {
                let content_root = trust::verify_arcalink(&link, &public_key)?;
                println!("ArcLink: verified");
                println!("Item: {}", link.item_id);
                println!("Key id: {}", link.publisher.key_id);
                println!("Content root: {content_root}");
            }
            println!("License: {}", link.license);
            println!("Gated: {}", link.gated);
            println!("Redistributable: {}", link.redistributable);
            println!("Note: an .arcalink is provenance metadata, not redistribution permission.");
            Ok(())
        }
        TrustArcalinkCommand::Inspect(args) => {
            let link = trust::read_arcalink_file(&args.file)?;
            println!("ArcLink: {}", args.file.display());
            println!("Kind: {}", link.kind);
            println!("Schema: {}", link.schema);
            println!("Item: {}", link.item_id);
            println!("Content root: {}", link.content_root);
            println!("Publisher key id: {}", link.publisher.key_id);
            if let Some(name) = &link.publisher.name {
                println!("Publisher name: {name}");
            }
            println!("Source repo: {}", link.source.repo);
            println!("Source revision: {}", link.source.revision);
            println!("Source URL: {}", link.source.url);
            println!("License: {}", link.license);
            println!("Gated: {}", link.gated);
            println!("Redistributable: {}", link.redistributable);
            println!("Signed at: {}", link.signed_at);
            println!("Algorithm: {}", link.algorithm);
            println!("Files: {}", link.files.len());
            match trust::arcalink::validate_arcalink(&link) {
                Ok(_) => println!("Structure: ok"),
                Err(error) => println!("Structure: invalid ({error})"),
            }
            Ok(())
        }
    }
}

async fn cmd_verify(config: &Config, args: VerifyArgs) -> Result<()> {
    let report = engine::verify(config, &args.id, args.hash, args.volume.as_deref()).await?;
    let trust_root = if args.hash {
        Some(engine::volume_root(config, args.volume.as_deref())?.1)
    } else {
        None
    };
    let trust_key = args
        .trust_public_key
        .as_deref()
        .map(load_trust_public_key)
        .transpose()?;
    for item in &report.items {
        println!(
            "[{}] {}: {} file, {}{}",
            if item.errors.is_empty() {
                "OK"
            } else {
                "ERROR"
            },
            item.id,
            item.files,
            human_bytes(item.bytes),
            if item.hashed { ", SHA256 verified" } else { "" }
        );
        for error in &item.errors {
            println!("  {error}");
        }
        if let Some(root) = &trust_root {
            match crate::archive::Lock::load(root, &item.id) {
                Ok(Some(lock)) => match trust::lock_trust_status(root, &lock, trust_key.as_ref()) {
                    Ok(status) => {
                        let mut line = format!("  trust: {}", status.state);
                        if let Some(key_id) = &status.key_id {
                            line.push_str(&format!(" (key {key_id})"));
                        }
                        if let Some(detail) = &status.detail {
                            line.push_str(&format!(" ({detail})"));
                        }
                        line.push_str(&format!(
                            " [checked {} live, not persisted]",
                            trust_checked_now()
                        ));
                        println!("{line}");
                    }
                    Err(error) => println!("  trust: invalid ({error})"),
                },
                Ok(None) => println!("  trust: unsigned"),
                Err(error) => println!("  trust: invalid ({error})"),
            }
        }
    }
    println!(
        "\nVerify: {} files, {}, {} errors",
        report.files,
        human_bytes(report.bytes),
        report.errors
    );
    if report.errors > 0 {
        std::process::exit(1);
    }
    Ok(())
}

async fn cmd_serve(
    config: Config,
    config_path: &Path,
    args: ServeArgs,
    launcher: bool,
) -> Result<()> {
    let explicit_bind = args.bind.is_some();
    let requested = args.bind.unwrap_or_else(|| config.server.bind.clone());
    let bind = requested.clone();
    let index_data = build(&config)?;
    if let Err(err) = write_cache(&index_data, &config.server.cache) {
        warn!("index cache not written: {err:#}");
    }
    let control_data = control::Control::load(&config)?;

    let token = config.server.token.clone();
    let admin_enabled = config.admin_enabled();
    let admin_token_set = !config.admin_token().is_empty();
    let state_dir = config.state_dir().to_path_buf();
    std::fs::create_dir_all(&state_dir)
        .with_context(|| format!("cannot create {}", state_dir.display()))?;
    let _server_lock = acquire_server_lock(&state_dir)?;
    let listener = match tokio::net::TcpListener::bind(&bind).await {
        Ok(listener) => listener,
        Err(err) if launcher && !explicit_bind && err.kind() == std::io::ErrorKind::AddrInUse => {
            let mut selected = None;
            if let Ok(addr) = requested.parse::<SocketAddr>() {
                let start = addr.port().saturating_add(1);
                for port in start..=addr.port().saturating_add(20) {
                    let candidate = SocketAddr::new(addr.ip(), port);
                    if let Ok(listener) = tokio::net::TcpListener::bind(candidate).await {
                        selected = Some((candidate, listener));
                        break;
                    }
                }
            }
            let Some((candidate, listener)) = selected else {
                return Err(err).with_context(|| format!("cannot listen on {requested}"));
            };
            println!(
                "Port {} is in use (maybe another Arca): using {}.",
                requested, candidate
            );
            listener
        }
        Err(err) => return Err(err).with_context(|| format!("cannot listen on {bind}")),
    };
    let local = listener.local_addr()?;

    // Record the address actually bound, including the launcher's fallback
    // port, so the admin status reports the live endpoint.
    let mut config = config;
    config.server.bind = local.to_string();
    let config = Arc::new(config);

    let index_state = Arc::new(RwLock::new(Arc::new(index_data)));
    let control_state = Arc::new(RwLock::new(control_data));
    let jobs = jobs::JobManager::new(
        config.clone(),
        config_path.to_path_buf(),
        control_state.clone(),
        index_state.clone(),
    );
    jobs.start();
    let shutdown_jobs = jobs.clone();

    let state = AppState {
        config: config.clone(),
        config_path: config_path.to_path_buf(),
        index: index_state,
        control: control_state,
        jobs,
        token: Arc::new(token),
        started: Instant::now(),
        manifest_lock: Arc::new(tokio::sync::Mutex::new(())),
        config_lock: Arc::new(tokio::sync::Mutex::new(())),
    };

    if config.server.refresh_secs > 0 {
        let refresh_state = state.clone();
        let refresh_config = config.clone();
        let secs = config.server.refresh_secs;
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_secs(secs));
            tick.tick().await;
            let mut last_signature = refresh_state.index.read().await.signature();
            loop {
                tick.tick().await;
                match build(&refresh_config) {
                    Ok(new_index) => {
                        let signature = new_index.signature();
                        let count = new_index.items.len();
                        let complete = new_index.complete_count();
                        *refresh_state.index.write().await = Arc::new(new_index);
                        if signature != last_signature {
                            info!("index updated: {count} items, {complete} complete");
                            last_signature = signature;
                        }
                    }
                    Err(err) => warn!("index refresh failed: {err:#}"),
                }
            }
        });
    }

    let index = state.index.read().await.clone();
    let console = std::io::stdin().is_terminal();
    let config_label = if config_path.is_absolute() {
        config_path.to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(config_path)
    };
    println!();
    println!("============================================================");
    println!(
        "  ARCA SERVER {} - the offline ark for AI models",
        env!("CARGO_PKG_VERSION")
    );
    println!("============================================================");
    println!("  Open in browser:  http://{local}");
    if local.ip().is_loopback() {
        println!("  Network:          this PC only (bind {local})");
    } else if let Some(ip) = lan_ip() {
        println!("  Network:          http://{ip}:{}", local.port());
    }
    if admin_enabled {
        println!(
            "  Admin:            http://{local}/#admin ({})",
            if admin_token_set {
                "dedicated token"
            } else {
                "localhost only"
            }
        );
    } else {
        println!("  Admin:            disabled (an admin token is required)");
    }
    println!("  Config:           {}", config_label.display());
    println!("  State:            {}", state_dir.display());
    println!("  Archive:");
    for volume in &index.volumes {
        println!(
            "    {}  {}{}",
            volume.id,
            volume.root,
            if volume.read_only {
                "  (read-only)"
            } else {
                ""
            }
        );
    }
    println!(
        "  Index:            {} items, {} complete, {}",
        index.items.len(),
        index.complete_count(),
        human_bytes(index.total_bytes_complete())
    );
    if state.token.is_empty() {
        println!("  Token:            disabled");
    } else {
        println!("  Token:            enabled (Authorization: Bearer ...)");
    }
    if !local.ip().is_loopback() && state.token.is_empty() {
        warn!(
            "server exposed beyond loopback without a token: set token in arca.toml or ARCA_TOKEN"
        );
    }
    println!();
    if console && launcher {
        println!("  Stop with Ctrl+C or by closing this window.");
    } else {
        println!(
            "  Started as a service or without a console: stop with Ctrl+C or from the service manager."
        );
    }

    axum::serve(
        listener,
        server::router(state).into_make_service_with_connect_info::<std::net::SocketAddr>(),
    )
    .with_graceful_shutdown(shutdown_signal())
    .await
    .context("HTTP server terminated with an error")?;
    let stalled = shutdown_jobs.shutdown(Duration::from_secs(5)).await;
    if !stalled.is_empty() {
        warn!(
            sessions = %stalled.join(", "),
            "sharing sessions did not stop before the shutdown timeout"
        );
    }
    Ok(())
}

fn lan_ip() -> Option<std::net::IpAddr> {
    let socket = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("8.8.8.8:80").ok()?;
    Some(socket.local_addr().ok()?.ip())
}

fn acquire_server_lock(state_dir: &Path) -> Result<std::fs::File> {
    let path = state_dir.join("server.lock");
    let file = std::fs::OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .open(&path)
        .with_context(|| format!("cannot open {}", path.display()))?;
    file.try_lock_exclusive().map_err(|err| {
        anyhow::anyhow!(
            "another Arca instance is already using this configuration ({}): {err}; close the other window or use a different --config",
            path.display()
        )
    })?;
    file.set_len(0).ok();
    let mut handle = &file;
    let _ = writeln!(handle, "pid {}", std::process::id());
    Ok(file)
}

async fn shutdown_signal() {
    shutdown_requested().await;
    info!("shutdown requested");
}

async fn shutdown_requested() {
    #[cfg(unix)]
    {
        let mut terminate =
            match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
                Ok(signal) => signal,
                Err(err) => {
                    warn!("cannot register SIGTERM: {err}");
                    if let Err(err) = tokio::signal::ctrl_c().await {
                        warn!("cannot register Ctrl+C: {err}");
                    }
                    return;
                }
            };
        tokio::select! {
            result = tokio::signal::ctrl_c() => {
                if let Err(err) = result {
                    warn!("cannot register Ctrl+C: {err}");
                }
            }
            _ = terminate.recv() => {}
        }
    }
    #[cfg(not(unix))]
    {
        if let Err(err) = tokio::signal::ctrl_c().await {
            warn!("cannot register Ctrl+C: {err}");
        }
    }
}

#[cfg(test)]
mod trust_cli_tests {
    use super::*;

    #[test]
    fn parses_trust_commands_and_aliases() {
        assert!(matches!(
            Cli::try_parse_from(["arcad", "trust", "key", "generate", "--output", "key.pem"]),
            Ok(Cli {
                command: Some(Command::Trust(TrustArgs {
                    command: TrustCommand::Key(TrustKeyArgs {
                        command: TrustKeyCommand::Generate(_)
                    })
                })),
                ..
            })
        ));
        assert!(matches!(
            Cli::try_parse_from([
                "arcad",
                "trust",
                "key",
                "export-public",
                "--key",
                "key.pem",
                "--output",
                "key.spki"
            ]),
            Ok(Cli {
                command: Some(Command::Trust(TrustArgs {
                    command: TrustCommand::Key(TrustKeyArgs {
                        command: TrustKeyCommand::ExportPublic(_)
                    })
                })),
                ..
            })
        ));
        assert!(matches!(
            Cli::try_parse_from([
                "arcad",
                "trust",
                "sign",
                "demo",
                "--key",
                "key.pem",
                "--name",
                "Publisher"
            ]),
            Ok(Cli {
                command: Some(Command::Trust(TrustArgs {
                    command: TrustCommand::Sign(_)
                })),
                ..
            })
        ));
        assert!(matches!(
            Cli::try_parse_from([
                "arcad",
                "trust",
                "verify",
                "demo",
                "--public-key",
                "key.spki"
            ]),
            Ok(Cli {
                command: Some(Command::Trust(TrustArgs {
                    command: TrustCommand::Verify(_)
                })),
                ..
            })
        ));
        assert!(matches!(
            Cli::try_parse_from(["arcad", "trust", "status", "demo"]),
            Ok(Cli {
                command: Some(Command::Trust(TrustArgs {
                    command: TrustCommand::Inspect(_)
                })),
                ..
            })
        ));
        assert!(matches!(
            Cli::try_parse_from([
                "arcad",
                "trust",
                "arcalink",
                "produce",
                "demo",
                "--key",
                "key.pem",
                "--output",
                "demo.arcalink"
            ]),
            Ok(Cli {
                command: Some(Command::Trust(TrustArgs {
                    command: TrustCommand::Arcalink(TrustArcalinkArgs {
                        command: TrustArcalinkCommand::Create(_)
                    })
                })),
                ..
            })
        ));
        assert!(matches!(
            Cli::try_parse_from([
                "arcad",
                "verify",
                "--hash",
                "--trust-public-key",
                "key.spki"
            ]),
            Ok(Cli {
                command: Some(Command::Verify(VerifyArgs {
                    hash: true,
                    trust_public_key: Some(_),
                    ..
                })),
                ..
            })
        ));
    }

    #[test]
    fn parses_trust_key_lifecycle_commands() {
        assert!(matches!(
            Cli::try_parse_from(["arcad", "trust", "key", "list"]),
            Ok(Cli {
                command: Some(Command::Trust(TrustArgs {
                    command: TrustCommand::Key(TrustKeyArgs {
                        command: TrustKeyCommand::List(_)
                    })
                })),
                ..
            })
        ));
        assert!(matches!(
            Cli::try_parse_from([
                "arcad",
                "trust",
                "key",
                "add",
                "--public-key",
                "publisher.spki",
                "--scopes",
                "seeding,runner,import",
                "--name",
                "Publisher",
                "--not-after",
                "2027-01-01T00:00:00Z"
            ]),
            Ok(Cli {
                command: Some(Command::Trust(TrustArgs {
                    command: TrustCommand::Key(TrustKeyArgs {
                        command: TrustKeyCommand::Add(_)
                    })
                })),
                ..
            })
        ));
        assert!(matches!(
            Cli::try_parse_from([
                "arcad",
                "trust",
                "key",
                "revoke",
                "rsa4096:demo",
                "--reason",
                "compromised"
            ]),
            Ok(Cli {
                command: Some(Command::Trust(TrustArgs {
                    command: TrustCommand::Key(TrustKeyArgs {
                        command: TrustKeyCommand::Revoke(_)
                    })
                })),
                ..
            })
        ));
        assert!(matches!(
            Cli::try_parse_from([
                "arcad",
                "trust",
                "key",
                "retire",
                "rsa4096:demo",
                "--effective",
                "2027-01-01T00:00:00Z"
            ]),
            Ok(Cli {
                command: Some(Command::Trust(TrustArgs {
                    command: TrustCommand::Key(TrustKeyArgs {
                        command: TrustKeyCommand::Retire(_)
                    })
                })),
                ..
            })
        ));
    }

    #[test]
    fn export_public_extracts_spki_without_creating_config() {
        let root = trust::test_support::temp_root("cli-export");
        let private = root.join("publisher.pkey");
        let public = root.join("publisher.spki");
        trust::test_support::test_key()
            .write_private_key_file(&private)
            .unwrap();
        let config = root.join("arca.toml");
        let cli = Cli {
            config: config.clone(),
            data_dir: None,
            command: None,
        };
        cmd_trust(
            &cli,
            &TrustArgs {
                command: TrustCommand::Key(TrustKeyArgs {
                    command: TrustKeyCommand::ExportPublic(TrustKeyExportArgs {
                        key: private,
                        output: public.clone(),
                    }),
                }),
            },
        )
        .unwrap();
        let exported = trust::PublicKey::load_spki_der_file(&public).unwrap();
        assert_eq!(exported.key_id(), trust::test_support::test_key().key_id());
        assert!(!config.exists());
        let _ = std::fs::remove_dir_all(&root);
    }
}
