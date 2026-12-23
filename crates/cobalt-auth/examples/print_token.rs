//! Dev helper: print a fresh SQL access token for a profile whose refresh token is in the
//! OS credential store. Usage: cargo run -p cobalt-auth --example print_token -- <profile-id> [tenant]
use cobalt_auth::{CredentialResolver, EntraConfig, KeyringStore};
use cobalt_core::{ConnectionSettings, ProfileId};
use std::sync::Arc;

#[tokio::main]
async fn main() {
    let mut args = std::env::args().skip(1);
    let id = ProfileId::parse(&args.next().expect("profile id")).expect("uuid");
    let tenant = args.next();
    // the resolver stores the new refresh token where the app looks for it
    let resolver = CredentialResolver::new(Arc::new(KeyringStore), EntraConfig::from_settings(&ConnectionSettings::default()));
    let ts = resolver.resource_token_silent(id, cobalt_auth::provider::SQL_RESOURCE, tenant.as_deref()).await.expect("refresh failed").expect("no usable sign-in stored for this profile");
    println!("{}", ts.access.token.expose());
}
