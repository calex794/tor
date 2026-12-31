#![forbid(unsafe_code)]
use serde::Serialize;
use serde_json::json;
use std::{
    env, fs,
    io::{self, Write},
    path::Path,
    process::ExitCode,
};

use tor_security::{
    domain::{Geo, Networks},
    services::{
        input,
        report::{Edge, Security},
        window::Window,
    },
};

mod dashboard;
mod display;
mod errors;
mod options;
use options::{parse, Options, HELP};
use tor_security::{
    domain::Evidence,
    services::{
        history::History,
        intelligence::{percent, Intelligence},
        selected::Selected,
    },
};

const INVALID: &str = "TOR_SECURITY_REPORT_INVALID_ARGUMENT";
const WINDOW: &str = "TOR_SECURITY_REPORT_INVALID_WINDOW";
const READ: &str = "TOR_SECURITY_REPORT_CANNOT_READ_LOG";
type Result<T> = std::result::Result<T, &'static str>;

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
    if o.command == "history" || o.command == "lookup" || o.command == "report" {
        return analyze(&o);
    }
    let window = Window::new(o.end, o.minutes, o.paths.len()).ok_or(WINDOW)?;
    if o.edge {
        let mut edge = Edge::new(window);
        if o.command == "edge" {
            edge = edge.with_effect();
        }
        input::files(&o.paths, |line| edge.ingest(line)).map_err(|_| READ)?;
        let result = edge.finish();
        let warn = result.summary.invalid_lines > 0 || result.forwarded_denials > 0;
        if o.json {
            emit(&result, warn)
        } else {
            display::edge(&result, warn)
        }
    } else {
        let mut security = Security::new(window, o.full);
        input::files(&o.paths, |line| security.ingest(line)).map_err(|_| READ)?;
        let result = security.finish();
        emit(&result, result.summary.invalid_lines > 0)
    }
}
fn main() -> ExitCode {
    if env::args_os().len() == 2
        && env::args_os()
            .nth(1)
            .is_some_and(|s| s == "dashboard-export")
    {
        return match dashboard::run() {
            Ok(()) => ExitCode::SUCCESS,
            Err(_) => {
                eprintln!("TOR_SECURITY_DASHBOARD_UNAVAILABLE");
                ExitCode::FAILURE
            }
        };
    }
    if env::args_os().len() == 2 && env::args_os().nth(1).is_some_and(|s| s == "page-errors") {
        return match errors::run() {
            Ok(()) => ExitCode::SUCCESS,
            Err(_) => {
                eprintln!("TOR_PAGE_ERRORS_UNAVAILABLE");
                ExitCode::FAILURE
            }
        };
    }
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

fn analyze(o: &Options) -> Result<bool> {
    let mut db = Geo::open(&o.db).ok();
    let mut previous = false;
    if db.is_none() && o.db.file_name() == Path::new("ipinfo_lite.mmdb").file_name() {
        db = Geo::open(&o.db.with_file_name("ipinfo_lite.previous.mmdb")).ok();
        previous = db.is_some();
    }
    let networks = networks(o)?;
    let detail = |evidence: Option<Evidence>| {
        let lookup =
            o.ip.zip(db.as_ref())
                .map(|(ip, db)| db.lookup(ip))
                .transpose();
        let state = if db.is_none() {
            "unavailable"
        } else if lookup.is_err() {
            "lookup_error"
        } else if previous {
            "previous"
        } else {
            "available"
        };
        let location = lookup.ok().flatten().flatten();
        let network = networks.classify(location.as_ref().and_then(|l| l.asn));
        json!({
            "geo":location,"geo_state":state,"db_epoch":db.as_ref().map(Geo::version),
            "network_estimate":network,"source":"https://ipinfo.io",
            "observed":evidence,"behavior":evidence.unwrap_or_default().classify(),
            "http_404_percent":evidence.and_then(|e|percent(e.http_404,e.requests))
        })
    };
    if o.command == "history" {
        let mut history = History::new(o.https);
        input::files(&o.paths, |line| history.ingest(line)).map_err(|_| READ)?;
        let selected = o.ip.and_then(|ip| history.get(ip));
        let mut result = history
            .finish(db.as_ref(), &networks)
            .ok_or("TOR_SECURITY_INVALID_HISTORY")?;
        if previous {
            result.geo_state = "previous";
        }
        let warn = result.unparsed.unwrap_or_default() > 0;
        if o.ip.is_some() {
            return emit(&detail(selected), warn);
        }
        return emit(&result, warn);
    }
    if o.paths.is_empty() {
        return emit(&detail(None), false);
    }
    let window = Window::new(o.end, o.minutes, o.paths.len()).ok_or(WINDOW)?;
    if let Some(ip) = o.ip {
        let mut selected = Selected::new(window, ip);
        input::files(&o.paths, |line| selected.ingest(line)).map_err(|_| READ)?;
        let (evidence, summary) = selected.finish();
        let data = detail(Some(evidence));
        return emit(
            &json!({"selected":data,"window_all_sources":summary}),
            summary.invalid_lines > 0,
        );
    }
    let mut analysis = Intelligence::new(window, db.as_ref(), &networks);
    input::files(&o.paths, |line| analysis.ingest(line)).map_err(|_| READ)?;
    let mut report = analysis.finish();
    if previous {
        report.geo_state = "previous";
    }
    let warn = report.summary.invalid_lines > 0;
    if o.json {
        emit(&report, warn)
    } else if let Some(paths) = &o.paired_edge {
        let window = Window::new(o.end, o.minutes, paths.len()).ok_or(WINDOW)?;
        let mut edge = Edge::new(window).with_effect();
        if input::files(paths, |line| edge.ingest(line)).is_err() {
            display::report(&report, warn)?;
            return Err("TOR_SECURITY_REPORT_CANNOT_READ_EDGE_LOG");
        }
        let edge = edge.finish();
        display::combined(&report, &edge, warn)
    } else {
        display::report(&report, warn)
    }
}
