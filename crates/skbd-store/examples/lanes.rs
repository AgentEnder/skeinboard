//! Print each task's lane and reasons, to compare against another reader of the same store.
use skbd_store::store::{Store, lane_of, reasons_of, stack_index, urgency_of};

fn main() {
    let store = Store::at(std::env::args().nth(1).expect("a store directory"));
    let rows = store.list(true);
    let stack = stack_index(&rows);
    let mut out: Vec<serde_json::Value> = rows
        .iter()
        .map(|r| {
            serde_json::json!({
                "id": r.id,
                "lane": lane_of(r.front.as_ref(), &stack),
                "reasons": reasons_of(r.front.as_ref(), &stack, false),
                "urgency": urgency_of(r.front.as_ref(), &stack),
            })
        })
        .collect();
    out.sort_by_key(|v| v["id"].as_str().unwrap_or_default().to_string());
    println!("{}", serde_json::to_string_pretty(&out).unwrap());
}
