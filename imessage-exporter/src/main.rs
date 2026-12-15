#![forbid(unsafe_code)]
#![doc = include_str!("../README.md")]
mod app;
mod exporters;

pub use exporters::{html::HTML, txt::TXT};

use std::{
    process::{Command, ExitCode},
    time::{SystemTime, UNIX_EPOCH},
};

use app::{
    options::{Options, from_command_line},
    runtime::Config,
};

fn main() -> ExitCode {
    // Get args from command line
    let args = from_command_line();
    // Create application options
    let options = Options::from_args(&args);

    // Create app state and start
    match options {
        Ok(options) => {
            // The pinned backup library uses a fixed temporary Manifest.db name.
            // Give each opt-in run its own process-local temp directory without
            // mutating this process's environment or changing upstream defaults.
            if options.thread_names && std::env::var_os("IPHONE_THREAD_EXPORT_CHILD").is_none() {
                return run_isolated(&options.export_path);
            }
            match Config::new(options) {
                Ok(mut app) => {
                    // Resolve the filtered contacts, if provided
                    app.resolve_filtered_handles();

                    if let Err(why) = app.start() {
                        eprintln!("Unable to export: {why}");
                        return ExitCode::FAILURE;
                    }
                    ExitCode::SUCCESS
                }
                Err(why) => {
                    eprintln!("Invalid configuration: {why}");
                    ExitCode::FAILURE
                }
            }
        }
        Err(why) => {
            eprintln!("Invalid command line options: {why}");
            ExitCode::FAILURE
        }
    }
}

fn run_isolated(output: &std::path::Path) -> ExitCode {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let temporary = std::env::temp_dir().join(format!(
        "iphone-thread-export-{}-{nonce}",
        std::process::id()
    ));
    let result = (|| -> std::io::Result<bool> {
        std::fs::create_dir(&temporary)?;
        Ok(Command::new(std::env::current_exe()?)
            .args(std::env::args_os().skip(1))
            .env("TEMP", &temporary)
            .env("TMP", &temporary)
            .env("TMPDIR", &temporary)
            .env("IPHONE_THREAD_EXPORT_CHILD", "1")
            // Inherit the console so rpassword can read a hidden password.
            .status()?
            .success())
    })();
    if temporary.exists()
        && let Err(error) = std::fs::remove_dir_all(&temporary)
    {
        eprintln!(
            "Unable to remove temporary decrypted data at {}: {error}",
            temporary.display()
        );
        return ExitCode::FAILURE;
    }
    match result {
        Ok(true) => {
            if std::env::var_os("IPHONE_THREAD_EXPORT_LAUNCHER").is_none() {
                let partial = output.join("_PARTIAL.txt");
                let finalize = std::fs::write(
                    &partial,
                    "COMPLETE\nSee export-report.txt for the history available in this backup.\n",
                )
                .and_then(|_| std::fs::rename(&partial, output.join("_COMPLETE.txt")));
                if let Err(error) = finalize {
                    eprintln!("Unable to finalize export completion marker: {error}");
                    return ExitCode::FAILURE;
                }
            }
            ExitCode::SUCCESS
        }
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("Unable to start isolated export: {error}");
            ExitCode::FAILURE
        }
    }
}
