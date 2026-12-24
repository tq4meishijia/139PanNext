use std::path::PathBuf;
use serde_json::{json, Value};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let mut out_path: Option<PathBuf> = None;
    let mut vectors_path: PathBuf = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../tests/vectors/protocol_vectors.json");
    let mut i = 1;
    while i < args.len() {
        if args[i] == "--out" && i + 1 < args.len() {
            out_path = Some(PathBuf::from(&args[i + 1]));
            i += 2;
        } else if args[i] == "--vectors" && i + 1 < args.len() {
            vectors_path = PathBuf::from(&args[i + 1]);
            i += 2;
        } else {
            i += 1;
        }
    }
    let text = std::fs::read_to_string(&vectors_path).expect("read vectors json");
    let doc: Value = serde_json::from_str(&text).expect("parse vectors json");
    let cases = doc.get("cases").and_then(Value::as_array).expect("cases array");
    let results: Vec<Value> = cases.iter().map(|case| {
        let kind = case.get("kind").and_then(Value::as_str).unwrap_or("").to_string();
        let id = case.get("id").and_then(Value::as_str).unwrap_or("").to_string();
        let actual = pannext_lib::protocol::evaluate_vector(case);
        json!({"kind": kind, "id": id, "actual": actual})
    }).collect();
    let out = serde_json::to_string(&json!({"results": results})).expect("serialize results");
    if let Some(p) = out_path {
        if let Some(parent) = p.parent() { std::fs::create_dir_all(parent).ok(); }
        std::fs::write(p, out).expect("write rust output");
    } else {
        println!("{out}");
    }
}
