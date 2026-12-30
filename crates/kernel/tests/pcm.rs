use alujo_kernel::{BLOCK, pcm_hash, probe};

#[test]
fn header_interleaving_and_zero_canonicalisation() {
    let samples = [[-0.0, 0.5], [-0.25, 0.0]];
    let mut expected = vec![0x80, 0xbb, 0, 0, 2, 0, 0, 0, 2, 0, 0, 0, 0, 0, 0, 0];
    expected.extend([0, 0, 0, 0, 0, 0, 0, 63, 0, 0, 128, 190, 0, 0, 0, 0]);
    assert_eq!(pcm_hash(48000, &samples), blake3::hash(&expected));
    assert_ne!(pcm_hash(44100, &samples), pcm_hash(48000, &samples));
}

#[test]
fn device_chunking_does_not_change_pcm() {
    for rate in [44100, 48000, 96000] {
        let reference = probe(rate, BLOCK);
        assert_eq!(reference.len(), rate as usize);
        assert!(reference.iter().any(|s| s[0] > 0.05 && s[0] != s[1]));
        assert!(
            reference
                .iter()
                .flatten()
                .all(|s| s.is_finite() && (-1.0..=1.0).contains(s))
        );
        for chunk in [128, 441, 1024] {
            assert_eq!(
                pcm_hash(rate, &reference),
                pcm_hash(rate, &probe(rate, chunk))
            );
        }
    }
}
