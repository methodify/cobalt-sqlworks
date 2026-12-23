//! Every row of Microsoft's sample bacpacs, against the same databases on the Docker server
//! (`docs/design/schema_model.md` says how to restore them).
//!
//! `COBALT_TEST_MSSQL=1 COBALT_TEST_SCHEMA=1`

use arrow::array::RecordBatch;
use arrow::row::{RowConverter, SortField};
use cobalt_bacpac::Bacpac;
use cobalt_core::*;
use cobalt_driver::mssql::MssqlDriver;
use cobalt_driver::{Driver, StreamItem};
use futures_util::StreamExt;
use std::hash::{DefaultHasher, Hash, Hasher};

fn on(name: &str) -> bool {
    std::env::var(name).is_ok_and(|v| v == "1")
}

/// Values as a sum of hashes, whatever order they come in, and their number.
#[derive(Default, Debug, PartialEq, Clone, Copy)]
struct Sum(u64, u64);

impl Sum {
    /// Each column by itself.
    fn columns(all: &mut Vec<Sum>, b: &RecordBatch) {
        all.resize(b.num_columns(), Sum::default());
        for (i, s) in all.iter_mut().enumerate() {
            s.add(&b.project(&[i]).unwrap());
        }
    }

    fn add(&mut self, b: &RecordBatch) {
        let c = RowConverter::new(b.schema().fields().iter().map(|f| SortField::new(f.data_type().clone())).collect()).unwrap();
        for r in c.convert_columns(b.columns()).unwrap().iter() {
            let mut h = DefaultHasher::new();
            r.as_ref().hash(&mut h);
            self.0 = self.0.wrapping_add(h.finish());
            self.1 += 1;
        }
    }
}

async fn compare(file: &str, database: &str) {
    if !on("COBALT_TEST_MSSQL") || !on("COBALT_TEST_SCHEMA") {
        eprintln!("skipped (set COBALT_TEST_MSSQL=1 COBALT_TEST_SCHEMA=1)");
        return;
    }
    let path = format!("{}/../../target/dac-samples/{file}", env!("CARGO_MANIFEST_DIR"));
    let b = Bacpac::open(path.as_ref()).unwrap();
    let password = std::env::var("COBALT_TEST_MSSQL_PASSWORD").unwrap_or_else(|_| "Cobalt!Dev2026pw".into());
    let mut p = ConnectionProfile::new("localhost,1433", AuthMethod::SqlLogin { user: "sa".into(), password: None });
    p.database = Some(database.into());
    p.options.trust_server_certificate = true;
    let mut c = MssqlDriver::new().connect(&p, &ResolvedCredentials::SqlLogin { user: "sa".into(), password: Secret::new(password) }, ConnectionRole::Query).await.unwrap();
    let (mut wrong, mut rows) = (Vec::new(), 0);
    for t in &b.tables {
        let mut ours = Vec::new();
        for part in &t.parts {
            let mut r = b.read(t, part, None, 8192).unwrap();
            while let Some(batch) = r.next_batch().unwrap_or_else(|e| panic!("{} {}: {e}", t.name, part.name)) {
                Sum::columns(&mut ours, &batch);
            }
        }
        let list = t.columns.iter().map(|c| quote_ident(&c.name)).collect::<Vec<_>>().join(", ");
        let options = ExecOptions { row_cap: 0, ..Default::default() };
        let mut stream = c.execute(&format!("SELECT {list} FROM {}", t.name), &options).await.unwrap();
        let mut theirs = Vec::new();
        while let Some(item) = stream.next().await {
            match item {
                StreamItem::Rows(batch) => {
                    let types = |s: &arrow::datatypes::Schema| s.fields().iter().map(|f| f.data_type().clone()).collect::<Vec<_>>();
                    assert_eq!(types(&batch.schema()), types(&t.schema), "{}", t.name);
                    Sum::columns(&mut theirs, &batch);
                }
                StreamItem::Message(m) if m.is_error => panic!("{}: {}", t.name, m.message),
                _ => {}
            }
        }
        rows += ours.first().map_or(0, |s| s.1);
        for (c, (a, b)) in t.columns.iter().zip(ours.iter().zip(&theirs)).filter(|(_, (a, b))| a != b) {
            let at = format!("{}.{}", t.name, c.name);
            // one country was saved again when each file was made: this differs between the files too
            if !["[Application].[Countries].ValidFrom", "[Application].[Countries_Archive].ValidTo"].contains(&at.as_str()) || a.1 != b.1 {
                wrong.push(format!("{at}: {a:?} {b:?}"));
            }
        }
        assert_eq!(ours.len(), theirs.len(), "{}", t.name);
    }
    println!("{file}: {} tables, {rows} rows", b.tables.len());
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn wide_world_importers() {
    compare("WideWorldImporters-Full.bacpac", "cobalt_wwi").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn wide_world_importers_standard() {
    compare("WideWorldImporters-Standard.bacpac", "cobalt_wwi").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_warehouse() {
    compare("WideWorldImportersDW-Full.bacpac", "cobalt_wwidw").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_warehouse_standard() {
    compare("WideWorldImportersDW-Standard.bacpac", "cobalt_wwidw").await;
}
