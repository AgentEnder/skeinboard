//! Check that every record survives a render and a parse unchanged. Writes nothing.
use skbd_store::store::{Store, parse, render};

fn main() {
    let store = Store::at(std::env::args().nth(1).expect("a store directory"));
    let (mut ok, mut bad, mut broken) = (0, 0, 0);
    for rec in store.list(true) {
        let Some(front) = &rec.front else {
            broken += 1;
            println!("unreadable: {}", rec.id);
            continue;
        };
        let again = parse(&render(front, &rec.body));
        if again.front.as_ref() == Some(front) && again.body.trim_start() == rec.body.trim_start() {
            ok += 1;
        } else {
            bad += 1;
            println!("changed: {}", rec.id);
        }
    }
    println!("{ok} unchanged, {bad} changed, {broken} unreadable");
}
