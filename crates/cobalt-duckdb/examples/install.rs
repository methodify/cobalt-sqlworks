//! `install <folder>`: download the DuckDB library into a folder, for tests that name it in
//! `COBALT_TEST_DUCKDB`.

fn main() {
    let root = std::env::args().nth(1).expect("install <folder>");
    println!("{}", cobalt_duckdb::install(std::path::Path::new(&root), &mut |_, _| {}).unwrap().display());
}
