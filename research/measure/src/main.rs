// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Packet sizes and times of recordings. See `research/README.md`.

mod clip;
mod options;
mod run;

use options::Options;
use run::{Job, Outcome};
use std::collections::BTreeMap;
use std::process::ExitCode;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

type Failure = Box<dyn std::error::Error + Send + Sync>;

fn main() -> ExitCode {
    match start() {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

fn start() -> Result<bool, Failure> {
    let options = Options::parse(std::env::args().skip(1))?;
    let jobs = options.jobs()?;
    let outcomes = measure(&jobs, &options)?;
    if options.write.is_none() && options.check.is_none() {
        for (job, outcome) in jobs.iter().zip(&outcomes) {
            println!("{}", outcome.line(&job.name()));
        }
    }
    let sizes: BTreeMap<String, u64> = jobs
        .iter()
        .zip(&outcomes)
        .map(|(j, o)| (j.name(), o.bytes))
        .collect();
    if let Some(path) = &options.write {
        let text: String = sizes
            .iter()
            .map(|(name, bytes)| format!("{name} {bytes}\n"))
            .collect();
        std::fs::write(path, text)?;
    }
    match &options.check {
        Some(path) => compare(&std::fs::read_to_string(path)?, &sizes),
        None => Ok(true),
    }
}

/// Runs the jobs on `options.threads` threads and returns the results in their order.
fn measure(jobs: &[Job], options: &Options) -> Result<Vec<Outcome>, Failure> {
    let next = AtomicUsize::new(0);
    let results = Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..options.threads.min(jobs.len()) {
            scope.spawn(|| {
                while let Some(job) = jobs.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let result = job.run().map_err(|e| format!("{}: {e}", job.name()));
                    results.lock().unwrap().push((job.index, result));
                }
            });
        }
    });
    let mut results = results.into_inner().unwrap();
    results.sort_by_key(|(index, _)| *index);
    results
        .into_iter()
        .map(|(_, result)| result.map_err(Into::into))
        .collect()
}

/// Prints all differences. Returns whether there are none.
fn compare(expected: &str, sizes: &BTreeMap<String, u64>) -> Result<bool, Failure> {
    let mut old = BTreeMap::new();
    for line in expected.lines() {
        let (name, bytes) = line
            .rsplit_once(' ')
            .ok_or("the file with the sizes is damaged")?;
        old.insert(name.to_string(), bytes.parse::<u64>()?);
    }
    let mut equal = true;
    for name in old
        .keys()
        .chain(sizes.keys().filter(|name| !old.contains_key(*name)))
    {
        match (old.get(name), sizes.get(name)) {
            (Some(a), Some(b)) if a == b => continue,
            (Some(a), Some(b)) => {
                println!(
                    "{name}: {a} -> {b} bytes ({:+.2} %)",
                    (*b as f64 / *a as f64 - 1.0) * 100.0
                );
            }
            (Some(_), None) => println!("{name}: not measured"),
            _ => println!("{name}: not in the file"),
        }
        equal = false;
    }
    if equal {
        println!("All {} sizes are as expected.", sizes.len());
    }
    Ok(equal)
}
