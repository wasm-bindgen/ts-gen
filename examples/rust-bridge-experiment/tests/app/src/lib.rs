//! A module over the bindings of `tests/fixtures/basic.tw`: each export the
//! IR declares is the function of its name here.

#[path = "../../snapshots/basic.rs"]
mod bindings;

use bindings::{host, Point};

fn describe(p: Point) -> String {
    let twice = p.scale(2.0);
    twice.set_label(&host::greet(&p.label(), true));
    host::log(&bindings::rt::Any(twice.0.clone()));
    let next = match p.next() {
        Some(n) => n.label(),
        None => "none".into(),
    };
    format!("{} at {}, next {next}", twice.label(), twice.x())
}

fn add(a: u32, b: u32) -> u32 {
    // Each constant is its value: `total` is 2 ** 40 + 3.5.
    let total = host::total(1, -i16::from(Point::DIMENSIONS), bindings::FAR, 4, host::HALF);
    a + b + (total - (1u64 << 40) as f64) as u32
}

fn parse(p: Point, text: String) -> String {
    match p.parse(&text) {
        Ok(n) => format!("ok {n}"),
        Err(e) => format!("arm {}: {e}", e.arm),
    }
}

mod util {
    use super::Point;

    pub fn far(p: Option<Point>) -> Option<Point> {
        let p = p?;
        let next = p.next()?;
        Some(next.next().unwrap_or(next))
    }

    pub fn shout(s: Option<String>) -> Option<String> {
        s.map(|s| s.to_uppercase())
    }
}
