#![windows_subsystem = "windows"]

use std::{
    env,
    fs::OpenOptions,
    io::Write,
    path::PathBuf,
    process,
    time::{SystemTime, UNIX_EPOCH},
};

fn record() -> Result<(), Box<dyn std::error::Error>> {
    let executable = env::current_exe()?;
    let parent = executable.parent().ok_or("missing fixture directory")?;
    let marker = parent
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or("missing fixture marker")?;
    let Some(token) = marker.strip_prefix("m1-shell-canary-") else {
        return Err("not a fixture".into());
    };
    if token.len() != 32
        || !token.bytes().all(|b| b.is_ascii_hexdigit())
        || env::args().nth(1).as_deref() != Some(token)
    {
        return Err("not the paired fixture".into());
    }
    let output: PathBuf = parent.join("open.jsonl");
    let time = SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis();
    let line = format!(
        "{{\"token\":\"{token}\",\"pid\":{},\"unix_millis\":{time}}}\n",
        process::id()
    );
    let mut stream = OpenOptions::new().create(true).append(true).open(output)?;
    stream.write_all(line.as_bytes())?;
    stream.flush()?;
    Ok(())
}

fn main() {
    if record().is_err() {
        process::exit(1);
    }
}
