//! Random123 Philox4x32-10. A draw has no dependency on execution order.
pub fn philox(seed: u32, node: u32, event: u64, draw: u64) -> [u32; 4] {
    let mut k = [seed, node];
    let mut c = [
        event as u32,
        (event >> 32) as u32,
        draw as u32,
        (draw >> 32) as u32,
    ];
    for _ in 0..10 {
        let a = 0xd2511f53u64 * c[0] as u64;
        let b = 0xcd9e8d57u64 * c[2] as u64;
        c = [
            (b >> 32) as u32 ^ c[1] ^ k[0],
            b as u32,
            (a >> 32) as u32 ^ c[3] ^ k[1],
            a as u32,
        ];
        k = [k[0].wrapping_add(0x9e3779b9), k[1].wrapping_add(0xbb67ae85)];
    }
    c
}

#[test]
fn known_answer() {
    assert_eq!(
        philox(0, 0, 0, 0),
        [0x6627e8d5, 0xe169c58d, 0xbc57ac4c, 0x9b00dbd8]
    );
}
