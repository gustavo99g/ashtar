//! Binário do app desktop. Só inicializa observabilidade (`logging::init`,
//! incluindo o hook de panic) e delega para `desktop_lib::run()`, que é onde
//! o Tauri é montado de verdade (ver `lib.rs`).

// Prevents additional console window on Windows in release, DO NOT REMOVE!!
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // A instalação da atualização, chamada pelo próprio app como root.
    #[cfg(target_os = "linux")]
    if let Some(code) = desktop_lib::run_installer(std::env::args_os()) {
        std::process::exit(code);
    }

    let log_file = desktop_lib::logging::init();

    desktop_lib::run(log_file);
}
