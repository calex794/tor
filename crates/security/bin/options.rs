use super::{Result, INVALID, READ, WINDOW};
use std::{
    env,
    net::IpAddr,
    path::{Path, PathBuf},
};
use time::OffsetDateTime;
use tor_security::services::input;
use tor_security::services::logs::timestamp;

pub const DEFAULT_DB: &str = "/var/lib/tor-security-geo/ipinfo_lite.mmdb";
pub const HELP: &str = "tor-security report|edge [--minutes N | --hours N | --days N] [--json | --text]
tor-security lookup IP [--file FILE] [--hours N] [--db PATH] [--asn-map PATH]
tor-security history --section https|general --file FILE [--ip IP] [--json]
tor-security legacy [--edge | --show-full-ip] [--minutes N]
tor-security verify-db --db PATH
Window options: --file FILE, repeated --previous FILE, --at RFC3339.
Report/edge use local rotations automatically unless explicit files are supplied.
Text report pairs default SECURITY/EDGE logs; --edge-file FILE pairs custom inputs.
Use --auto-rotate with a custom --file to discover its siblings (report/edge/lookup).
Lookup with a window but without --file reads the default SECURITY logs.
Report, lookup and history use a local --db PATH and optional --asn-map PATH.
Default window: 24 hours (legacy: 15 minutes). Maximum: 7 days (legacy: 1 day).
Exit 1: malformed rows, forwarded denials or paired report mismatch. Exit 2: invalid arguments or unreadable input.";

pub struct Options {
    pub command: String,
    pub edge: bool,
    pub full: bool,
    pub json: bool,
    pub db: PathBuf,
    pub network: Option<PathBuf>,
    pub ip: Option<IpAddr>,
    pub https: bool,
    pub paths: Vec<PathBuf>,
    pub paired_edge: Option<Vec<PathBuf>>,
    pub end: OffsetDateTime,
    pub minutes: u32,
}

pub fn parse() -> Result<Options> {
    let mut args = env::args().skip(1).peekable();
    let command = if args.peek().is_some_and(|s| !s.starts_with('-')) {
        args.next().ok_or(INVALID)?
    } else {
        "legacy".to_owned()
    };
    let name = command.as_str();
    if !matches!(
        name,
        "legacy" | "lookup" | "verify-db" | "report" | "edge" | "history"
    ) {
        return Err(INVALID);
    }
    let legacy = name == "legacy";
    let history = name == "history";
    let windowed = matches!(name, "legacy" | "lookup" | "report" | "edge");
    let with_geo = matches!(name, "lookup" | "report" | "history");
    let mut ip = if name == "lookup" {
        Some(args.next().ok_or(INVALID)?.parse().map_err(|_| INVALID)?)
    } else {
        None
    };
    let mut edge = name == "edge";
    let mut full = false;
    let mut json = legacy
        || name == "lookup"
        || history
        || !std::io::IsTerminal::is_terminal(&std::io::stdout());
    let mut format_given = false;
    let mut edge_file = None;
    let mut db = None;
    let mut network = None;
    let mut file = None;
    let mut paths = Vec::new();
    let mut auto_rotate = false;
    let mut minutes = None;
    let mut end = None;
    let mut https = None;
    while let Some(flag) = args.next() {
        let mut next = || args.next().ok_or(INVALID);
        match flag.as_str() {
            "--edge" if legacy => edge = true,
            "--show-full-ip" if legacy => full = true,
            "--json" if name != "verify-db" && !format_given => {
                json = true;
                format_given = true;
            }
            "--text" if matches!(name, "report" | "edge") && !format_given => {
                json = false;
                format_given = true;
            }
            "--edge-file" if name == "report" && edge_file.is_none() => {
                edge_file = Some(PathBuf::from(next()?))
            }
            "--file" if name != "verify-db" && file.is_none() => {
                file = Some(PathBuf::from(next()?))
            }
            "--previous" if windowed && paths.len() < 31 => paths.push(PathBuf::from(next()?)),
            "--auto-rotate" if windowed && !legacy && !auto_rotate => auto_rotate = true,
            "--at" if windowed && end.is_none() => end = Some(timestamp(&next()?).ok_or(WINDOW)?),
            "--minutes" | "--hours" | "--days" if windowed && minutes.is_none() => {
                let unit = match flag.as_str() {
                    "--minutes" => 1,
                    "--hours" if !legacy => 60,
                    "--days" if !legacy => 1440,
                    _ => return Err(INVALID),
                };
                let n = next()?
                    .parse::<u32>()
                    .map_err(|_| WINDOW)?
                    .checked_mul(unit)
                    .ok_or(WINDOW)?;
                if n == 0 || n > if legacy { 1440 } else { 10080 } {
                    return Err(WINDOW);
                }
                minutes = Some(n);
            }
            "--section" if history && https.is_none() => {
                https = Some(match next()?.as_str() {
                    "https" => true,
                    "general" => false,
                    _ => return Err(INVALID),
                })
            }
            "--ip" if history && ip.is_none() => ip = Some(next()?.parse().map_err(|_| INVALID)?),
            "--db" if (with_geo || name == "verify-db") && db.is_none() => {
                db = Some(PathBuf::from(next()?))
            }
            "--asn-map" if with_geo && network.is_none() => network = Some(PathBuf::from(next()?)),
            _ => return Err(INVALID),
        }
    }
    if edge && full
        || name == "verify-db" && db.is_none()
        || history && (file.is_none() || https.is_none())
        || edge_file.is_some() && json
        || auto_rotate && !paths.is_empty()
        || name == "lookup" && file.is_none() && !paths.is_empty()
    {
        return Err(INVALID);
    }
    let default_window =
        windowed && (name != "lookup" || end.is_some() || minutes.is_some() || auto_rotate);
    let discover = auto_rotate || (!legacy && file.is_none() && paths.is_empty() && default_window);
    let paired_edge = if name == "report" && !json {
        if let Some(path) = edge_file {
            Some(if auto_rotate {
                input::rotated(&path).map_err(|_| READ)?
            } else {
                vec![path]
            })
        } else if file.is_none() && paths.is_empty() {
            Some(input::rotated(Path::new("/var/log/nginx/tor-edge.log")).map_err(|_| READ)?)
        } else {
            None
        }
    } else {
        None
    };
    let path = file.or_else(|| {
        default_window.then(|| {
            PathBuf::from(if edge {
                "/var/log/nginx/tor-edge.log"
            } else {
                "/var/log/nginx/tor-security.log"
            })
        })
    });
    if let Some(path) = path {
        if discover {
            paths = input::rotated(&path).map_err(|_| READ)?;
        } else {
            paths.push(path);
        }
    }
    Ok(Options {
        command,
        edge,
        full,
        json,
        db: db.unwrap_or_else(|| DEFAULT_DB.into()),
        network,
        ip,
        paths,
        paired_edge,
        https: https.unwrap_or(false),
        end: end.unwrap_or_else(|| {
            let now = OffsetDateTime::now_utc();
            now.replace_microsecond(now.microsecond()).unwrap_or(now)
        }),
        minutes: minutes.unwrap_or(if legacy { 15 } else { 1440 }),
    })
}
