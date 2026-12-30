use alujo_dsp::math;

#[test]
fn within_one_ulp_of_reference() {
    let mut outputs = blake3::Hasher::new();
    let decode = |hex: &str| f32::from_bits(u32::from_str_radix(hex, 16).unwrap());
    for row in include_str!("reference.txt").lines() {
        let mut cols = row.split_whitespace();
        let op = cols.next().unwrap();
        let x = decode(cols.next().unwrap());
        let y = decode(cols.next().unwrap());
        let expected = decode(cols.next().unwrap());
        let actual = match op {
            "sin" => math::sin(x),
            "cos" => math::cos(x),
            "tan" => math::tan(x),
            "exp" => math::exp(x),
            "exp2" => math::exp2(x),
            "tanh" => math::tanh(x),
            "ln" => math::ln(x),
            "log2" => math::log2(x),
            "pow" => math::pow(x, y),
            "atan2" => math::atan2(x, y),
            _ => panic!("{op}"),
        };
        outputs.update(&actual.to_le_bytes());
        assert!(
            actual.to_bits().abs_diff(expected.to_bits()) <= 1,
            "{row}: {actual:?} vs {expected:?}"
        );
    }
    assert_eq!(
        outputs.finalize().to_hex().as_str(),
        "9edd7f0bcde948c2d407efbbc333f750ee8cc7aa825e518bc05c77007c6ddde0"
    );
}

#[test]
fn signed_zero_and_invalid_input() {
    for (x, y) in [(0.0, -0.0), (-0.0, 0.0)] {
        assert!(math::min(x, y).is_sign_negative());
        assert!(math::max(x, y).is_sign_positive());
        assert!(math::wide::min(x as f64, y as f64).is_sign_negative());
        assert!(math::wide::max(x as f64, y as f64).is_sign_positive());
    }
    assert!(math::clamp(f32::NAN, -1.0, 1.0).is_nan());
    assert_eq!(math::clamp(4.0, -1.0, 1.0), 1.0);
    assert_eq!(math::clamp(-4.0, -1.0, 1.0), -1.0);
}
