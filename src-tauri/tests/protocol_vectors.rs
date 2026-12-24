use std::collections::HashMap;
use std::path::Path;
use pannext_lib::protocol::evaluate_vector;
use serde_json::Value;

#[test]
fn protocol_vectors_match_expected() {
    let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/vectors/protocol_vectors.json");
    let doc: Value = serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap();
    let cases = doc["cases"].as_array().unwrap();
    assert!(cases.len() >= 218, "expected >=218 vectors, got {}", cases.len());
    let mut kind_counts: HashMap<String, usize> = HashMap::new();
    let mut failures = Vec::new();
    for c in cases {
        let kind = c["kind"].as_str().unwrap().to_string();
        let id = c["id"].as_str().unwrap();
        *kind_counts.entry(kind.clone()).or_insert(0) += 1;
        let actual = evaluate_vector(c);
        if &actual != &c["expected"] {
            failures.push(format!("{kind}/{id}: expected={} actual={}", c["expected"], actual));
        }
    }
    assert!(failures.is_empty(), "{} vector failures:/n{}", failures.len(), failures.join("\n"));
    for (k, min) in [("json_dumps", 15), ("sorted_json_stringify", 20), ("encode_uri_component", 15),
        ("cal_sign", 20), ("crypto", 12), ("auth_codec", 6), ("merge_cookies", 8),
        ("signed_headers_structure", 4), ("login_extract", 15), ("link_expiration_bounds", 5)] {
        assert!(*kind_counts.get(k).unwrap_or(&0) >= min, "kind {k} under minimum");
    }
}
