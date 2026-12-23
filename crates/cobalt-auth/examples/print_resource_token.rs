//! Dev helper (not shipped): print a fresh access token for any resource (`.default` scope) on
//! a profile whose refresh token is in the OS credential store, e.g. the Power BI service
//! (`https://analysis.windows.net/powerbi/api`) for semantic model checks.
//! Usage: cargo run -p cobalt-auth --example print_resource_token -- <profile-id> <resource> [tenant]
use cobalt_auth::{CredentialResolver, EntraConfig, KeyringStore};
use cobalt_core::{ConnectionSettings, ProfileId};
use std::sync::Arc;

#[tokio::main]
async fn main() {
    let mut args = std::env::args().skip(1);
    let id = ProfileId::parse(&args.next().expect("profile id")).expect("uuid");
    let resource = args.next().expect("resource, e.g. https://analysis.windows.net/powerbi/api");
    let tenant = args.next();
    // the resolver stores the new refresh token where the app looks for it
    let resolver = CredentialResolver::new(Arc::new(KeyringStore), EntraConfig::from_settings(&ConnectionSettings::default()));
    let ts = resolver.resource_token_silent(id, &resource, tenant.as_deref()).await.expect("refresh failed").expect("no usable sign-in stored for this profile");
    eprintln!("scope: {}", ts.access.scope);
    println!("{}", ts.access.token.expose());
}
