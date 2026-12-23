//! A bacpac as a connection, on a made-up file, and on Microsoft's samples where they are
//! (`docs/design/schema_model.md`).

#[path = "../../cobalt-bacpac/examples/make.rs"]
mod make;

use arrow::array::RecordBatch;
use arrow::util::display::array_value_to_string;
use cobalt_core::*;
use cobalt_driver::{Connection, Driver, ScriptKind, StreamItem};
use cobalt_local::bacpac::BacpacDriver;
use futures_util::StreamExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const ORDERS: u64 = 500_000;

fn made() -> &'static Path {
    static FILE: std::sync::OnceLock<(tempfile::TempDir, PathBuf)> = std::sync::OnceLock::new();
    let made = FILE.get_or_init(|| {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Made Up.bacpac");
        make::make(&path, ORDERS);
        (dir, path)
    });
    &made.1
}

async fn open(path: &Path, memory: usize) -> Box<dyn Connection> {
    let driver = BacpacDriver::new(memory, std::env::temp_dir().join("cobalt-bacpac-test")).unwrap();
    let p = ConnectionProfile::bacpac(path.to_string_lossy().to_string());
    driver.connect(&p, &ResolvedCredentials::None, ConnectionRole::Query).await.unwrap()
}

#[derive(Default, Debug)]
struct Got {
    columns: Vec<ColumnInfo>,
    rows: Vec<RecordBatch>,
    messages: Vec<ServerMessage>,
    error: Option<ServerMessage>,
    cancelled: bool,
}

impl Got {
    fn cells(&self) -> Vec<Vec<String>> {
        let row = |b: &RecordBatch, r| b.columns().iter().map(|c| array_value_to_string(c, r).unwrap()).collect();
        self.rows.iter().flat_map(|b| (0..b.num_rows()).map(move |r| row(b, r))).collect()
    }
    fn count(&self) -> usize {
        self.rows.iter().map(|b| b.num_rows()).sum()
    }
}

async fn run_with(c: &mut Box<dyn Connection>, sql: &str, opts: &ExecOptions) -> Got {
    let mut got = Got::default();
    let mut s = c.execute(sql, opts).await.unwrap();
    while let Some(i) = s.next().await {
        match i {
            StreamItem::ResultSetStart { columns } => got.columns = columns,
            StreamItem::Rows(b) => got.rows.push(b),
            StreamItem::Message(m) => got.messages.push(m),
            StreamItem::Done { error, cancelled } => (got.error, got.cancelled) = (error, cancelled),
            _ => {}
        }
    }
    got
}

async fn run(c: &mut Box<dyn Connection>, sql: &str) -> Got {
    run_with(c, sql, &ExecOptions::default()).await
}

async fn fails(c: &mut Box<dyn Connection>, sql: &str) -> ServerMessage {
    let got = run(c, sql).await;
    got.error.unwrap_or_else(|| panic!("{sql} gave rows"))
}

#[tokio::test(flavor = "multi_thread")]
async fn queries() {
    let mut c = open(made(), 1 << 30).await;
    // T-SQL, with names in any case
    let got = run(&mut c, "select top 2 o.orderid, C.customername, o.amount, o.placed, o.note from sales.ORDERS o with (nolock) join [Sales].[customers] c on c.customerid = o.CustomerID where c.City = N'Zürich' order by o.orderid desc").await;
    assert_eq!(got.error, None);
    assert_eq!(got.count(), 2);
    assert_eq!(got.columns[2].sql_type, SqlType::Money);
    let first = &got.cells()[0];
    let id: u64 = first[0].parse().unwrap();
    assert!((ORDERS - 100..ORDERS).contains(&id) && first[1].starts_with("Customer ") && first[4].ends_with(&format!("order {id}")), "{first:?}");

    let got = run(&mut c, "SELECT count(*), count(amount), sum(amount), min(placed) FROM Sales.Orders;\nGO\nSELECT 1").await;
    let sum: u64 = (0..ORDERS).filter(|i| i % 10 != 0).sum();
    assert_eq!(got.cells()[0], [ORDERS.to_string(), (ORDERS / 10 * 9).to_string(), format!("{}.{:02}00", sum / 100, sum % 100), "2021-07-30".into()]);

    let got = run(&mut c, "SELECT TOP 1 Amount FROM Sales.Orders ORDER BY Amount DESC; SELECT TOP 1 Amount FROM Sales.Orders ORDER BY Amount").await;
    assert_eq!(got.cells(), [["4999.9900"], [""]]);

    // three parts of the name, a name with a space, and a table without rows
    let got = run(&mut c, r#"SELECT * FROM "Made Up".dbo.[nothing here]"#).await;
    assert_eq!((got.error, got.columns.len(), got.rows.iter().map(|b| b.num_rows()).sum::<usize>()), (None, 1, 0));
}

#[tokio::test(flavor = "multi_thread")]
async fn refusals() {
    let mut c = open(made(), 1 << 30).await;
    for sql in ["DELETE FROM Sales.Orders", "CREATE TABLE x (a int)", "DROP TABLE Sales.Orders", "INSERT INTO Sales.Orders VALUES (1)", "SELECT * INTO x FROM Sales.Orders", "SET a = 1", "COPY Sales.Orders TO 'x.csv'"] {
        let e = fails(&mut c, sql).await;
        assert!(e.message.contains("read-only"), "{sql}: {}", e.message);
    }
    // files elsewhere on the computer aren't tables here
    fails(&mut c, "SELECT * FROM 'C:/x.csv'").await;
    let e = fails(&mut c, "SELECT 1;\n\nSELECT * FROM Sales.BigOrders").await;
    assert!(e.message.contains("a view") && e.line == 3, "{e:?}");
    let e = fails(&mut c, "SELECT * FROM dbo.Odd").await;
    assert!(e.message.contains("can't read"), "{}", e.message);
}

#[tokio::test(flavor = "multi_thread")]
async fn little_memory() {
    let mut c = open(made(), 0).await;
    let got = run(&mut c, "WITH t AS (SELECT OrderID, concat(Note, Note, Note, Note, Note, Note) AS k FROM Sales.Orders) SELECT count(*) FROM t a JOIN t b ON a.OrderID = b.OrderID WHERE a.k >= b.k").await;
    assert_eq!(got.error, None);
    assert!(got.messages.iter().any(|m| m.message.contains("ran again")), "{:?}", got.messages);
    assert_eq!(got.cells()[0][0], ORDERS.to_string());
}

#[tokio::test(flavor = "multi_thread")]
async fn cancel() {
    let mut c = open(made(), 1 << 30).await;
    let h = c.cancel_handle();
    let start = Instant::now();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(300)).await;
        h.cancel();
    });
    let got = run(&mut c, "SELECT count(*) FROM Sales.Orders a CROSS JOIN Sales.Customers b CROSS JOIN Sales.Customers c WHERE a.Note > concat(b.CustomerName, c.CustomerName)").await;
    assert!(got.cancelled && got.error.is_none() && start.elapsed() < Duration::from_secs(5), "{:?}", start.elapsed());
    // the connection goes on
    assert_eq!(run(&mut c, "SELECT count(*) FROM Sales.Customers").await.cells()[0][0], "1000");
}

#[tokio::test(flavor = "multi_thread")]
async fn catalog() {
    let mut c = open(made(), 1 << 30).await;
    assert_eq!(c.list_databases().await.unwrap()[0].name, "Made Up");
    let all = c.list_objects("Made Up").await.unwrap();
    let find = |n: &str| all.iter().find(|o| o.name == n).unwrap().clone();
    let (orders, customers) = (find("Orders"), find("Customers"));
    assert_eq!((find("BigOrders").kind, find("Numbers").kind), (ObjectKind::View, ObjectKind::Sequence));
    let columns = c.list_columns(&customers).await.unwrap();
    assert!(columns[0].in_primary_key && columns[2].is_computed && columns.len() == 4);
    assert_eq!(c.list_keys(&orders).await.unwrap().len(), 2);
    assert_eq!(c.list_referencing(&customers).await.unwrap()[0].references.as_ref().unwrap().0.name, "Orders");
    assert_eq!(c.table_stats(&orders).await.unwrap().rows, ORDERS);
    assert_eq!(c.distinct_values(&customers, "City", 10).await.unwrap(), ["Oslo", "Zürich"]);
    assert_eq!(c.sample_values(&customers, "City", 1, 100).await.unwrap(), ["Oslo"]);
    let select = c.script(&customers, ScriptKind::Select).await.unwrap();
    assert!(!select.contains("SearchName"), "{select}");
    assert_eq!(run(&mut c, &select).await.count(), 1000);
    assert!(c.script(&orders, ScriptKind::Create).await.unwrap().contains("CREATE TABLE [Sales].[Orders]"));
    assert!(c.script(&find("BigOrders"), ScriptKind::Create).await.unwrap().contains("CREATE VIEW"));
    let k = c.load_catalog("Made Up", true).await.unwrap();
    assert_eq!((k.columns[&customers.object_id.unwrap()].len(), k.foreign_keys.len()), (3, 1));
    // the small side of a join is the one in memory, whichever way the query says it
    for from in ["Sales.Orders o JOIN Sales.Customers c", "Sales.Customers c JOIN Sales.Orders o"] {
        let sql = format!("SELECT c.City, o.Note FROM {from} ON c.CustomerID = o.CustomerID");
        let plan = run_with(&mut c, &sql, &ExecOptions { plan: PlanMode::Estimated, ..Default::default() }).await;
        let text = &plan.messages[0].message;
        let text = &text[text.find("HashJoinExec").unwrap()..];
        assert!(text.find("City") < text.find("Note]"), "{text}");
        let scans: Vec<_> = text.lines().filter(|l| l.contains("BacpacScan")).collect();
        assert!(scans.len() == 2 && scans[0].contains("City"), "{text}");
    }
    let plan = run_with(&mut c, "SELECT * FROM Sales.Orders", &ExecOptions { plan: PlanMode::Estimated, ..Default::default() }).await;
    assert!(plan.messages.iter().any(|m| m.procedure.as_deref() == Some("plan") && m.message.contains("Orders")), "{plan:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn check_file() {
    let mut c = open(made(), 1 << 30).await;
    let got = run(&mut c, "check file;").await;
    assert_eq!((got.count(), &got.error), (4, &None));
    let cells = got.cells();
    assert_eq!(cells[0][..3], ["Sales".to_string(), "Orders".into(), ORDERS.to_string()]);
    assert!(cells.iter().any(|r| r[1] == "Odd" && !r[8].is_empty()), "{cells:?}");
    let report = &got.messages.last().unwrap().message;
    println!("{report}");
    // no name of anything, and no value
    for name in ["Made", "Sales", "Orders", "Customer", "Odd", "Secret", "Nothing", "Note", "Oslo", "dbo", "bacpac\\", ":\\"] {
        assert!(!report.contains(name), "{name} is in the report:\n{report}");
    }
    assert!(report.contains("501,000"), "{report}");
}

/// A file with a part that ends in the middle of a row, and rows of a table that isn't in the model.
#[tokio::test(flavor = "multi_thread")]
async fn damaged() {
    use std::io::Write;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Private.bacpac");
    make::make(&path, 1000);
    let mut zip = zip::ZipWriter::new_append(std::fs::File::options().read(true).write(true).open(&path).unwrap()).unwrap();
    for part in ["Data/Sales.Customers/TableData-001-00000.BCP", "Data/Hidden.Payroll/TableData-000-00000.BCP"] {
        zip.start_file(part, zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(&[1, 0, 0, 0, 40, 0, b'B', 0, b'o', 0, b'b', 0]).unwrap();
    }
    zip.finish().unwrap();
    let mut c = open(&path, 1 << 30).await;
    let e = fails(&mut c, "SELECT * FROM Sales.Customers").await;
    assert!(e.message.contains("[Sales].[Customers]") && e.message.contains("cut off"), "{}", e.message);
    assert_eq!(run(&mut c, "SELECT count(*) FROM Sales.Orders").await.cells()[0][0], "1000");
    let got = run(&mut c, "CHECK FILE").await;
    assert_eq!(got.error, None);
    let report = &got.messages.last().unwrap().message;
    assert!(report.contains("cut off") && report.contains("no table: 1"), "{report}");
    for name in ["Private", "Sales", "Customer", "Hidden", "Payroll", "City", "Bob"] {
        assert!(!report.contains(name), "{name} is in the report:\n{report}");
    }
}

/// Every table of each sample reads to its end, and answers a query by its own name.
#[tokio::test(flavor = "multi_thread")]
async fn samples() {
    let dir = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/dac-samples"));
    let all = std::fs::read_dir(&dir).into_iter().flatten().flatten().map(|e| e.path());
    for path in all.filter(|p| p.extension().is_some_and(|e| e == "bacpac")) {
        let mut c = open(&path, 1 << 30).await;
        let got = run(&mut c, "CHECK FILE").await;
        assert_eq!(got.error, None);
        let cells = got.cells();
        let bad: Vec<_> = cells.iter().filter(|r| !r[8].is_empty()).collect();
        assert!(bad.is_empty(), "{path:?}: {bad:?}");
        for r in &cells {
            let got = run(&mut c, &format!("SELECT TOP 3 * FROM [{}].[{}]", r[0].to_uppercase(), r[1].to_lowercase())).await;
            assert_eq!((got.count() as u64, got.error), (r[2].parse::<u64>().unwrap().min(3), None), "{r:?}");
        }
        println!("{}\n{}\n", path.display(), got.messages.last().unwrap().message);
    }
}
