use std::collections::HashMap as Map; // reject
use std::collections::HashSet; // reject
use std::time::Instant; // reject
use std::time::SystemTime; // reject

pub fn bad(x: f32, y: f64,
           map: Map<i32, i32>, // reject
           set: HashSet<i32>) { // reject
    let _ = x.mul_add(x, x); // reject
    let _ = f64::mul_add(y, y, y); // reject
    let _ = x.sin(); // reject
    let _ = f64::exp(y); // reject
    let _ = x.powf(x); // reject
    let _ = y.ln(); // reject
    let _ = x.tanh(); // reject
    let _ = y.cos(); // reject
    let _ = x.min(x); // reject
    let _ = y.max(y); // reject
    let _ = x.clamp(0.0, 1.0); // reject
    let _ = Instant::now(); // reject
    let _ = SystemTime::now(); // reject
    let _ = std::thread::current().id(); // reject
    for item in map { let _ = item; }
    for item in set { let _ = item; }
    let _ = x.sqrt();
}
