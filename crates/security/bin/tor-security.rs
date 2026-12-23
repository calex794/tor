#![forbid(unsafe_code)]
use serde::Serialize;
use serde_json::json;
use std::{
    env, fs,
    io::{self, Write},
    net::IpAddr,
    path::PathBuf,
    process::ExitCode,
};
use time::OffsetDateTime;
use tor_security::{
    domain::{Geo, Networks},
    services::{
        input,
        logs::timestamp,
        report::{Edge, Security},
        window::Window,
    },
};

const HELP:&str="tor-security legacy [--edge | --show-full-ip] [--file FILE] [--previous FILE] [--minutes N] [--at RFC3339]
tor-security lookup IP [--db PATH] [--asn-map PATH]
tor-security verify-db --db PATH
Exit 1: malformed rows or forwarded denials. Exit 2: invalid arguments or unreadable input.";
const INVALID: &str = "TOR_SECURITY_REPORT_INVALID_ARGUMENT";
const WINDOW: &str = "TOR_SECURITY_REPORT_INVALID_WINDOW";
const READ: &str = "TOR_SECURITY_REPORT_CANNOT_READ_LOG";
const DEFAULT_DB: &str = "/var/lib/tor-security-geo/ipinfo_lite.mmdb";
type Result<T> = std::result::Result<T, &'static str>;

struct Options {
    command: String,
    edge: bool,
    full: bool,
    db: PathBuf,
    network: Option<PathBuf>,
    ip: Option<IpAddr>,
    paths: Vec<PathBuf>,
    end: OffsetDateTime,
    minutes: u32,
}
fn parse() -> Result<Options> {
    let mut args = env::args().skip(1).peekable();
    let command = if args.peek().is_some_and(|s| !s.starts_with('-')) {
        args.next().ok_or(INVALID)?
    } else {
        "legacy".to_owned()
    };
    let ip = if command == "lookup" {
        Some(args.next().ok_or(INVALID)?.parse().map_err(|_| INVALID)?)
    } else {
        None
    };
    let mut edge = false;
    let mut full = false;
    let mut db = None;
    let mut network = None;
    let mut file = None;
    let mut paths = Vec::new();
    let mut minutes = None;
    let mut end = None;
    let legacy = command == "legacy";
    if !matches!(command.as_str(), "legacy" | "lookup" | "verify-db") {
        return Err(INVALID);
    }
    while let Some(flag) = args.next() {
        let mut next = || args.next().ok_or(INVALID);
        match flag.as_str() {
            "--edge" if legacy => edge = true,
            "--show-full-ip" if legacy => full = true,
            "--file" if legacy && file.is_none() => file = Some(PathBuf::from(next()?)),
            "--previous" if legacy && paths.len() < 31 => paths.push(PathBuf::from(next()?)),
            "--at" if legacy && end.is_none() => end = Some(timestamp(&next()?).ok_or(WINDOW)?),
            "--minutes" if legacy && minutes.is_none() => {
                let n = next()?.parse::<u32>().map_err(|_| WINDOW)?;
                if !(1..=1440).contains(&n) {
                    return Err(WINDOW);
                }
                minutes = Some(n);
            }
            "--db" if !legacy && db.is_none() => db = Some(PathBuf::from(next()?)),
            "--asn-map" if ip.is_some() && network.is_none() => {
                network = Some(PathBuf::from(next()?))
            }
            _ => return Err(INVALID),
        }
    }
    if edge && full || command == "verify-db" && db.is_none() {
        return Err(INVALID);
    }
    if legacy {
        paths.push(file.unwrap_or_else(|| {
            PathBuf::from(if edge {
                "/var/log/nginx/tor-edge.log"
            } else {
                "/var/log/nginx/tor-security.log"
            })
        }));
    }
    Ok(Options {
        command,
        edge,
        full,
        db: db.unwrap_or_else(|| DEFAULT_DB.into()),
        network,
        ip,
        paths,
        end: end.unwrap_or_else(|| {
            let now = OffsetDateTime::now_utc();
            now.replace_microsecond(now.microsecond()).unwrap_or(now)
        }),
        minutes: minutes.unwrap_or(15),
    })
}
fn emit(value: &impl Serialize, warn: bool) -> Result<bool> {
    let mut writer = io::BufWriter::new(io::stdout().lock());
    serde_json::to_writer_pretty(&mut writer, value).map_err(|_| "TOR_SECURITY_WRITE_FAILED")?;
    writeln!(writer)
        .and_then(|_| writer.flush())
        .map_err(|_| "TOR_SECURITY_WRITE_FAILED")?;
    Ok(warn)
}
fn networks(o: &Options) -> Result<Networks> {
    if let Some(path) = &o.network {
        let err = "TOR_SECURITY_INVALID_NETWORKS";
        if fs::metadata(path).map_err(|_| err)?.len() > 128 * 1024 {
            return Err(err);
        }
        Networks::parse(&fs::read_to_string(path).map_err(|_| err)?).map_err(|_| err)
    } else {
        Ok(Networks::default())
    }
}
fn run(o: Options) -> Result<bool> {
    if o.command == "verify-db" {
        let db = Geo::open(&o.db)?;
        db.verify()?;
        return emit(&db.version(), false);
    }
    if let Some(ip) = o.ip {
        let db = Geo::open(&o.db).ok();
        let loc = db.as_ref().map(|g| g.lookup(ip)).transpose()?.flatten();
        let network = networks(&o)?.classify(loc.as_ref().and_then(|l| l.asn));
        return emit(
            &json!({"geo":loc,"db_epoch":db.as_ref().map(Geo::version),
            "network_estimate":network,"source":"https://ipinfo.io"}),
            false,
        );
    }
    let window = Window::new(o.end, o.minutes, o.paths.len()).ok_or(WINDOW)?;
    if o.edge {
        let mut edge = Edge::new(window);
        input::files(&o.paths, |line| edge.ingest(line)).map_err(|_| READ)?;
        let result = edge.finish();
        emit(
            &result,
            result.summary.invalid_lines > 0 || result.forwarded_denials > 0,
        )
    } else {
        let mut security = Security::new(window, o.full);
        input::files(&o.paths, |line| security.ingest(line)).map_err(|_| READ)?;
        let result = security.finish();
        emit(&result, result.summary.invalid_lines > 0)
    }
}
fn main() -> ExitCode {
    if env::args_os().skip(1).any(|s| s == "--help" || s == "-h") {
        println!("{HELP}");
        return ExitCode::SUCCESS;
    }
    if env::args_os().any(|s| s.to_str().is_none()) {
        eprintln!("{INVALID}");
        return ExitCode::from(2);
    }
    match parse().and_then(run) {
        Ok(warn) => ExitCode::from(u8::from(warn)),
        Err(err) => {
            eprintln!("{err}");
            ExitCode::from(2)
        }
    }
}
