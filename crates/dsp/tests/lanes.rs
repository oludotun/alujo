use alujo_dsp::{
    random::philox,
    simd::{Backend, F32x8},
};
#[test]
fn million_lanes() {
    let backends = Backend::supported();
    println!("{backends:?}");
    assert!(backends.len() > 1);
    for i in 0..125_000 {
        let vector = |j: u32| {
            let pair = [philox(17, j, i, 0), philox(17, j, i, 1)];
            F32x8(std::array::from_fn(|n| {
                pair[n / 4][n % 4] as i32 as f32 / 100_000.0
            }))
        };
        let a = vector(0);
        let b = vector(1);
        let check = |k| {
            [
                a.add(b, k),
                a.sub(b, k),
                a.mul(b, k),
                a.div(b, k),
                a.mul(a, k).sqrt(k),
                a.lt(b, k).select(a, b, k),
                F32x8::from_int(a.to_int()),
            ]
            .map(|v| v.0.map(f32::to_bits))
        };
        let expected = check(Backend::SCALAR);
        for &k in &backends[1..] {
            assert_eq!(check(k), expected, "{i} {k:?}");
        }
    }
    assert_eq!(F32x8([1e20, 1., -1e20, 1., 1., 1., 1., 1.]).sum(), 4.);
}
