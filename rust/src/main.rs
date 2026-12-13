mod catalog;
mod ocr;
mod pictures;
mod scan;
mod server;
mod ui;

use std::{fs, path::PathBuf, process::ExitCode, sync::Arc, thread};

use anyhow::{Context, Result, ensure};
use cap_std::{ambient_authority, fs::Dir};
use clap::Parser;
use tokio::{net::TcpListener, task::spawn_blocking};

use scan::{Scan, Status};

#[derive(Parser)]
#[command(version, about = "Search text in local images.")]
struct Options {
    /// Folder containing the images to index
    image_folder: PathBuf,
    /// Number of parallel OCR workers (default: up to 4)
    #[arg(long, default_value_t = default_workers(), value_parser = clap::value_parser!(u32).range(1..=32))]
    workers: u32,
    /// Longest edge for OCR
    #[arg(long, default_value_t = 2200, value_parser = clap::value_parser!(u32).range(640..=6000))]
    max_edge: u32,
    /// Directory for SQLite indexes
    #[arg(long, default_value = ".qsearch")]
    data_dir: PathBuf,
    /// Local HTTP port (0 selects a free port)
    #[arg(long, default_value_t = 4040)]
    port: u16,
    /// Skip opening the browser
    #[arg(long)]
    no_open: bool,
    /// Scan and exit without starting the browser UI
    #[arg(long)]
    index_only: bool,
}

fn default_workers() -> u32 {
    thread::available_parallelism().map_or(1, |count| {
        (count.get().saturating_sub(1)).clamp(1, 4) as u32
    })
}

#[tokio::main]
async fn main() -> ExitCode {
    match run(Options::parse()).await {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("{error:#}");
            ExitCode::FAILURE
        }
    }
}

async fn run(options: Options) -> Result<bool> {
    let root = options
        .image_folder
        .canonicalize()
        .with_context(|| format!("Open image folder {}", options.image_folder.display()))?;
    ensure!(root.is_dir(), "Pass a directory containing images.");
    fs::create_dir_all(&options.data_dir)?;
    let data = options.data_dir.canonicalize()?;
    let dir = Arc::new(Dir::open_ambient_dir(&root, ambient_authority())?);
    let database = catalog::index_path(&data, &root)?;
    let db = catalog::open(&database)?;
    catalog::initialize(&db)?;
    let status = Status::default();
    let scan = Scan {
        root: root.clone(),
        dir: dir.clone(),
        data,
        database,
        workers: options.workers as usize,
        max_edge: options.max_edge,
    };
    let start_scan = || {
        println!(
            "Scanning {} with up to {} OCR workers",
            root.display(),
            scan.workers
        )
    };
    if options.index_only {
        drop(db);
        start_scan();
        return scan.run(&status);
    }

    let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, options.port))
        .await
        .context("Bind the local QSearch server")?;
    let url = format!("http://127.0.0.1:{}/", listener.local_addr()?.port());
    println!("QSearch is running at {url}");
    if !options.no_open {
        spawn_blocking(move || {
            if webbrowser::open(&url).is_err() {
                eprintln!("Open {url} in your browser.");
            }
        });
    }
    start_scan();
    let scan_status = status.clone();
    tokio::spawn(async move {
        let worker_status = scan_status.clone();
        match spawn_blocking(move || scan.run(&worker_status)).await {
            Ok(Ok(_)) => {}
            Ok(Err(error)) => scan::record_error(&scan_status, error),
            Err(error) => scan::record_error(&scan_status, error.into()),
        }
    });
    server::serve(listener, db, root, dir, status).await?;
    Ok(true)
}
