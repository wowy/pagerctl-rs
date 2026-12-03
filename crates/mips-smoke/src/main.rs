//! Toolchain smoke test for the Pager.
//!
//! Run it under qemu-mipsel and on the device after any change to the nightly, Zig or the
//! relocation model. Under Zig 0.16 a static-pie build printed its first line and then died with
//! SIGILL at the thread start (wartui PR #402), so a clean exit here is the real check.

use std::thread;

fn main() {
    println!("arch: {}", std::env::consts::ARCH);
    println!("pointer width: {} bits", usize::BITS);
    if let Some(model) = cpu_model() {
        println!("cpu: {model}");
    }

    println!("pagerctl EVENT_SIZE: {}", pagerctl::input::EVENT_SIZE);
    #[cfg(target_os = "linux")]
    println!(
        "libc input_event: {} bytes",
        std::mem::size_of::<libc::input_event>()
    );

    let worker = thread::spawn(|| (1..=10u32).sum::<u32>());
    match worker.join() {
        Ok(55) => println!("thread: ok"),
        Ok(n) => {
            eprintln!("thread: wrong result {n}");
            std::process::exit(1);
        }
        Err(_) => {
            eprintln!("thread: panicked");
            std::process::exit(1);
        }
    }
}

/// The CPU model from /proc/cpuinfo, where present (Linux only).
fn cpu_model() -> Option<String> {
    let info = std::fs::read_to_string("/proc/cpuinfo").ok()?;
    info.lines()
        .find(|l| l.starts_with("cpu model") || l.starts_with("model name"))
        .and_then(|l| l.split_once(':'))
        .map(|(_, v)| v.trim().to_owned())
}
