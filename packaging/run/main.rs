//! HFUTMCHUB's launcher: a small console exe that replaces the .bat. Its console
//! is titled HFUTMCHUB and stays open while the game runs; the game's own window
//! is titled Minecraft. Build with:
//!   rustc --edition 2021 -O packaging/run/main.rs -o <play folder>/run.exe
//!
//! Two layouts, picked by what sits next to run.exe:
//! - portable: minecraft.exe and resources/26.3 beside it;
//! - development (run.exe in .local/play): the repo's target/fast/minecraft.exe
//!   and .local/horizon-client/26.3.
//! Either way the working directory, HORIZON_HOME and the game's files stay in
//! run.exe's own folder. Extra arguments pass through to the game.

use std::path::PathBuf;
use std::process::Command;

#[link(name = "kernel32")]
extern "system" {
    fn SetConsoleTitleW(title: *const u16) -> i32;
}

fn main() {
    let title: Vec<u16> = "HFUTMCHUB".encode_utf16().chain(Some(0)).collect();
    unsafe {
        SetConsoleTitleW(title.as_ptr());
    }
    let dir: PathBuf = std::env::current_exe()
        .expect("run.exe knows its own path")
        .parent()
        .expect("run.exe sits in a folder")
        .to_path_buf();
    std::env::set_current_dir(&dir).expect("the play folder is reachable");
    let (game, resources) = if dir.join("minecraft.exe").exists() {
        (dir.join("minecraft.exe"), dir.join("resources/26.3"))
    } else {
        (
            dir.join("../../target/fast/minecraft.exe"),
            dir.join("../horizon-client/26.3"),
        )
    };
    std::env::set_var("HORIZON_HOME", dir.join("home"));
    let args: Vec<String> = std::env::args().skip(1).collect();
    match Command::new(&game)
        .arg("--resources")
        .arg(&resources)
        .args(&args)
        .status()
    {
        Ok(status) => std::process::exit(status.code().unwrap_or(1)),
        Err(e) => {
            eprintln!("HFUTMCHUB: cannot start {}: {e}", game.display());
            std::process::exit(1);
        }
    }
}