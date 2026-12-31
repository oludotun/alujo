//! Score labelled drum recordings with one-to-one onset matches within 25 ms.
//! Pass WAV paths with a sibling .txt file of sorted onset times in seconds.
use alujo_analysis::audio::{read, warp::onsets};
use std::{fs, path::PathBuf};

fn matches(expected: &[usize], detected: &[usize], tolerance: usize) -> usize {
    let mut hits = detected.iter().copied().peekable();
    let mut count = 0;
    for &frame in expected {
        while hits
            .next_if(|&t| t < frame.saturating_sub(tolerance))
            .is_some()
        {}
        if hits
            .next_if(|&t| t <= frame.saturating_add(tolerance))
            .is_some()
        {
            count += 1;
        }
    }
    count
}

fn main() {
    let (mut annotated, mut found, mut correct) = (0, 0, 0);
    for path in std::env::args_os().skip(1).map(PathBuf::from) {
        let (rate, pcm) = read(&path).unwrap();
        let times = fs::read_to_string(path.with_extension("txt")).unwrap();
        let expected = times
            .split_whitespace()
            .map(|field| {
                let t = field.parse::<f64>().unwrap() * f64::from(rate);
                assert!(t >= 0. && t < pcm.len() as f64, "invalid onset {field}");
                (t + 0.5) as usize
            })
            .collect::<Vec<_>>();
        assert!(
            expected.windows(2).all(|w| w[0] < w[1]),
            "expected increasing frames"
        );
        let detected = onsets(&pcm, rate);
        let n = matches(&expected, &detected, rate as usize / 40);
        println!(
            "{}  matched {n} / {} annotated, {} detected",
            path.display(),
            expected.len(),
            detected.len()
        );
        annotated += expected.len();
        found += detected.len();
        correct += n;
    }
    assert!(annotated > 0, "supply labelled WAVs");
    let score = 2. * correct as f64 / (annotated + found) as f64;
    println!(
        "precision {:.4}  recall {:.4}  micro F1 {:.4}",
        correct as f64 / found.max(1) as f64,
        correct as f64 / annotated as f64,
        score
    );
    if score < 0.9 {
        std::process::exit(1);
    }
}

#[test]
fn boundaries_and_duplicate_detections() {
    assert_eq!(matches(&[100, 200], &[75, 76, 225], 25), 2);
    assert_eq!(matches(&[100, 120], &[110], 25), 1);
    assert_eq!(matches(&[100, 200], &[74, 226], 25), 0);
}
