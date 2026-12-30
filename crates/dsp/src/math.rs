//! Use the same software implementation on every CPU. Narrow once, at the API boundary.

pub mod wide {
    pub use alujo_libm::{
        atan2, cos, exp, exp2, expm1, floor, log as ln, log1p, log2, pow, sin, tan, tanh,
    };

    /// Propagate NaNs to the node boundary. Prefer -0 on ties for min, +0 for max.
    pub fn min(x: f64, y: f64) -> f64 {
        if x.is_nan() || x < y || (x == y && x.is_sign_negative()) {
            x
        } else {
            y
        }
    }

    pub fn max(x: f64, y: f64) -> f64 {
        if x.is_nan() || x > y || (x == y && x.is_sign_positive()) {
            x
        } else {
            y
        }
    }

    pub fn clamp(x: f64, low: f64, high: f64) -> f64 {
        assert!(low <= high);
        min(max(x, low), high)
    }
}

macro_rules! narrow {
    ($($name:ident($($arg:ident),+)),+ $(,)?) => {$(
        pub fn $name($($arg: narrow!(@ty $arg)),+) -> f32 {
            wide::$name($($arg as f64),+) as f32
        }
    )+};
    (@ty $arg:ident) => {f32};
}

narrow! {
    sin(x), cos(x), tan(x), exp(x), exp2(x), ln(x), log2(x), pow(x,y),
    tanh(x), atan2(y,x), min(x,y), max(x,y), clamp(x,low,high),
}
