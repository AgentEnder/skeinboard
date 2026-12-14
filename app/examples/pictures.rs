//! Draws the board off screen and saves one PNG per screen.
//!
//! `cargo run --example pictures --features pictures -- <folder>`

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    skeinboard::pictures::draw(&args)
}
