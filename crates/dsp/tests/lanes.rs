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

#[test]
fn block_kernels_match_the_fixed_tree_bitwise() {
    let backends = Backend::supported();
    for seed in 0..256 {
        let taps = std::array::from_fn(|k| {
            std::array::from_fn(|i| {
                philox(23, k as u32, seed, i as u64)[0] as i32 as f64 / 100_000.0
            })
        });
        let mut a = taps[0].map(|v| v as f32);
        let mut b = taps[1].map(|v| v as f32);
        a[0] = -0.;
        b[0] = -0.;
        let mut reference = [[0.; 2]; 64];
        Backend::SCALAR.stereo_return(&taps, &mut reference);
        for &backend in &backends {
            let mut output = [[0.; 2]; 64];
            backend.stereo_return(&taps, &mut output);
            assert_eq!(
                output.map(|x| x.map(f32::to_bits)),
                reference.map(|x| x.map(f32::to_bits))
            );
            let mut send = [0.; 64];
            backend.send(&a, &b, &mut send);
            for i in 0..64 {
                assert_eq!(send[i].to_bits(), (a[i] + b[i] * 0.28).to_bits());
            }
        }
    }
}
