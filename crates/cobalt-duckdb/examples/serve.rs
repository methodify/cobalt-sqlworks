//! A DuckDB server on localhost for `scripts/gpui-quack.sh`: `serve <folder with the library> <port>
//! <token> [fk]`. With `fk`, it also has a foreign key. It stops when its input closes.

use std::io::Read;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let [_, root, port, token, rest @ ..] = args.as_slice() else { panic!("serve <folder> <port> <token> [fk]") };
    let root = std::path::Path::new(root);
    let c = cobalt_duckdb::Connection::new(&cobalt_duckdb::open_memory(root).unwrap()).unwrap();
    cobalt_duckdb::ensure_extension(&c, root, "quack").unwrap();
    let mut sql = vec![
        // a server takes far more memory than it needs for a large result, and sends its rows late
        "SET memory_limit = '2GB'",
        "SET GLOBAL quack_target_batch_bytes = 1000000",
        "CREATE SCHEMA shop",
        "CREATE TABLE shop.customers(id INTEGER PRIMARY KEY, name VARCHAR NOT NULL)",
        "INSERT INTO shop.customers VALUES (1, 'Ann'), (2, 'Bob')",
        "CREATE TABLE notes(id INTEGER, body VARCHAR)",
        "CREATE VIEW shop.names AS SELECT name FROM shop.customers",
    ];
    if rest.iter().any(|a| a == "fk") {
        sql.push("CREATE TABLE shop.orders(id INTEGER PRIMARY KEY, customer_id INTEGER REFERENCES shop.customers(id))");
    }
    for s in sql {
        c.execute(s).unwrap();
    }
    c.query(&format!("CALL quack_serve('quack:localhost:{port}', token = {})", cobalt_duckdb::lit(token))).unwrap();
    println!("listening");
    let _ = std::io::stdin().read_to_end(&mut Vec::new());
}
