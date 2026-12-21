//! Opt-in timing of real request and reply types, excluding setup and persistence.
use super::{
    api::{Reply, Request},
    auth::Session,
    frame::{INBOUND, OUTBOUND},
};
use crate::error::SillokError as Error;
use sillok_core::{
    analytics::Summary,
    client::{Day, Pane, Query, Report},
};
use std::{io, os::unix::net::UnixStream, time::Instant};
use uuid::Uuid;

/// Reuse a socket pair to isolate the transcript. Each call still exchanges
/// fresh challenges and consumes its own request and response keys.
fn time_calls(name: &str, n: usize, request: Request, reply: Reply) -> Result<(), Error> {
    let session = match Session::new() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let (mut client, mut server) = match UnixStream::pair() {
        Ok(pair) => pair,
        Err(error) => return Err(error.into()),
    };
    const WARMUP: usize = 50;
    let mut times = Vec::with_capacity(n);
    let auth = &session;
    std::thread::scope(move |scope| {
        let expected = std::mem::discriminant(&request);
        let answer = std::mem::discriminant(&reply);
        let worker = scope.spawn(move || -> Result<(), Error> {
            for _ in 0..n + WARMUP {
                let keys = match auth.server(&mut server) {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                let command: Request = match keys.request.read(&mut server, INBOUND) {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                assert_eq!(std::mem::discriminant(&command), expected);
                match keys.response.send(&mut server, &reply, OUTBOUND) {
                    Ok(()) => {}
                    Err(error) => return Err(error),
                }
            }
            Ok(())
        });
        for sample in 0..n + WARMUP {
            let start = Instant::now();
            let keys = match auth.client(&mut client) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            match keys.request.send(&mut client, &request, INBOUND) {
                Ok(()) => {}
                Err(error) => return Err(error),
            }
            let result: Reply = match keys.response.read(&mut client, OUTBOUND) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            if sample >= WARMUP {
                times.push(start.elapsed().as_nanos());
            }
            assert_eq!(std::mem::discriminant(&result), answer);
        }
        match worker.join() {
            Ok(Ok(())) => {}
            Ok(Err(error)) => return Err(error),
            Err(_) => return Err(io::Error::other("IPC timing worker stopped").into()),
        }
        times.sort_unstable();
        println!(
            "{name} n={n} p50_ns={} p95_ns={}",
            times[n / 2 - 1],
            times[n * 95 / 100 - 1]
        );
        Ok(())
    })
}

/// Keep timing out of normal test results and avoid machine-dependent assertions.
#[test]
#[ignore = "explicit Unix socket timing probe"]
fn authenticated_calls() -> Result<(), Error> {
    let stamp = Reply::Stamp {
        profile: Uuid::now_v7(),
        account: Uuid::now_v7(),
        device: Uuid::now_v7(),
        generation: 42,
    };
    match time_calls("stamp", 10_000, Request::Stamp, stamp) {
        Ok(()) => {}
        Err(error) => return Err(error),
    }
    let mut query = Query::today(jiff::civil::date(2026, 1, 1), "America/Denver".into());
    query.pane = Pane::Insights;
    let mut days = Vec::with_capacity(365);
    let mut date = query.date;
    for _ in 0..365 {
        days.push(Day {
            date,
            counts: Summary {
                done: 21,
                missed: 3,
                ..Summary::default()
            },
            work: 18,
        });
        date = match date.tomorrow() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
    }
    let report = Reply::Report(Report {
        refresh_ms: None,
        generation: 42,
        next: None,
        days,
        hours: vec![Summary::default(); 168],
        amounts: Vec::new(),
        incomplete: false,
        chores: Default::default(),
    });
    time_calls("year", 500, Request::Report { query, days: 365 }, report)
}
