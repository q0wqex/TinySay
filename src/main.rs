#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod audio;
mod config;
mod engine;
mod hotkey;
mod i18n;
mod models;
mod paste;
mod platform;
mod wake;

fn main() {
    let _instance = single_instance::SingleInstance::new("tinysay-single-instance").ok();
    if let Some(ref inst) = _instance {
        if !inst.is_single() {
            return;
        }
    }
    if let Err(e) = app::run() {
        eprintln!("TinySay error: {e}");
    }
}
