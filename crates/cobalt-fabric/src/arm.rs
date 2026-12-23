//! Azure Resource Manager: the subscriptions, Azure SQL servers and databases an account can see,
//! and one write, a server firewall rule. The caller brings the bearer token (audience
//! `https://management.azure.com`).

use crate::client::{FabricError, Result};
use serde::Deserialize;
use std::net::Ipv4Addr;
use std::time::Duration;

pub const ARM_BASE: &str = "https://management.azure.com";
const SUBSCRIPTIONS_API: &str = "2022-12-01";
const SQL_API: &str = "2021-11-01";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Subscription {
    pub id: String,
    pub name: String,
    pub tenant_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AzureSqlServer {
    /// The ARM id: `/subscriptions/…/resourceGroups/…/providers/Microsoft.Sql/servers/…`.
    pub id: String,
    pub name: String,
    pub location: String,
    /// `name.database.windows.net`.
    pub host: String,
}

impl AzureSqlServer {
    pub fn resource_group(&self) -> &str {
        let mut parts = self.id.split('/');
        parts.by_ref().find(|p| p.eq_ignore_ascii_case("resourceGroups"));
        parts.next().unwrap_or("")
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AzureSqlDatabase {
    pub name: String,
    /// The service tier, such as `GeneralPurpose`.
    pub tier: String,
    /// `Online`, `Paused`, …
    pub status: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Page<T> {
    #[serde(default = "Vec::new")]
    value: Vec<T>,
    #[serde(default)]
    next_link: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WireSubscription {
    subscription_id: String,
    #[serde(default)]
    display_name: String,
    tenant_id: Option<String>,
    #[serde(default)]
    state: String,
}

#[derive(Deserialize)]
struct Wire<P> {
    #[serde(default)]
    id: String,
    name: String,
    #[serde(default)]
    location: String,
    #[serde(default)]
    sku: Option<WireSku>,
    properties: Option<P>,
}

#[derive(Deserialize)]
struct WireSku {
    #[serde(default)]
    tier: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ServerProps {
    fully_qualified_domain_name: Option<String>,
}

#[derive(Deserialize)]
struct DatabaseProps {
    status: Option<String>,
}

pub struct ArmClient {
    http: reqwest::Client,
    base: String,
    token: String,
}

impl ArmClient {
    pub fn new(token: impl Into<String>) -> Self {
        Self::with_base(ARM_BASE, token)
    }

    pub fn with_base(base: impl Into<String>, token: impl Into<String>) -> Self {
        let http = reqwest::Client::builder().user_agent(concat!("cobalt-sqlworks/", env!("CARGO_PKG_VERSION"))).timeout(Duration::from_secs(30)).build().expect("reqwest client");
        Self { http, base: base.into().trim_end_matches('/').to_string(), token: token.into() }
    }

    async fn send(&self, req: reqwest::RequestBuilder) -> Result<reqwest::Response> {
        let resp = req.bearer_auth(&self.token).header("Accept", "application/json").send().await?;
        let status = resp.status().as_u16();
        if resp.status().is_success() {
            return Ok(resp);
        }
        if status == 429 {
            let retry_after = resp.headers().get("Retry-After").and_then(|v| v.to_str().ok()).and_then(|s| s.parse().ok()).unwrap_or(10);
            return Err(FabricError::Throttled { retry_after });
        }
        let body: serde_json::Value = resp.json().await.unwrap_or_default();
        let text = |k: &str| body["error"][k].as_str().unwrap_or("").to_string();
        Err(FabricError::Api { status, code: text("code"), message: text("message") })
    }

    async fn list<T: serde::de::DeserializeOwned>(&self, path: &str) -> Result<Vec<T>> {
        let mut url = format!("{}{path}", self.base);
        let mut out = Vec::new();
        loop {
            let page: Page<T> = self.send(self.http.get(&url)).await?.json().await.map_err(|e| FabricError::Decode(e.to_string()))?;
            out.extend(page.value);
            match page.next_link.filter(|n| !n.is_empty()) {
                // the token goes to no other host than the one it was made for
                Some(n) if n.starts_with(&format!("{}/", self.base)) => url = n,
                Some(_) => return Err(FabricError::Decode("the next page is on another host".into())),
                None => return Ok(out),
            }
        }
    }

    /// The enabled subscriptions, by name.
    pub async fn subscriptions(&self) -> Result<Vec<Subscription>> {
        let mut v: Vec<Subscription> = self
            .list::<WireSubscription>(&format!("/subscriptions?api-version={SUBSCRIPTIONS_API}"))
            .await?
            .into_iter()
            .filter(|s| !matches!(s.state.as_str(), "Disabled" | "Deleted"))
            .map(|s| Subscription { name: if s.display_name.is_empty() { s.subscription_id.clone() } else { s.display_name }, id: s.subscription_id, tenant_id: s.tenant_id })
            .collect();
        v.sort_by_key(|s| s.name.to_lowercase());
        Ok(v)
    }

    pub async fn servers(&self, subscription: &str) -> Result<Vec<AzureSqlServer>> {
        let mut v: Vec<AzureSqlServer> = self
            .list::<Wire<ServerProps>>(&format!("/subscriptions/{subscription}/providers/Microsoft.Sql/servers?api-version={SQL_API}"))
            .await?
            .into_iter()
            .map(|s| AzureSqlServer { host: s.properties.and_then(|p| p.fully_qualified_domain_name).unwrap_or_else(|| format!("{}.database.windows.net", s.name)), id: s.id, name: s.name, location: s.location })
            .collect();
        v.sort_by_key(|s| s.name.to_lowercase());
        Ok(v)
    }

    /// The databases of a server, without `master`.
    pub async fn databases(&self, server_id: &str) -> Result<Vec<AzureSqlDatabase>> {
        let mut v: Vec<AzureSqlDatabase> = self
            .list::<Wire<DatabaseProps>>(&format!("{server_id}/databases?api-version={SQL_API}"))
            .await?
            .into_iter()
            .filter(|d| d.name != "master")
            .map(|d| AzureSqlDatabase { tier: d.sku.and_then(|s| s.tier).unwrap_or_default(), status: d.properties.and_then(|p| p.status).unwrap_or_default(), name: d.name })
            .collect();
        v.sort_by_key(|d| d.name.to_lowercase());
        Ok(v)
    }

    /// Let one address through a server's firewall. The rule is named after the address, so doing
    /// it again changes nothing. Returns the rule's name.
    pub async fn allow_address(&self, server_id: &str, ip: Ipv4Addr) -> Result<String> {
        let name = rule_name(ip);
        let url = format!("{}{server_id}/firewallRules/{name}?api-version={SQL_API}", self.base);
        let body = serde_json::json!({"properties": {"startIpAddress": ip.to_string(), "endIpAddress": ip.to_string()}});
        self.send(self.http.put(url).json(&body)).await?;
        Ok(name)
    }
}

/// `Cobalt_203-0-113-7`.
pub fn rule_name(ip: Ipv4Addr) -> String {
    format!("Cobalt_{}", ip.to_string().replace('.', "-"))
}

/// The server and the client's address in Azure SQL's refusal (error 40615): "Cannot open server
/// 'x' requested by the login. Client with IP address '203.0.113.7' is not allowed to access the
/// server."
pub fn firewall_refusal(error: &str) -> Option<(String, Ipv4Addr)> {
    let quoted = |after: &str| error.split_once(after).and_then(|(_, r)| r.split('\'').next());
    let ip = quoted("Client with IP address '")?;
    if !error.contains("is not allowed to access the server") {
        return None;
    }
    Some((quoted("Cannot open server '")?.to_string(), ip.parse().ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// Answers each request with the next reply and gives back what it was asked.
    async fn serve(replies: Vec<(u16, String)>) -> (String, tokio::task::JoinHandle<Vec<String>>) {
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", l.local_addr().unwrap());
        let b = base.clone();
        let h = tokio::spawn(async move {
            let mut asked = Vec::new();
            for (status, body) in replies {
                let (mut s, _) = l.accept().await.unwrap();
                let (mut buf, mut chunk) = (Vec::new(), [0u8; 4096]);
                loop {
                    let n = s.read(&mut chunk).await.unwrap();
                    buf.extend_from_slice(&chunk[..n]);
                    let t = String::from_utf8_lossy(&buf).to_string();
                    let len = t.to_ascii_lowercase().split("content-length: ").nth(1).and_then(|r| r.split("\r\n").next()).and_then(|v| v.parse::<usize>().ok()).unwrap_or(0);
                    if t.split_once("\r\n\r\n").is_some_and(|(_, b)| b.len() >= len) {
                        break;
                    }
                }
                let body = body.replace("BASE", &b);
                s.write_all(format!("HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes()).await.unwrap();
                asked.push(String::from_utf8_lossy(&buf).to_string());
            }
            asked
        });
        (base, h)
    }

    #[tokio::test]
    async fn lists_every_page() {
        let (base, h) = serve(vec![
            (200, r#"{"value":[{"subscriptionId":"s2","displayName":"Work","tenantId":"t","state":"Enabled"},{"subscriptionId":"s9","displayName":"Old","state":"Disabled"}],"nextLink":"BASE/subscriptions?page=2"}"#.into()),
            (200, r#"{"value":[{"subscriptionId":"s1","displayName":"dev","state":"Enabled"}]}"#.into()),
        ])
        .await;
        let subs = ArmClient::with_base(base, "tok").subscriptions().await.unwrap();
        assert_eq!(subs.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["dev", "Work"]);
        let asked = h.await.unwrap();
        assert!(asked[0].starts_with("GET /subscriptions?api-version="));
        assert!(asked[1].starts_with("GET /subscriptions?page=2 "));
        assert!(asked[1].to_ascii_lowercase().contains("authorization: bearer tok"));
    }

    #[tokio::test]
    async fn the_token_stays_on_its_host() {
        let (base, _h) = serve(vec![(200, r#"{"value":[],"nextLink":"http://127.0.0.1.example.com/x"}"#.into())]).await;
        assert!(matches!(ArmClient::with_base(base, "tok").subscriptions().await, Err(FabricError::Decode(_))));
    }

    #[tokio::test]
    async fn servers_databases_and_errors() {
        let (base, _h) = serve(vec![
            (200, r#"{"value":[{"id":"/subscriptions/s1/resourceGroups/rg-1/providers/Microsoft.Sql/servers/a","name":"a","location":"westus","properties":{"fullyQualifiedDomainName":"a.database.windows.net"}}]}"#.into()),
            (200, r#"{"value":[{"name":"master"},{"name":"sales","sku":{"tier":"GeneralPurpose"},"properties":{"status":"Paused"}}]}"#.into()),
            (403, r#"{"error":{"code":"AuthorizationFailed","message":"no permission"}}"#.into()),
        ])
        .await;
        let c = ArmClient::with_base(base, "tok");
        let s = c.servers("s1").await.unwrap();
        assert_eq!((s[0].host.as_str(), s[0].resource_group()), ("a.database.windows.net", "rg-1"));
        assert_eq!(c.databases(&s[0].id).await.unwrap(), [AzureSqlDatabase { name: "sales".into(), tier: "GeneralPurpose".into(), status: "Paused".into() }]);
        let e = c.servers("s1").await.unwrap_err();
        assert!(matches!(&e, FabricError::Api { status: 403, code, .. } if code == "AuthorizationFailed"), "{e}");
    }

    #[tokio::test]
    async fn a_rule_for_one_address() {
        let (base, h) = serve(vec![(200, "{}".into())]).await;
        let name = ArmClient::with_base(base, "tok").allow_address("/subscriptions/s/x/servers/a", Ipv4Addr::new(203, 0, 113, 7)).await.unwrap();
        assert_eq!(name, "Cobalt_203-0-113-7");
        let asked = h.await.unwrap().remove(0);
        assert!(asked.starts_with("PUT /subscriptions/s/x/servers/a/firewallRules/Cobalt_203-0-113-7?api-version="));
        assert!(asked.contains(r#""startIpAddress":"203.0.113.7""#) && asked.contains(r#""endIpAddress":"203.0.113.7""#));
    }

    #[test]
    fn reads_the_refusal() {
        let e = "connection failed: Cannot open server 'contoso' requested by the login. Client with IP address '203.0.113.7' is not allowed to access the server.  To enable access, use the Azure Management Portal";
        assert_eq!(firewall_refusal(e), Some(("contoso".into(), Ipv4Addr::new(203, 0, 113, 7))));
        assert_eq!(firewall_refusal("Login failed for user 'x'."), None);
        assert_eq!(firewall_refusal("Cannot open server 'x'. Client with IP address 'nonsense' is not allowed to access the server."), None);
    }
}
