//! The whole schema of a database, through `cobalt_schema`'s catalog queries.

use super::catalog::br;
use super::{cell_string, MssqlConnection};
use crate::{DriverError, Result};
use cobalt_core::EngineKind;
use cobalt_schema::{catalog, Reading};

pub(crate) async fn read(conn: &mut MssqlConnection, database: &str) -> Result<Reading> {
    match conn.engine.kind {
        // Azure's version number says 12 whatever it can do
        EngineKind::AzureSqlDb | EngineKind::AzureSqlMi | EngineKind::FabricSqlDb => {}
        EngineKind::SqlServer | EngineKind::SqlEdge if conn.engine.major_version() >= catalog::OLDEST_VERSION => {}
        EngineKind::SqlServer | EngineKind::SqlEdge => return Err(DriverError::Unsupported("reading a whole schema needs SQL Server 2016 or later")),
        _ => return Err(DriverError::Unsupported("reading a whole schema needs SQL Server, Azure SQL Database, or SQL database in Fabric")),
    }
    let original = conn.database.clone();
    let elsewhere = !database.is_empty() && !database.eq_ignore_ascii_case(&original);
    if elsewhere {
        conn.run_silent(&format!("USE {}", br(database))).await?;
    }
    let answers = ask(conn).await;
    if elsewhere {
        if let Err(e) = conn.run_silent(&format!("USE {}", br(&original))).await {
            tracing::warn!("could not restore database context to {original}: {e}");
        }
    }
    catalog::build(&answers?).map_err(|e| DriverError::Other(e.to_string()))
}

async fn ask(conn: &mut MssqlConnection) -> Result<catalog::Answers> {
    let mut answers = catalog::Answers::new();
    for (name, sql) in catalog::queries() {
        let rows = conn.query_rows(&sql).await?;
        // one document, in pieces of about 2,000 characters
        answers.insert(name.to_string(), rows.iter().filter_map(|r| cell_string(r, 0)).collect());
    }
    Ok(answers)
}
