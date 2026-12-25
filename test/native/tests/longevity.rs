//! An app stays open for days, so repeated work must not keep memory. See `test/packages/README.md`.
use ink_test::{compiled_engine, compiled_runtime, message};
use std::time::Instant;

fn resident_mib() -> f64 {
    let output = std::process::Command::new("ps")
        .args(["-o", "rss=", "-p", &std::process::id().to_string()])
        .output()
        .unwrap();
    String::from_utf8(output.stdout).unwrap().trim().parse::<f64>().unwrap() / 1024.0
}

// Alone in this binary, so the process's memory is the app's.
#[test]
fn memory_reaches_a_plateau() {
    let rounds: usize = std::env::var("INK_ROUNDS").map_or(200, |rounds| rounds.parse().unwrap());
    let (runtime, events) = compiled_runtime("packages", "longevity");
    message(&events, |value| value["type"] == "ready");
    let mut samples = Vec::new();
    let mut times = Vec::new();
    let mut longest = Vec::new();
    for _ in 0..rounds {
        let started = Instant::now();
        runtime.send(ink_test::parsed(r#"{"type":"round"}"#)).unwrap();
        let round = message(&events, |value| value["type"] == "round");
        times.push(started.elapsed().as_secs_f64() * 1000.0);
        longest.push(round["longest"].as_f64().unwrap());
        // A cache of 4,000 entries whose sum of published and squared numbers never changes.
        assert_eq!(round["size"], 4000);
        samples.push(resident_mib());
    }
    // A peak depends on when the collector last ran, so compare the low points of two windows.
    let low = |window: &[f64]| window.iter().copied().fold(f64::INFINITY, f64::min);
    let early = low(&samples[rounds / 5..rounds * 2 / 5]);
    let late = low(&samples[rounds * 4 / 5..]);
    times.sort_by(f64::total_cmp);
    longest.sort_by(f64::total_cmp);
    println!(
        "{}: resident {early:.1} MiB early, {late:.1} MiB late; round median {:.1} ms, worst {:.1} ms; longest gap median {:.1} ms, worst {:.1} ms",
        if compiled_engine() { "compiled" } else { "quickjs" },
        times[rounds / 2],
        times[rounds - 1],
        longest[rounds / 2],
        longest[rounds - 1],
    );
    assert!(late - early < 24.0, "memory grew from {early:.1} to {late:.1} MiB: {samples:?}");
}
