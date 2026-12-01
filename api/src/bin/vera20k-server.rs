//! The headless game server of the machine API (RFC 0002).
//!
//! ```text
//! vera20k-server --data-dir <game folder> [--port <port>] [--maps-dir <folder>]
//! ```
//!
//! It listens on `ws://127.0.0.1:<port>/veraapi`, prints that address on
//! standard output once it is ready, and runs until a `quit` request. The
//! administrator's token is read from `VERA20K_API_TOKEN`, so it never shows
//! in a process list; without one the server draws a token and prints it.

use std::io::Write as _;
use std::path::PathBuf;
use std::process::ExitCode;

use vera20k_api::server::{Server, ServerConfig};
use vera20k_api::session::{SessionConfig, seat_token};

const USAGE: &str = "usage: vera20k-server --data-dir <game folder> [--port <port>] \
                     [--maps-dir <folder>]\n\
                     \n  --data-dir  the Yuri's Revenge folder (or set RA2_DIR)\
                     \n  --port      loopback port to listen on; 0 or left out takes a free one\
                     \n  --maps-dir  where uploaded maps are kept; left out, a new private folder \
                     under the system's temporary folder, removed when the server stops\
                     \n\nVERA20K_API_TOKEN sets the administrator's token.";

struct Args {
    data_dir: PathBuf,
    port: u16,
    maps_dir: Option<PathBuf>,
}

fn parse_args() -> Result<Args, String> {
    let mut data_dir = std::env::var_os("RA2_DIR").map(PathBuf::from);
    let mut port = 0u16;
    let mut maps_dir = None;
    let mut args = std::env::args_os().skip(1);
    while let Some(flag) = args.next() {
        let mut value = |name: &str| {
            args.next()
                .ok_or_else(|| format!("{name} needs a value\n\n{USAGE}"))
        };
        match flag.to_str() {
            Some("--data-dir") => data_dir = Some(PathBuf::from(value("--data-dir")?)),
            Some("--maps-dir") => maps_dir = Some(PathBuf::from(value("--maps-dir")?)),
            Some("--port") => {
                let text = value("--port")?;
                port = text
                    .to_str()
                    .and_then(|text| text.parse().ok())
                    .ok_or_else(|| format!("--port takes a number from 0 to 65535\n\n{USAGE}"))?;
            }
            Some("--help" | "-h") => return Err(USAGE.to_owned()),
            _ => {
                return Err(format!(
                    "unknown argument {}\n\n{USAGE}",
                    flag.to_string_lossy()
                ));
            }
        }
    }
    let data_dir = data_dir
        .ok_or_else(|| format!("no game folder: pass --data-dir or set RA2_DIR\n\n{USAGE}"))?;
    if !data_dir.is_dir() {
        return Err(format!("{} is not a folder", data_dir.display()));
    }
    Ok(Args {
        data_dir,
        port,
        maps_dir,
    })
}

fn main() -> ExitCode {
    let args = match parse_args() {
        Ok(args) => args,
        Err(message) => {
            eprintln!("{message}");
            return ExitCode::from(2);
        }
    };
    let _ = vera20k_core::util::logging::init_stderr_logger("error");
    vera20k_core::sim::parallel::start_worker_pool();

    let (admin_token, drawn) = match std::env::var("VERA20K_API_TOKEN") {
        Ok(token) if !token.is_empty() => (token, false),
        _ => match seat_token() {
            Ok(token) => (token, true),
            Err(error) => {
                eprintln!("{error}");
                return ExitCode::FAILURE;
            }
        },
    };
    // A folder of this process's own: new (never one another user made in a
    // shared temporary folder), private, and gone with the process.
    let (maps_dir, own_maps_dir) = match args.maps_dir {
        Some(maps_dir) => (maps_dir, false),
        None => match private_folder() {
            Ok(maps_dir) => (maps_dir, true),
            Err(error) => {
                eprintln!(
                    "make a map folder under {}: {error}",
                    std::env::temp_dir().display()
                );
                return ExitCode::FAILURE;
            }
        },
    };
    let server = match Server::bind(ServerConfig {
        port: args.port,
        admin_token: admin_token.clone(),
        session: SessionConfig {
            data_dir: args.data_dir,
            maps_dir: maps_dir.clone(),
        },
    }) {
        Ok(server) => server,
        Err(error) => {
            eprintln!("listen on 127.0.0.1:{}: {error}", args.port);
            if own_maps_dir {
                let _ = std::fs::remove_dir_all(&maps_dir);
            }
            return ExitCode::FAILURE;
        }
    };
    // The lines a launcher reads: the address, then the token only when the
    // server drew it (a launcher that set one already has it).
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "listening {}", server.url());
    if drawn {
        let _ = writeln!(out, "admin-token {admin_token}");
    }
    let _ = out.flush();
    drop(out);
    let quit = server.run();
    if own_maps_dir {
        let _ = std::fs::remove_dir_all(&maps_dir);
    }
    // Anything but an answered `quit` is a failure a launcher should see.
    if quit {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// A new folder under the system's temporary folder that only this user can
/// enter. Its name is random, and creating it fails if it already exists.
fn private_folder() -> std::io::Result<PathBuf> {
    let suffix = seat_token().map_err(std::io::Error::other)?;
    let path = std::env::temp_dir().join(format!("vera20k-server-{suffix}"));
    let mut builder = std::fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(&path)?;
    Ok(path)
}
