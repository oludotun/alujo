//! The supervisor alone publishes objects. The job receipt is the commit point.
use super::{Request, hash};
use alujo_model::Result;
use alujo_store::store::atomic;
use std::{
    fs,
    io::{ErrorKind, Read},
    path::Path,
};

fn matches(path: &Path, expected: &[u8]) -> Result<bool> {
    let file = match fs::File::open(path) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(false),
        other => other?,
    };
    let mut data = Vec::new();
    file.take(expected.len() as u64 + 1)
        .read_to_end(&mut data)?;
    Ok(data == expected)
}

pub fn lookup(root: &Path, job: &Request) -> Result<Option<String>> {
    let expected = job.output();
    let output = hash(&expected);
    let good = matches(&root.join("jobs").join(job.key()), output.as_bytes())?
        && matches(&root.join("objects").join(&output), &expected)?;
    Ok(good.then_some(output))
}

pub fn publish(root: &Path, job: &Request, data: &[u8]) -> Result<String> {
    let output = hash(data);
    let objects = root.join("objects");
    let jobs = root.join("jobs");
    fs::create_dir_all(&objects)?;
    fs::create_dir_all(&jobs)?;
    atomic(&objects.join(&output), data)?;
    atomic(&jobs.join(job.key()), output.as_bytes())?;
    Ok(output)
}
