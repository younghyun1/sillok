//! Manual development-profile comparison. No process-global subscriber or production destination.

use super::*;
use serde_json::json;
use std::{io, time::Instant};

struct Slow(Duration);

impl sink::Sink for Slow {
    fn write(&mut self, _: &[u8]) -> io::Result<()> {
        if !self.0.is_zero() {
            std::thread::sleep(self.0);
        }
        Ok(())
    }
}

/// Use short bursts below the capacity limit. Saturation is covered separately by the blocked sink test.
#[test]
#[ignore = "manual producer latency and batch size measurement"]
fn latency() -> Result<(), Error> {
    for (mode, capacity, delay) in [
        ("direct_json_no_io", 0, 0),
        ("background_no_io", 256, 0),
        ("background_100us_write", 256, 100),
    ] {
        let role = Role::Mobile;
        let health = Arc::new(Health::new(capacity, false));
        let (queue, guard) = if capacity == 0 {
            (None, Guard(None))
        } else {
            let (queue, driver) = match Queue::open(
                role,
                Slow(Duration::from_micros(delay)),
                Arc::clone(&health),
            ) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            (Some(queue), Guard(Some(driver)))
        };
        let layer = Diagnostics {
            role,
            health: Arc::clone(&health),
            queue,
        };
        let logs = tracing_subscriber::registry().with(layer);
        let mut times = Vec::with_capacity(64 * 192);
        let start = Instant::now();
        tracing::subscriber::with_default(logs, || {
            for round in 1..=64 {
                for i in 0..192 {
                    let begin = Instant::now();
                    tracing::info!(
                        route = "/v2/streams/{id}/changes",
                        method = "POST",
                        status = 200,
                        elapsed_us = i,
                        "Request handled"
                    );
                    times.push(begin.elapsed().as_nanos() as u64);
                }
                let until = Instant::now() + Duration::from_secs(5);
                while health.written.load(Ordering::Relaxed) < round * 192 && Instant::now() < until
                {
                    std::thread::sleep(Duration::from_micros(25));
                }
                assert_eq!(health.written.load(Ordering::Relaxed), round * 192);
            }
        });
        match guard.finish() {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        let elapsed = start.elapsed().as_micros();
        let report = health.report();
        times.sort_unstable();
        let result = json!({
            "mode":mode, "record_bytes":std::mem::size_of::<record::Record>(),
            "p50_ns":times[times.len()/2],"p95_ns":times[times.len()*95/100],
            "p99_ns":times[times.len()*99/100],"total_us":elapsed,
            "events":report.written, "batches":report.batches,
            "lost":report.dropped_full+report.failed+report.dropped_size
        });
        println!("{result}");
    }
    Ok(())
}
