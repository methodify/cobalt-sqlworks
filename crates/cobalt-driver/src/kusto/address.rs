//! Where a Kusto cluster is, and whether a sign-in may be sent there.

use crate::{DriverError, Result};

/// The clusters a Microsoft Entra token for Kusto is meant for. A token goes nowhere else: an
/// address typed wrong, or one from a shared connection file, could belong to anyone.
const TRUSTED: &[&str] = &[".kusto.windows.net", ".kustomfa.windows.net", ".kusto.fabric.microsoft.com", ".kusto.data.microsoft.com", ".kusto.azuresynapse.net"];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Address {
    /// `https://host[:port]`, without a path.
    pub base: String,
    pub host: String,
    /// From `https://host/database`, the form other tools show.
    pub database: Option<String>,
    pub loopback: bool,
}

impl Address {
    /// `https://host`, `host`, or either with `/database`.
    pub fn parse(text: &str) -> Result<Self> {
        let text = text.trim();
        if text.is_empty() {
            return Err(DriverError::Connect("Enter the cluster's address, such as https://mycluster.westeurope.kusto.windows.net.".into()));
        }
        let bad = || DriverError::Connect(format!("{text} isn't the address of a cluster. It looks like https://mycluster.westeurope.kusto.windows.net."));
        let full = if text.contains("://") { text.to_string() } else { format!("https://{text}") };
        let url = reqwest::Url::parse(&full).map_err(|_| bad())?;
        let host = url.host_str().filter(|h| !h.is_empty()).ok_or_else(bad)?.to_ascii_lowercase();
        // a user name in the address is a way to make a host look like another one
        if !matches!(url.scheme(), "https" | "http") || !url.username().is_empty() || url.password().is_some() {
            return Err(bad());
        }
        let loopback = matches!(host.as_str(), "localhost" | "127.0.0.1" | "[::1]");
        if url.scheme() == "http" && !loopback {
            return Err(DriverError::Connect("The address of a cluster starts with https://. Only an emulator on this computer can use http://.".into()));
        }
        let database = url.path_segments().and_then(|mut s| s.next().map(decode)).filter(|d| !d.trim().is_empty());
        let port = url.port().map(|p| format!(":{p}")).unwrap_or_default();
        Ok(Self { base: format!("{}://{host}{port}", url.scheme()), host, database, loopback })
    }

    /// Whether a token for Kusto may be sent to this address.
    pub fn takes_token(&self) -> bool {
        self.loopback || TRUSTED.iter().any(|t| self.host.ends_with(t) && self.host.len() > t.len())
    }
}

/// `%20` and the like in a path segment.
fn decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = (b[i] == b'%').then(|| b.get(i + 1..i + 3)).flatten().and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok());
        match hex {
            Some(v) => {
                out.push(v);
                i += 3;
            }
            None => {
                out.push(b[i]);
                i += 1;
            }
        }
    }
    String::from_utf8(out).unwrap_or_else(|_| s.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses() {
        let a = Address::parse(" MyCluster.westeurope.kusto.windows.net ").unwrap();
        assert_eq!((a.base.as_str(), a.database.clone(), a.takes_token()), ("https://mycluster.westeurope.kusto.windows.net", None, true));
        let a = Address::parse("https://x-1.z6.kusto.fabric.microsoft.com/My%20Db?query=1").unwrap();
        assert_eq!((a.base.as_str(), a.database.as_deref()), ("https://x-1.z6.kusto.fabric.microsoft.com", Some("My Db")));
        let a = Address::parse("http://localhost:8080/").unwrap();
        assert!(a.loopback && a.takes_token() && a.base == "http://localhost:8080" && a.database.is_none());
    }

    #[test]
    fn a_token_stays_with_kusto() {
        for no in ["https://example.com", "https://kusto.windows.net.example.com", "https://notkusto.windows.net", "https://x.datawarehouse.fabric.microsoft.com"] {
            assert!(!Address::parse(no).unwrap().takes_token(), "{no}");
        }
        for bad in ["", "http://x.kusto.windows.net", "ftp://x.kusto.windows.net", "https://x.kusto.windows.net@example.com", "https://"] {
            assert!(Address::parse(bad).is_err(), "{bad}");
        }
    }
}
