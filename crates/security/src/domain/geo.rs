use maxminddb::Reader;
use serde::{Deserialize, Serialize};
use std::{fs::File, io::Read, net::IpAddr, path::Path};

const MAX_DB_BYTES: u64 = 96 * 1024 * 1024;

#[derive(Deserialize, Default, Debug, Serialize)]
#[serde(default)]
pub struct Location {
    pub country_code: Option<String>,
    pub country: Option<String>,
    pub continent_code: Option<String>,
    pub continent: Option<String>,
    #[serde(deserialize_with = "asn")]
    pub asn: Option<u32>,
    #[serde(rename(deserialize = "as_name"))]
    pub organization: Option<String>,
}

fn asn<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<u32>, D::Error> {
    let value = Option::<String>::deserialize(d)?;
    Ok(value
        .and_then(|s| s.strip_prefix("AS").unwrap_or(&s).parse().ok())
        .filter(|v| *v > 0))
}

pub struct Geo(Reader<Vec<u8>>);

impl Geo {
    pub fn open(path: &Path) -> Result<Self, &'static str> {
        let file = File::open(path).map_err(|_| "database unavailable")?;
        let size = file.metadata().map_err(|_| "invalid database")?.len();
        if !(1..=MAX_DB_BYTES).contains(&size) {
            return Err("invalid size");
        }
        let mut bytes = Vec::with_capacity(size as usize);
        file.take(size)
            .read_to_end(&mut bytes)
            .map_err(|_| "incomplete database")?;
        let db = Reader::from_source(bytes).map_err(|_| "invalid database")?;
        let meta = db.metadata();
        let kind = meta.database_type.to_ascii_lowercase();
        if !kind.contains("ipinfo")
            || !kind.contains("lite")
            || kind.contains("sample")
            || meta.ip_version != 6
            || meta.build_epoch == 0
        {
            return Err("expected IPinfo Lite IPv4 + IPv6");
        }
        let geo = Self(db);
        for address in ["1.1.1.1", "2001:4860:4860::8888"] {
            let item = geo
                .lookup(address.parse().expect("fixed probe"))?
                .ok_or("missing network")?;
            if !item.country_code.as_ref().is_some_and(|s| s.len() == 2)
                || !item.continent_code.as_ref().is_some_and(|s| s.len() == 2)
                || item.asn.is_none()
                || item.organization.as_deref().is_none_or(str::is_empty)
            {
                return Err("incompatible database schema");
            }
        }
        Ok(geo)
    }
    pub fn verify(&self) -> Result<(), &'static str> {
        self.0.verify().map_err(|_| "database verification failed")
    }
    pub fn version(&self) -> u64 {
        self.0.metadata().build_epoch
    }
    pub fn lookup(&self, ip: IpAddr) -> Result<Option<Location>, &'static str> {
        self.0
            .lookup(ip.to_canonical())
            .and_then(|r| r.decode())
            .map_err(|_| "lookup failed")
    }
}
